//! Windows backend: register "PhoneCam Bridge" with `MFCreateVirtualCamera` (session lifetime,
//! so it disappears when this process exits) and feed it through shared memory.
//!
//! Also a [`probe`] that opens the camera like any app would, to verify it end to end.

use crate::shared::{
    ConsumerState, FrameWriter, Nv12Frame, SharedError, SECTION_NAME, SECTION_SIZE,
};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, FILE_MAP_WRITE,
    MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows::Win32::System::SystemInformation::GetTickCount64;

/// Must match `CLSID_PhoneCamBridgeSource` in `native/windows-vcam/src/Common.h`.
pub const SOURCE_CLSID: &str = "{8F340886-CEA5-4009-8F4C-B8C657BC1726}";
pub const FRIENDLY_NAME: &str = "PhoneCam Bridge";

#[derive(Debug, thiserror::Error)]
pub enum VcamError {
    #[error("Windows API error: {0}")]
    Win(#[from] windows::core::Error),
    #[error(transparent)]
    Shared(#[from] SharedError),
    #[error("camera {name:?} not found among video capture devices {found:?}")]
    NotFound { name: String, found: Vec<String> },
    #[error("{0}")]
    Probe(String),
}

pub type Result<T> = std::result::Result<T, VcamError>;

fn init_media_foundation() -> Result<()> {
    unsafe {
        // S_FALSE (already initialized) is fine; RPC_E_CHANGED_MODE means the thread is STA, also fine.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
    }
    Ok(())
}

struct Mapping {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    writer: FrameWriter,
}

impl Mapping {
    /// Opens the section the camera DLL creates when an app starts streaming. `None` until then.
    fn open() -> Option<Self> {
        unsafe {
            let handle = OpenFileMappingW(
                (FILE_MAP_READ | FILE_MAP_WRITE).0,
                false,
                &HSTRING::from(SECTION_NAME),
            )
            .ok()?;
            let view = MapViewOfFile(handle, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, SECTION_SIZE);
            if view.Value.is_null() {
                let _ = CloseHandle(handle);
                return None;
            }
            match FrameWriter::new(view.Value as *mut u8, SECTION_SIZE) {
                Ok(writer) => Some(Self {
                    handle,
                    view,
                    writer,
                }),
                Err(e) => {
                    tracing::debug!(error = %e, "shared section not ready");
                    let _ = UnmapViewOfFile(view);
                    let _ = CloseHandle(handle);
                    None
                }
            }
        }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

/// The registered virtual camera. Dropping it removes the camera from the system.
pub struct WindowsVirtualCamera {
    camera: IMFVirtualCamera,
    mapping: Option<Mapping>,
}

impl WindowsVirtualCamera {
    /// Registers and starts the camera. It is visible to apps until this value is dropped.
    pub fn start() -> Result<Self> {
        init_media_foundation()?;
        let camera = unsafe {
            MFCreateVirtualCamera(
                MFVirtualCameraType_SoftwareCameraSource,
                MFVirtualCameraLifetime_Session,
                MFVirtualCameraAccess_CurrentUser,
                &HSTRING::from(FRIENDLY_NAME),
                &HSTRING::from(SOURCE_CLSID),
                None,
            )?
        };
        unsafe { camera.Start(None)? };
        tracing::info!("virtual camera {FRIENDLY_NAME:?} started");
        Ok(Self {
            camera,
            mapping: None,
        })
    }

    fn writer(&mut self) -> Option<&mut FrameWriter> {
        if self.mapping.is_none() {
            self.mapping = Mapping::open();
        }
        self.mapping.as_mut().map(|m| &mut m.writer)
    }

    /// `None` until an app has opened the camera at least once (the DLL creates the section then).
    pub fn consumer(&mut self) -> Option<ConsumerState> {
        self.writer().map(|w| w.consumer())
    }

    /// Publishes a frame. Returns `false` if no app has opened the camera yet.
    pub fn push_frame(&mut self, frame: &Nv12Frame) -> Result<bool> {
        let now = unsafe { GetTickCount64() };
        match self.writer() {
            Some(w) => {
                w.publish(frame, now)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

// The camera object lives in the multithreaded apartment and the mapping is plain memory, so
// the owner may move it to another thread (it is used from one thread at a time).
unsafe impl Send for WindowsVirtualCamera {}

impl crate::VirtualCamera for WindowsVirtualCamera {
    fn consumer(&mut self) -> Option<ConsumerState> {
        WindowsVirtualCamera::consumer(self)
    }
    fn push_frame(&mut self, frame: &Nv12Frame) -> std::result::Result<bool, crate::BoxError> {
        Ok(WindowsVirtualCamera::push_frame(self, frame)?)
    }
    fn is_listed(&mut self) -> bool {
        // An enumeration error is not proof the camera is gone.
        is_camera_listed(FRIENDLY_NAME).unwrap_or(true)
    }
}

impl Drop for WindowsVirtualCamera {
    fn drop(&mut self) {
        self.mapping = None;
        unsafe {
            let _ = self.camera.Stop();
            let _ = self.camera.Shutdown();
        }
        tracing::info!("virtual camera stopped");
    }
}

/// Video capture devices with their friendly names.
///
/// # Safety
/// Media Foundation must be started on this thread.
unsafe fn video_devices(attrs: &IMFAttributes) -> Result<Vec<(IMFActivate, String)>> {
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    MFEnumDeviceSources(attrs, &mut list, &mut count)?;
    // With no cameras, Windows returns a null list: never build a slice from it.
    let devices: Vec<IMFActivate> = if list.is_null() || count == 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts_mut(list, count as usize)
            .iter_mut()
            .filter_map(Option::take)
            .collect()
    };
    if !list.is_null() {
        CoTaskMemFree(Some(list as *const _));
    }
    let mut out = Vec::new();
    for d in devices {
        let mut text = PWSTR::null();
        let mut len = 0u32;
        if d.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut text, &mut len)
            .is_ok()
        {
            let n = text.to_string().unwrap_or_default();
            CoTaskMemFree(Some(text.0 as *const _));
            out.push((d, n));
        }
    }
    Ok(out)
}

/// Whether Windows currently lists a camera whose name starts with `name`.
pub fn is_camera_listed(name: &str) -> Result<bool> {
    init_media_foundation()?;
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs =
            attrs.ok_or_else(|| VcamError::Probe("MFCreateAttributes returned null".into()))?;
        attrs.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        Ok(video_devices(&attrs)?
            .iter()
            .any(|(_, n)| n.starts_with(name)))
    }
}

/// What an app sees when it opens the camera.
#[derive(Debug)]
pub struct ProbeReport {
    pub device_names: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub seconds: f64,
    /// First 8 luma bytes of each frame.
    pub signatures: Vec<[u8; 8]>,
}

/// Lists video capture devices, opens the first whose name starts with `name` (Windows appends
/// " (Windows Virtual Camera)") through a Source Reader (as apps do), asks for NV12
/// at `width`x`height`, and reads `frames` frames.
pub fn probe(name: &str, width: u32, height: u32, frames: u32) -> Result<ProbeReport> {
    init_media_foundation()?;
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs =
            attrs.ok_or_else(|| VcamError::Probe("MFCreateAttributes returned null".into()))?;
        attrs.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;

        let mut device_names = Vec::new();
        let mut chosen = None;
        for (d, n) in video_devices(&attrs)? {
            if n.starts_with(name) && chosen.is_none() {
                chosen = Some(d);
            }
            device_names.push(n);
        }
        let device = chosen.ok_or_else(|| VcamError::NotFound {
            name: name.to_owned(),
            found: device_names.clone(),
        })?;

        let source: IMFMediaSource = device.ActivateObject()?;
        let reader = MFCreateSourceReaderFromMediaSource(&source, None)?;
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        wanted.SetUINT64(
            &MF_MT_FRAME_SIZE,
            (u64::from(width) << 32) | u64::from(height),
        )?;
        reader.SetCurrentMediaType(stream, None, &wanted)?;
        let actual = reader
            .GetCurrentMediaType(stream)?
            .GetUINT64(&MF_MT_FRAME_SIZE)?;

        let mut signatures = Vec::new();
        let started = std::time::Instant::now();
        let mut attempts = 0;
        while signatures.len() < frames as usize {
            attempts += 1;
            if attempts > frames * 10 {
                return Err(VcamError::Probe(format!(
                    "only {} frames after {attempts} reads",
                    signatures.len()
                )));
            }
            let mut flags = 0u32;
            let mut sample: Option<IMFSample> = None;
            reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err(VcamError::Probe(
                    "source reader reported a stream error".into(),
                ));
            }
            let Some(sample) = sample else { continue };
            let buffer = sample.ConvertToContiguousBuffer()?;
            let mut ptr = std::ptr::null_mut();
            let mut cur = 0u32;
            buffer.Lock(&mut ptr, None, Some(&mut cur))?;
            let mut sig = [0u8; 8];
            if !ptr.is_null() && cur >= 8 {
                sig.copy_from_slice(std::slice::from_raw_parts(ptr, 8));
            }
            buffer.Unlock()?;
            signatures.push(sig);
        }
        let seconds = started.elapsed().as_secs_f64();
        let _ = source.Shutdown();
        Ok(ProbeReport {
            device_names,
            width: (actual >> 32) as u32,
            height: actual as u32,
            frames,
            seconds,
            signatures,
        })
    }
}

#include "MediaSource.h"

#include <array>

namespace pcb {

namespace {

HRESULT CreateNv12Type(UINT32 width, UINT32 height, IMFMediaType** type) {
    ComPtr<IMFMediaType> t;
    PCB_RETURN_IF_FAILED(MFCreateMediaType(&t));
    PCB_RETURN_IF_FAILED(t->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
    PCB_RETURN_IF_FAILED(t->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_NV12));
    PCB_RETURN_IF_FAILED(MFSetAttributeSize(t.Get(), MF_MT_FRAME_SIZE, width, height));
    PCB_RETURN_IF_FAILED(MFSetAttributeRatio(t.Get(), MF_MT_FRAME_RATE, kFps, 1));
    PCB_RETURN_IF_FAILED(MFSetAttributeRatio(t.Get(), MF_MT_PIXEL_ASPECT_RATIO, 1, 1));
    PCB_RETURN_IF_FAILED(t->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive));
    PCB_RETURN_IF_FAILED(t->SetUINT32(MF_MT_ALL_SAMPLES_INDEPENDENT, TRUE));
    PCB_RETURN_IF_FAILED(t->SetUINT32(MF_MT_DEFAULT_STRIDE, width));
    PCB_RETURN_IF_FAILED(t->SetUINT32(MF_MT_SAMPLE_SIZE, width * height * 3 / 2));
    PCB_RETURN_IF_FAILED(t->SetUINT32(MF_MT_AVG_BITRATE, width * height * 12 * kFps));
    *type = t.Detach();
    return S_OK;
}

}  // namespace

HRESULT MediaSource::SetStreamAttributes(IMFAttributes* a) {
    PCB_RETURN_IF_FAILED(a->SetGUID(MF_DEVICESTREAM_STREAM_CATEGORY, kPinNameVideoCapture));
    PCB_RETURN_IF_FAILED(a->SetUINT32(MF_DEVICESTREAM_STREAM_ID, 0));
    PCB_RETURN_IF_FAILED(a->SetUINT32(MF_DEVICESTREAM_FRAMESERVER_SHARED, 1));
    PCB_RETURN_IF_FAILED(a->SetUINT32(MF_DEVICESTREAM_ATTRIBUTE_FRAMESOURCE_TYPES, MFFrameSourceTypes_Color));
    return S_OK;
}

HRESULT MediaSource::Initialize() {
    PCB_RETURN_IF_FAILED(MFCreateEventQueue(&queue_));
    PCB_RETURN_IF_FAILED(MFCreateAttributes(&attributes_, 1));
    PCB_RETURN_IF_FAILED(MFCreateAttributes(&streamAttributes_, 4));
    PCB_RETURN_IF_FAILED(SetStreamAttributes(streamAttributes_.Get()));

    // 720p first: it is the default most apps pick.
    std::array<ComPtr<IMFMediaType>, 2> types;
    PCB_RETURN_IF_FAILED(CreateNv12Type(1280, 720, &types[0]));
    PCB_RETURN_IF_FAILED(CreateNv12Type(1920, 1080, &types[1]));
    IMFMediaType* raw[] = {types[0].Get(), types[1].Get()};

    ComPtr<IMFStreamDescriptor> sd;
    PCB_RETURN_IF_FAILED(MFCreateStreamDescriptor(0, ARRAYSIZE(raw), raw, &sd));
    ComPtr<IMFMediaTypeHandler> handler;
    PCB_RETURN_IF_FAILED(sd->GetMediaTypeHandler(&handler));
    PCB_RETURN_IF_FAILED(handler->SetCurrentMediaType(raw[0]));
    PCB_RETURN_IF_FAILED(SetStreamAttributes(sd.Get()));

    IMFStreamDescriptor* sds[] = {sd.Get()};
    PCB_RETURN_IF_FAILED(MFCreatePresentationDescriptor(1, sds, &presentation_));
    PCB_RETURN_IF_FAILED(presentation_->SelectStream(0));

    stream_ = Make<MediaStream>();
    if (!stream_) return E_OUTOFMEMORY;
    PCB_RETURN_IF_FAILED(stream_->Initialize(this, sd.Get(), &channel_));
    Log(L"Media source initialized");
    return S_OK;
}

STDMETHODIMP MediaSource::GetEvent(DWORD flags, IMFMediaEvent** event) {
    ComPtr<IMFMediaEventQueue> queue;
    {
        std::lock_guard lock(lock_);
        PCB_RETURN_IF_FAILED(CheckShutdown());
        queue = queue_;
    }
    return queue->GetEvent(flags, event);
}

STDMETHODIMP MediaSource::BeginGetEvent(IMFAsyncCallback* callback, IUnknown* state) {
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    return queue_->BeginGetEvent(callback, state);
}

STDMETHODIMP MediaSource::EndGetEvent(IMFAsyncResult* result, IMFMediaEvent** event) {
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    return queue_->EndGetEvent(result, event);
}

STDMETHODIMP MediaSource::QueueEvent(MediaEventType type, REFGUID extendedType, HRESULT status, const PROPVARIANT* eventValue) {
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    return queue_->QueueEventParamVar(type, extendedType, status, eventValue);
}

STDMETHODIMP MediaSource::GetCharacteristics(DWORD* characteristics) {
    if (!characteristics) return E_POINTER;
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    *characteristics = MFMEDIASOURCE_IS_LIVE;
    return S_OK;
}

STDMETHODIMP MediaSource::CreatePresentationDescriptor(IMFPresentationDescriptor** descriptor) {
    if (!descriptor) return E_POINTER;
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    return presentation_->Clone(descriptor);
}

STDMETHODIMP MediaSource::Start(IMFPresentationDescriptor* descriptor, const GUID* timeFormat,
                                const PROPVARIANT* startPosition) {
    if (!descriptor) return E_INVALIDARG;
    if (timeFormat && *timeFormat != GUID_NULL) return MF_E_UNSUPPORTED_TIME_FORMAT;
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());

    BOOL selected = FALSE;
    ComPtr<IMFStreamDescriptor> sd;
    PCB_RETURN_IF_FAILED(descriptor->GetStreamDescriptorByIndex(0, &selected, &sd));
    if (!selected) return MF_E_INVALIDREQUEST;
    ComPtr<IMFMediaTypeHandler> handler;
    PCB_RETURN_IF_FAILED(sd->GetMediaTypeHandler(&handler));
    ComPtr<IMFMediaType> type;
    PCB_RETURN_IF_FAILED(handler->GetCurrentMediaType(&type));

    ComPtr<IUnknown> streamUnknown;
    PCB_RETURN_IF_FAILED(stream_.As(&streamUnknown));
    PCB_RETURN_IF_FAILED(queue_->QueueEventParamUnk(started_ ? MEUpdatedStream : MENewStream, GUID_NULL, S_OK,
                                                    streamUnknown.Get()));
    PCB_RETURN_IF_FAILED(stream_->Start(type.Get(), startPosition, allocator_.Get()));
    started_ = true;
    return queue_->QueueEventParamVar(MESourceStarted, GUID_NULL, S_OK, startPosition);
}

STDMETHODIMP MediaSource::Stop() {
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    PCB_RETURN_IF_FAILED(stream_->Stop());
    return queue_->QueueEventParamVar(MESourceStopped, GUID_NULL, S_OK, nullptr);
}

STDMETHODIMP MediaSource::Shutdown() {
    std::lock_guard lock(lock_);
    if (shutdown_) return MF_E_SHUTDOWN;
    shutdown_ = true;
    if (stream_) stream_->Shutdown();
    stream_.Reset();
    if (queue_) queue_->Shutdown();
    allocator_.Reset();
    channel_.Close();
    Log(L"Media source shut down");
    return S_OK;
}

STDMETHODIMP MediaSource::GetSourceAttributes(IMFAttributes** attributes) {
    if (!attributes) return E_POINTER;
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    return attributes_.CopyTo(attributes);
}

STDMETHODIMP MediaSource::GetStreamAttributes(DWORD streamId, IMFAttributes** attributes) {
    if (!attributes) return E_POINTER;
    if (streamId != 0) return MF_E_INVALIDSTREAMNUMBER;
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    return streamAttributes_.CopyTo(attributes);
}

STDMETHODIMP MediaSource::SetDefaultAllocator(DWORD outputStreamId, IUnknown* allocator) {
    if (outputStreamId != 0) return MF_E_INVALIDSTREAMNUMBER;
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    allocator_.Reset();
    if (allocator) PCB_RETURN_IF_FAILED(allocator->QueryInterface(IID_PPV_ARGS(&allocator_)));
    return S_OK;
}

STDMETHODIMP MediaSource::GetAllocatorUsage(DWORD outputStreamId, DWORD* inputStreamId, MFSampleAllocatorUsage* usage) {
    if (!inputStreamId || !usage) return E_POINTER;
    if (outputStreamId != 0) return MF_E_INVALIDSTREAMNUMBER;
    *inputStreamId = outputStreamId;
    *usage = MFSampleAllocatorUsage_UsesProvidedAllocator;
    return S_OK;
}

}  // namespace pcb

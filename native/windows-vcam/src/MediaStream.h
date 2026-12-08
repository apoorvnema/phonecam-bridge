#pragma once
#include "Common.h"
#include "FrameChannel.h"

namespace pcb {

// The single NV12 video stream of the camera. Produces one sample per RequestSample call.
class MediaStream
    : public RuntimeClass<RuntimeClassFlags<ClassicCom>,
                          ChainInterfaces<IMFMediaStream2, IMFMediaStream, IMFMediaEventGenerator>, IKsControl> {
public:
    HRESULT Initialize(IMFMediaSource* source, IMFStreamDescriptor* descriptor, FrameChannel* channel);
    HRESULT Start(IMFMediaType* type, const PROPVARIANT* startPosition, IMFVideoSampleAllocatorEx* allocator);
    HRESULT Stop();
    void Shutdown();

    // IMFMediaEventGenerator
    STDMETHODIMP GetEvent(DWORD flags, IMFMediaEvent** event) override;
    STDMETHODIMP BeginGetEvent(IMFAsyncCallback* callback, IUnknown* state) override;
    STDMETHODIMP EndGetEvent(IMFAsyncResult* result, IMFMediaEvent** event) override;
    STDMETHODIMP QueueEvent(MediaEventType type, REFGUID extendedType, HRESULT status, const PROPVARIANT* eventValue) override;

    // IMFMediaStream
    STDMETHODIMP GetMediaSource(IMFMediaSource** source) override;
    STDMETHODIMP GetStreamDescriptor(IMFStreamDescriptor** descriptor) override;
    STDMETHODIMP RequestSample(IUnknown* token) override;

    // IMFMediaStream2
    STDMETHODIMP SetStreamState(MF_STREAM_STATE state) override;
    STDMETHODIMP GetStreamState(MF_STREAM_STATE* state) override;

    // IKsControl: no custom properties
    STDMETHODIMP KsProperty(PKSPROPERTY, ULONG, LPVOID, ULONG, ULONG*) override {
        return HRESULT_FROM_WIN32(ERROR_SET_NOT_FOUND);
    }
    STDMETHODIMP KsMethod(PKSMETHOD, ULONG, LPVOID, ULONG, ULONG*) override {
        return HRESULT_FROM_WIN32(ERROR_SET_NOT_FOUND);
    }
    STDMETHODIMP KsEvent(PKSEVENT, ULONG, LPVOID, ULONG, ULONG*) override {
        return HRESULT_FROM_WIN32(ERROR_SET_NOT_FOUND);
    }

private:
    HRESULT CheckShutdown() const { return shutdown_ ? MF_E_SHUTDOWN : S_OK; }

    std::recursive_mutex lock_;
    ComPtr<IMFMediaEventQueue> queue_;
    ComPtr<IMFMediaSource> source_;  // cycle with the source, broken in Shutdown()
    ComPtr<IMFStreamDescriptor> descriptor_;
    ComPtr<IMFVideoSampleAllocatorEx> allocator_;
    FrameChannel* channel_ = nullptr;
    MF_STREAM_STATE state_ = MF_STREAM_STATE_STOPPED;
    UINT32 width_ = 0;
    UINT32 height_ = 0;
    UINT64 frameIndex_ = 0;
    UINT64 phoneFrames_ = 0;
    std::atomic<LONGLONG> nextDue100ns_{0};  // MFGetSystemTime() when the next frame may be delivered
    bool shutdown_ = false;
};

}  // namespace pcb

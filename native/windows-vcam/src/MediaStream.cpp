#include "MediaStream.h"

namespace pcb {

HRESULT MediaStream::Initialize(IMFMediaSource* source, IMFStreamDescriptor* descriptor, FrameChannel* channel) {
    source_ = source;
    descriptor_ = descriptor;
    channel_ = channel;
    PCB_RETURN_IF_FAILED(MFCreateEventQueue(&queue_));
    return S_OK;
}

HRESULT MediaStream::Start(IMFMediaType* type, const PROPVARIANT* startPosition, IMFVideoSampleAllocatorEx* allocator) {
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    PCB_RETURN_IF_FAILED(MFGetAttributeSize(type, MF_MT_FRAME_SIZE, &width_, &height_));

    if (allocator_) allocator_->UninitializeSampleAllocator();
    allocator_ = allocator;
    if (!allocator_) {
        // Frame Server normally provides an allocator; fall back to a system-memory one.
        PCB_RETURN_IF_FAILED(MFCreateVideoSampleAllocatorEx(IID_PPV_ARGS(&allocator_)));
    }
    PCB_RETURN_IF_FAILED(allocator_->InitializeSampleAllocator(10, type));

    channel_->Open();
    channel_->SetConsumer(true, width_, height_);
    state_ = MF_STREAM_STATE_RUNNING;
    frameIndex_ = 0;
    phoneFrames_ = 0;
    Log(L"Stream started %ux%u (provided allocator: %d)", width_, height_, allocator != nullptr);
    return queue_->QueueEventParamVar(MEStreamStarted, GUID_NULL, S_OK, startPosition);
}

HRESULT MediaStream::Stop() {
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    state_ = MF_STREAM_STATE_STOPPED;
    channel_->SetConsumer(false, width_, height_);
    Log(L"Stream stopped after %llu frames (%llu from phone)", frameIndex_, phoneFrames_);
    return queue_->QueueEventParamVar(MEStreamStopped, GUID_NULL, S_OK, nullptr);
}

void MediaStream::Shutdown() {
    std::lock_guard lock(lock_);
    if (shutdown_) return;
    shutdown_ = true;
    if (channel_) channel_->SetConsumer(false, width_, height_);
    if (queue_) queue_->Shutdown();
    if (allocator_) allocator_->UninitializeSampleAllocator();
    allocator_.Reset();
    source_.Reset();
    descriptor_.Reset();
}

STDMETHODIMP MediaStream::GetEvent(DWORD flags, IMFMediaEvent** event) {
    // Must not hold the lock while blocking.
    ComPtr<IMFMediaEventQueue> queue;
    {
        std::lock_guard lock(lock_);
        PCB_RETURN_IF_FAILED(CheckShutdown());
        queue = queue_;
    }
    return queue->GetEvent(flags, event);
}

STDMETHODIMP MediaStream::BeginGetEvent(IMFAsyncCallback* callback, IUnknown* state) {
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    return queue_->BeginGetEvent(callback, state);
}

STDMETHODIMP MediaStream::EndGetEvent(IMFAsyncResult* result, IMFMediaEvent** event) {
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    return queue_->EndGetEvent(result, event);
}

STDMETHODIMP MediaStream::QueueEvent(MediaEventType type, REFGUID extendedType, HRESULT status, const PROPVARIANT* eventValue) {
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    return queue_->QueueEventParamVar(type, extendedType, status, eventValue);
}

STDMETHODIMP MediaStream::GetMediaSource(IMFMediaSource** source) {
    if (!source) return E_POINTER;
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    return source_.CopyTo(source);
}

STDMETHODIMP MediaStream::GetStreamDescriptor(IMFStreamDescriptor** descriptor) {
    if (!descriptor) return E_POINTER;
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    return descriptor_.CopyTo(descriptor);
}

STDMETHODIMP MediaStream::RequestSample(IUnknown* token) {
    // A live camera delivers at most kFps frames per second, however fast it is asked. Wait for
    // this frame's slot before taking the lock, so Stop/Shutdown are never blocked by the wait.
    const LONGLONG now = MFGetSystemTime();
    const LONGLONG due = nextDue100ns_.load();
    if (due > now) Sleep(static_cast<DWORD>((std::min<LONGLONG>)((due - now) / 10'000, 40)));
    const LONGLONG slotStart = (std::max)(due, MFGetSystemTime() - LONGLONG(kFrameDuration100ns));
    nextDue100ns_.store(slotStart + kFrameDuration100ns);

    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    if (state_ != MF_STREAM_STATE_RUNNING) return MF_E_MEDIA_SOURCE_WRONGSTATE;

    ComPtr<IMFSample> sample;
    PCB_RETURN_IF_FAILED(allocator_->AllocateSample(&sample));
    ComPtr<IMFMediaBuffer> buffer;
    PCB_RETURN_IF_FAILED(sample->GetBufferByIndex(0, &buffer));

    ComPtr<IMF2DBuffer2> buffer2d;
    BYTE* scan0 = nullptr;
    LONG pitch = 0;
    if (SUCCEEDED(buffer.As(&buffer2d))) {
        BYTE* start = nullptr;
        DWORD length = 0;
        PCB_RETURN_IF_FAILED(buffer2d->Lock2DSize(MF2DBuffer_LockFlags_Write, &scan0, &pitch, &start, &length));
    } else {
        DWORD max = 0;
        PCB_RETURN_IF_FAILED(buffer->Lock(&scan0, &max, nullptr));
        pitch = static_cast<LONG>(width_);
    }

    if (pitch > 0 && channel_->CopyLatest(scan0, pitch, width_, height_)) {
        ++phoneFrames_;
    } else if (pitch > 0) {
        DrawPlaceholder(scan0, pitch, width_, height_, frameIndex_);
    }

    if (buffer2d) {
        buffer2d->Unlock2D();
    } else {
        buffer->Unlock();
        buffer->SetCurrentLength(width_ * height_ * 3 / 2);
    }
    ++frameIndex_;

    PCB_RETURN_IF_FAILED(sample->SetSampleTime(MFGetSystemTime()));
    PCB_RETURN_IF_FAILED(sample->SetSampleDuration(kFrameDuration100ns));
    if (token) PCB_RETURN_IF_FAILED(sample->SetUnknown(MFSampleExtension_Token, token));
    return queue_->QueueEventParamUnk(MEMediaSample, GUID_NULL, S_OK, sample.Get());
}

STDMETHODIMP MediaStream::SetStreamState(MF_STREAM_STATE state) {
    {
        std::lock_guard lock(lock_);
        PCB_RETURN_IF_FAILED(CheckShutdown());
        if (state == state_) return S_OK;
        if (state != MF_STREAM_STATE_STOPPED) {
            state_ = state;
            return S_OK;
        }
    }
    return Stop();
}

STDMETHODIMP MediaStream::GetStreamState(MF_STREAM_STATE* state) {
    if (!state) return E_POINTER;
    std::lock_guard lock(lock_);
    PCB_RETURN_IF_FAILED(CheckShutdown());
    *state = state_;
    return S_OK;
}

}  // namespace pcb

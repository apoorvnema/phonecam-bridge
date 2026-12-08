#pragma once
#include "Common.h"
#include "SharedFrames.h"

namespace pcb {

// Consumer side of the shared-memory contract. Lives in the Frame Server process, which has
// the privilege to create Global\ objects. The desktop app opens the section we create.
class FrameChannel {
public:
    ~FrameChannel() { Close(); }

    // Creates (or opens) the section. Safe to call repeatedly.
    bool Open();
    void Close();

    void SetConsumer(bool active, UINT32 width, UINT32 height);

    // Copies the newest producer frame into an NV12 destination. Returns false if there is no
    // fresh frame of exactly this size; the caller then draws the placeholder.
    bool CopyLatest(BYTE* scan0, LONG pitch, UINT32 width, UINT32 height);

private:
    SharedHeader* Header() const { return reinterpret_cast<SharedHeader*>(view_); }

    HANDLE mapping_ = nullptr;
    BYTE* view_ = nullptr;
};

void DrawPlaceholder(BYTE* scan0, LONG pitch, UINT32 width, UINT32 height, UINT64 frameIndex);

}  // namespace pcb

// Shared-memory frame contract v1 between the desktop app (producer) and this camera source
// (consumer, running inside the Windows Frame Server service).
// Spec: docs/platforms/windows.md#shared-memory-contract-v1. Keep in sync with
// crates/vcam/src/shared.rs and bump kVersion on any layout change.
#pragma once
#include <cstddef>
#include <cstdint>

namespace pcb {

inline constexpr wchar_t kSectionName[] = L"Global\\PhoneCamBridge.Frames.v1";
inline constexpr uint32_t kMagic = 0x52424350;  // bytes "PCBR"
inline constexpr uint32_t kVersion = 1;
inline constexpr uint32_t kFormatNV12 = 1;

inline constexpr uint32_t kMaxWidth = 1920;
inline constexpr uint32_t kMaxHeight = 1080;
inline constexpr uint32_t kBufferCount = 3;
inline constexpr size_t kBufferSize = size_t(kMaxWidth) * kMaxHeight * 3 / 2;
inline constexpr size_t kHeaderSize = 64;
inline constexpr size_t kSectionSize = kHeaderSize + kBufferCount * kBufferSize;

// A frame older than this counts as "no phone"; the camera then shows its placeholder.
inline constexpr uint64_t kStaleAfterMs = 1000;

// First 8 luma bytes of row 0. Lets tests tell which side produced a frame.
inline constexpr uint8_t kPlaceholderSignature[8] = {'P', 'C', 'B', '-', 'P', 'L', 'H', 'D'};

struct SharedHeader {
    uint32_t magic;                  // 0
    uint32_t version;                // 4
    uint32_t width;                  // 8   producer frame width
    uint32_t height;                 // 12  producer frame height
    uint32_t format;                 // 16  kFormatNV12
    uint32_t latest;                 // 20  index of newest complete buffer
    uint64_t seq;                    // 24  frames published so far
    uint64_t producerHeartbeatMs;    // 32  GetTickCount64() at last publish
    uint32_t consumerActive;         // 40  1 while an app is streaming the camera
    uint32_t consumerWidth;          // 44  size the app asked for
    uint32_t consumerHeight;         // 48
    uint32_t reserved[3];            // 52..63
};
static_assert(sizeof(SharedHeader) == kHeaderSize, "header layout is part of the contract");

}  // namespace pcb

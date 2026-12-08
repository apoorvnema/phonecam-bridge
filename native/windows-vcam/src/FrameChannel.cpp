#include "FrameChannel.h"

#include <sddl.h>

#include <cstring>

namespace pcb {

namespace {

// SYSTEM, LocalService (Frame Server), Administrators and interactive users (the desktop app)
// may map the section. Nobody else can see the frames.
constexpr wchar_t kSectionSddl[] = L"D:P(A;;GA;;;SY)(A;;GA;;;LS)(A;;GA;;;BA)(A;;GA;;;IU)";

template <typename T>
T VolatileRead(const T* p) {
    T v = *const_cast<const volatile T*>(p);
    _ReadWriteBarrier();
    return v;
}

}  // namespace

bool FrameChannel::Open() {
    if (view_) return true;

    PSECURITY_DESCRIPTOR sd = nullptr;
    SECURITY_ATTRIBUTES sa{sizeof(sa), nullptr, FALSE};
    if (ConvertStringSecurityDescriptorToSecurityDescriptorW(kSectionSddl, SDDL_REVISION_1, &sd, nullptr)) {
        sa.lpSecurityDescriptor = sd;
    } else {
        Log(L"SDDL conversion failed: %u", GetLastError());
    }

    mapping_ = CreateFileMappingW(INVALID_HANDLE_VALUE, sd ? &sa : nullptr, PAGE_READWRITE,
                                  static_cast<DWORD>(uint64_t(kSectionSize) >> 32),
                                  static_cast<DWORD>(kSectionSize & 0xFFFFFFFF), kSectionName);
    DWORD createError = GetLastError();
    if (sd) LocalFree(sd);

    if (!mapping_) {
        // Not allowed to create Global\ objects here (e.g. loaded outside Frame Server). Try opening.
        mapping_ = OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, FALSE, kSectionName);
        if (!mapping_) {
            Log(L"Shared memory unavailable (create error %u, open error %u)", createError, GetLastError());
            return false;
        }
    }

    view_ = static_cast<BYTE*>(MapViewOfFile(mapping_, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, kSectionSize));
    if (!view_) {
        Log(L"MapViewOfFile failed: %u", GetLastError());
        CloseHandle(mapping_);
        mapping_ = nullptr;
        return false;
    }

    SharedHeader* h = Header();
    if (h->magic != kMagic || h->version != kVersion) {
        std::memset(h, 0, sizeof(*h));
        h->version = kVersion;
        h->format = kFormatNV12;
        _WriteBarrier();
        h->magic = kMagic;
    }
    Log(L"Shared memory ready (%ls, %zu bytes, existed=%d)", kSectionName, kSectionSize,
        createError == ERROR_ALREADY_EXISTS);
    return true;
}

void FrameChannel::Close() {
    if (view_) {
        Header()->consumerActive = 0;
        UnmapViewOfFile(view_);
        view_ = nullptr;
    }
    if (mapping_) {
        CloseHandle(mapping_);
        mapping_ = nullptr;
    }
}

void FrameChannel::SetConsumer(bool active, UINT32 width, UINT32 height) {
    if (!view_) return;
    SharedHeader* h = Header();
    h->consumerWidth = width;
    h->consumerHeight = height;
    _WriteBarrier();
    h->consumerActive = active ? 1 : 0;
}

bool FrameChannel::CopyLatest(BYTE* scan0, LONG pitch, UINT32 width, UINT32 height) {
    if (!view_ && !Open()) return false;
    const SharedHeader* h = Header();
    if (VolatileRead(&h->magic) != kMagic || VolatileRead(&h->format) != kFormatNV12) return false;

    const uint64_t heartbeat = VolatileRead(&h->producerHeartbeatMs);
    if (heartbeat == 0 || GetTickCount64() - heartbeat > kStaleAfterMs) return false;
    if (VolatileRead(&h->width) != width || VolatileRead(&h->height) != height) return false;
    if (width > kMaxWidth || height > kMaxHeight || pitch < static_cast<LONG>(width)) return false;

    const uint64_t seqBefore = VolatileRead(&h->seq);
    const uint32_t index = VolatileRead(&h->latest);
    if (index >= kBufferCount) return false;

    const BYTE* src = view_ + kHeaderSize + size_t(index) * kBufferSize;
    for (UINT32 y = 0; y < height; ++y) {
        std::memcpy(scan0 + size_t(y) * pitch, src + size_t(y) * width, width);
    }
    const BYTE* srcUv = src + size_t(width) * height;
    BYTE* dstUv = scan0 + size_t(pitch) * height;
    for (UINT32 y = 0; y < height / 2; ++y) {
        std::memcpy(dstUv + size_t(y) * pitch, srcUv + size_t(y) * width, width);
    }

    // With three buffers the producer can only overwrite ours after publishing two more frames.
    return VolatileRead(&h->seq) - seqBefore < 2;
}

void DrawPlaceholder(BYTE* scan0, LONG pitch, UINT32 width, UINT32 height, UINT64 frameIndex) {
    // Dark slate background with a soft bar sweeping left to right, so it is visibly "alive".
    const UINT32 barWidth = (std::max)(width / 10, 1u);
    const UINT32 barPos = static_cast<UINT32>((frameIndex * 6) % (width + barWidth));
    for (UINT32 y = 0; y < height; ++y) {
        BYTE* row = scan0 + size_t(y) * pitch;
        std::memset(row, 52, width);
        for (UINT32 x = (barPos > barWidth ? barPos - barWidth : 0); x < barPos && x < width; ++x) {
            row[x] = 120;
        }
    }
    std::memcpy(scan0, kPlaceholderSignature, (std::min)(width, 8u));

    BYTE* uv = scan0 + size_t(pitch) * height;
    for (UINT32 y = 0; y < height / 2; ++y) {
        BYTE* row = uv + size_t(y) * pitch;
        for (UINT32 x = 0; x + 1 < width; x += 2) {
            row[x] = 140;      // U: slightly blue
            row[x + 1] = 118;  // V
        }
    }
}

}  // namespace pcb

#pragma once

#include <windows.h>

// Order matters: ks.h redefines GUID_NULL, so everything that pulls in cguid.h comes first.
#include <mfapi.h>
#include <mferror.h>
#include <mfidl.h>
#include <wrl.h>

#include <ks.h>
#include <ksproxy.h>

#include <atomic>
#include <mutex>

namespace pcb {

using Microsoft::WRL::ChainInterfaces;
using Microsoft::WRL::ClassicCom;
using Microsoft::WRL::ComPtr;
using Microsoft::WRL::Make;
using Microsoft::WRL::RuntimeClass;
using Microsoft::WRL::RuntimeClassFlags;

// {8F340886-CEA5-4009-8F4C-B8C657BC1726}: the camera source CLSID passed to MFCreateVirtualCamera.
inline constexpr GUID CLSID_PhoneCamBridgeSource = {
    0x8f340886, 0xcea5, 0x4009, {0x8f, 0x4c, 0xb8, 0xc6, 0x57, 0xbc, 0x17, 0x26}};
inline constexpr wchar_t kClsidString[] = L"{8F340886-CEA5-4009-8F4C-B8C657BC1726}";

// KS pin category for a video capture stream (PINNAME_VIDEO_CAPTURE in ksmedia.h).
inline constexpr GUID kPinNameVideoCapture = {
    0xfb6c4281, 0x0353, 0x11d1, {0x90, 0x5f, 0x00, 0x00, 0xc0, 0xcc, 0x16, 0xba}};

inline constexpr UINT32 kFps = 30;
inline constexpr UINT64 kFrameDuration100ns = 10'000'000 / kFps;

// Diagnostics: OutputDebugString always. Also appends to
// %ProgramData%\PhoneCamBridge\logs\vcam.log if that folder exists (the dev register script
// creates it). Text only, capped at 1 MB.
void Log(const wchar_t* fmt, ...);

#define PCB_RETURN_IF_FAILED(expr)                                              \
    do {                                                                        \
        HRESULT hr_ = (expr);                                                   \
        if (FAILED(hr_)) {                                                      \
            ::pcb::Log(L"%hs:%d %hs failed 0x%08X", __FILE__, __LINE__, #expr, hr_); \
            return hr_;                                                         \
        }                                                                       \
    } while (0)

// Forwards every IMFAttributes method to a member attribute store.
#define PCB_FORWARD_IMFATTRIBUTES(store)                                                                         \
    STDMETHODIMP GetItem(REFGUID k, PROPVARIANT* v) override { return store->GetItem(k, v); }                    \
    STDMETHODIMP GetItemType(REFGUID k, MF_ATTRIBUTE_TYPE* t) override { return store->GetItemType(k, t); }      \
    STDMETHODIMP CompareItem(REFGUID k, REFPROPVARIANT v, BOOL* r) override { return store->CompareItem(k, v, r); } \
    STDMETHODIMP Compare(IMFAttributes* a, MF_ATTRIBUTES_MATCH_TYPE m, BOOL* r) override { return store->Compare(a, m, r); } \
    STDMETHODIMP GetUINT32(REFGUID k, UINT32* v) override { return store->GetUINT32(k, v); }                     \
    STDMETHODIMP GetUINT64(REFGUID k, UINT64* v) override { return store->GetUINT64(k, v); }                     \
    STDMETHODIMP GetDouble(REFGUID k, double* v) override { return store->GetDouble(k, v); }                     \
    STDMETHODIMP GetGUID(REFGUID k, GUID* v) override { return store->GetGUID(k, v); }                           \
    STDMETHODIMP GetStringLength(REFGUID k, UINT32* l) override { return store->GetStringLength(k, l); }         \
    STDMETHODIMP GetString(REFGUID k, LPWSTR v, UINT32 n, UINT32* l) override { return store->GetString(k, v, n, l); } \
    STDMETHODIMP GetAllocatedString(REFGUID k, LPWSTR* v, UINT32* l) override { return store->GetAllocatedString(k, v, l); } \
    STDMETHODIMP GetBlobSize(REFGUID k, UINT32* s) override { return store->GetBlobSize(k, s); }                 \
    STDMETHODIMP GetBlob(REFGUID k, UINT8* b, UINT32 n, UINT32* s) override { return store->GetBlob(k, b, n, s); } \
    STDMETHODIMP GetAllocatedBlob(REFGUID k, UINT8** b, UINT32* s) override { return store->GetAllocatedBlob(k, b, s); } \
    STDMETHODIMP GetUnknown(REFGUID k, REFIID r, LPVOID* p) override { return store->GetUnknown(k, r, p); }     \
    STDMETHODIMP SetItem(REFGUID k, REFPROPVARIANT v) override { return store->SetItem(k, v); }                  \
    STDMETHODIMP DeleteItem(REFGUID k) override { return store->DeleteItem(k); }                                 \
    STDMETHODIMP DeleteAllItems() override { return store->DeleteAllItems(); }                                   \
    STDMETHODIMP SetUINT32(REFGUID k, UINT32 v) override { return store->SetUINT32(k, v); }                      \
    STDMETHODIMP SetUINT64(REFGUID k, UINT64 v) override { return store->SetUINT64(k, v); }                      \
    STDMETHODIMP SetDouble(REFGUID k, double v) override { return store->SetDouble(k, v); }                      \
    STDMETHODIMP SetGUID(REFGUID k, REFGUID v) override { return store->SetGUID(k, v); }                         \
    STDMETHODIMP SetString(REFGUID k, LPCWSTR v) override { return store->SetString(k, v); }                     \
    STDMETHODIMP SetBlob(REFGUID k, const UINT8* b, UINT32 n) override { return store->SetBlob(k, b, n); }       \
    STDMETHODIMP SetUnknown(REFGUID k, IUnknown* u) override { return store->SetUnknown(k, u); }                 \
    STDMETHODIMP LockStore() override { return store->LockStore(); }                                             \
    STDMETHODIMP UnlockStore() override { return store->UnlockStore(); }                                         \
    STDMETHODIMP GetCount(UINT32* c) override { return store->GetCount(c); }                                     \
    STDMETHODIMP GetItemByIndex(UINT32 i, GUID* k, PROPVARIANT* v) override { return store->GetItemByIndex(i, k, v); } \
    STDMETHODIMP CopyAllItems(IMFAttributes* d) override { return store->CopyAllItems(d); }

}  // namespace pcb

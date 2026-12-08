// COM entry points. Frame Server creates CLSID_PhoneCamBridgeSource, which is an IMFActivate
// that creates the media source on demand.
#include "Common.h"
#include "MediaSource.h"

#include <shlobj.h>

#include <cstdarg>
#include <cstdio>
#include <string>

namespace pcb {

namespace {

HMODULE g_module = nullptr;

class Activator : public RuntimeClass<RuntimeClassFlags<ClassicCom>, ChainInterfaces<IMFActivate, IMFAttributes>> {
public:
    HRESULT Initialize() { return MFCreateAttributes(&attributes_, 1); }

    PCB_FORWARD_IMFATTRIBUTES(attributes_)

    STDMETHODIMP ActivateObject(REFIID riid, void** object) override {
        std::lock_guard lock(lock_);
        if (!source_) {
            auto source = Make<MediaSource>();
            if (!source) return E_OUTOFMEMORY;
            PCB_RETURN_IF_FAILED(source->Initialize());
            source_ = source;
        }
        return source_.CopyTo(riid, object);
    }
    STDMETHODIMP ShutdownObject() override { return S_OK; }
    STDMETHODIMP DetachObject() override {
        std::lock_guard lock(lock_);
        source_.Reset();
        return S_OK;
    }

private:
    std::mutex lock_;
    ComPtr<IMFAttributes> attributes_;
    ComPtr<MediaSource> source_;
};

class ActivatorFactory : public RuntimeClass<RuntimeClassFlags<ClassicCom>, IClassFactory> {
public:
    STDMETHODIMP CreateInstance(IUnknown* outer, REFIID riid, void** object) override {
        if (!object) return E_POINTER;
        *object = nullptr;
        if (outer) return CLASS_E_NOAGGREGATION;
        auto activator = Make<Activator>();
        if (!activator) return E_OUTOFMEMORY;
        PCB_RETURN_IF_FAILED(activator->Initialize());
        Log(L"Activator created");
        return activator.CopyTo(riid, object);
    }
    STDMETHODIMP LockServer(BOOL) override { return S_OK; }
};

std::wstring ModulePath() {
    wchar_t path[MAX_PATH]{};
    GetModuleFileNameW(g_module, path, ARRAYSIZE(path));
    return path;
}

std::wstring ClsidKey() { return std::wstring(L"SOFTWARE\\Classes\\CLSID\\") + kClsidString; }

}  // namespace

void Log(const wchar_t* fmt, ...) {
    wchar_t message[1024];
    va_list args;
    va_start(args, fmt);
    _vsnwprintf_s(message, _TRUNCATE, fmt, args);
    va_end(args);

    wchar_t line[1200];
    SYSTEMTIME t;
    GetLocalTime(&t);
    _snwprintf_s(line, _TRUNCATE, L"%02u:%02u:%02u.%03u [pid %u] %ls\r\n", t.wHour, t.wMinute, t.wSecond,
                 t.wMilliseconds, GetCurrentProcessId(), message);
    OutputDebugStringW(line);

    static std::mutex fileLock;
    std::lock_guard lock(fileLock);
    PWSTR programData = nullptr;
    if (FAILED(SHGetKnownFolderPath(FOLDERID_ProgramData, 0, nullptr, &programData))) return;
    std::wstring dir = std::wstring(programData) + L"\\PhoneCamBridge\\logs";
    CoTaskMemFree(programData);
    if (GetFileAttributesW(dir.c_str()) == INVALID_FILE_ATTRIBUTES) return;  // logging not enabled

    std::wstring file = dir + L"\\vcam.log";
    WIN32_FILE_ATTRIBUTE_DATA info{};
    bool tooBig = GetFileAttributesExW(file.c_str(), GetFileExInfoStandard, &info) && info.nFileSizeLow > 1024 * 1024;
    HANDLE h = CreateFileW(file.c_str(), tooBig ? GENERIC_WRITE : FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE,
                           nullptr, tooBig ? CREATE_ALWAYS : OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) return;
    char utf8[2400];
    int n = WideCharToMultiByte(CP_UTF8, 0, line, -1, utf8, sizeof(utf8), nullptr, nullptr);
    DWORD written = 0;
    if (n > 1) WriteFile(h, utf8, n - 1, &written, nullptr);
    CloseHandle(h);
}

}  // namespace pcb

using namespace pcb;

BOOL APIENTRY DllMain(HMODULE module, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) {
        g_module = module;
        DisableThreadLibraryCalls(module);
    }
    return TRUE;
}

STDAPI DllGetClassObject(REFCLSID clsid, REFIID riid, LPVOID* object) {
    if (!object) return E_POINTER;
    *object = nullptr;
    if (clsid != CLSID_PhoneCamBridgeSource) return CLASS_E_CLASSNOTAVAILABLE;
    auto factory = Make<ActivatorFactory>();
    if (!factory) return E_OUTOFMEMORY;
    return factory.CopyTo(riid, object);
}

// Frame Server keeps the DLL loaded while the camera exists; never unload early.
STDAPI DllCanUnloadNow() { return S_FALSE; }

// Per-machine registration (HKLM) so the Frame Server service can find the CLSID. Needs admin.
STDAPI DllRegisterServer() {
    std::wstring key = ClsidKey() + L"\\InprocServer32";
    HKEY h = nullptr;
    LSTATUS s = RegCreateKeyExW(HKEY_LOCAL_MACHINE, key.c_str(), 0, nullptr, 0, KEY_WRITE, nullptr, &h, nullptr);
    if (s != ERROR_SUCCESS) return HRESULT_FROM_WIN32(s);
    std::wstring path = ModulePath();
    const wchar_t threading[] = L"Both";
    s = RegSetValueExW(h, nullptr, 0, REG_SZ, reinterpret_cast<const BYTE*>(path.c_str()),
                       static_cast<DWORD>((path.size() + 1) * sizeof(wchar_t)));
    if (s == ERROR_SUCCESS) {
        s = RegSetValueExW(h, L"ThreadingModel", 0, REG_SZ, reinterpret_cast<const BYTE*>(threading), sizeof(threading));
    }
    RegCloseKey(h);
    return HRESULT_FROM_WIN32(s);
}

STDAPI DllUnregisterServer() {
    LSTATUS s = RegDeleteTreeW(HKEY_LOCAL_MACHINE, ClsidKey().c_str());
    return (s == ERROR_SUCCESS || s == ERROR_FILE_NOT_FOUND) ? S_OK : HRESULT_FROM_WIN32(s);
}

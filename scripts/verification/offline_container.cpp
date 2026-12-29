// Build in an x64 MSVC developer shell: cl /EHsc offline_container.cpp userenv.lib advapi32.lib
// Only run with a disposable TestId installation. The profile has no capabilities.
#include <windows.h>
#include <userenv.h>
#include <sddl.h>
#include <iostream>
#include <vector>
#include <string>

int wmain(int argc, wchar_t** argv) {
    if (argc != 3) return 2;
    std::wstring name = L"FloatBean.Test." + std::to_wstring(GetCurrentProcessId());
    PSID sid = nullptr;
    HRESULT hr = CreateAppContainerProfile(name.c_str(), name.c_str(), name.c_str(), nullptr, 0, &sid);
    if (FAILED(hr)) return hr;
    auto run = [&]() -> DWORD {
        LPWSTR value = nullptr;
        if (!ConvertSidToStringSidW(sid, &value)) return GetLastError();
        std::wcout << value << std::endl;
        LocalFree(value);
        std::string ready;
        if (!std::getline(std::cin, ready) || ready != "ready") return 3;
        STARTUPINFOEXW startup{};
        startup.StartupInfo.cb = sizeof(startup);
        SIZE_T size = 0;
        InitializeProcThreadAttributeList(nullptr, 1, 0, &size);
        std::vector<BYTE> storage(size);
        auto attrs = startup.lpAttributeList = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.data());
        if (!InitializeProcThreadAttributeList(attrs, 1, 0, &size)) return GetLastError();
        SECURITY_CAPABILITIES caps{sid};
        PROCESS_INFORMATION pi{};
        std::wstring cmd = L"\"" + std::wstring(argv[1]) + L"\" --ignored --exact " + argv[2];
        BOOL started = UpdateProcThreadAttribute(attrs, 0, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
            &caps, sizeof(caps), nullptr, nullptr) &&
            CreateProcessW(argv[1], cmd.data(), nullptr, nullptr, FALSE,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW, nullptr, nullptr, &startup.StartupInfo, &pi);
        DWORD result = GetLastError();
        DeleteProcThreadAttributeList(attrs);
        if (!started) return result;
        if (WaitForSingleObject(pi.hProcess, 150000) != WAIT_OBJECT_0) {
            TerminateProcess(pi.hProcess, 124);
            WaitForSingleObject(pi.hProcess, 5000);
        }
        if (!GetExitCodeProcess(pi.hProcess, &result)) result = GetLastError();
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        return result;
    };
    DWORD result = run();
    FreeSid(sid);
    hr = DeleteAppContainerProfile(name.c_str());
    return FAILED(hr) ? hr : result;
}

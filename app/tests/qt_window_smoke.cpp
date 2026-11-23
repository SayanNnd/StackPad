#define WIN32_LEAN_AND_MEAN
#include <Windows.h>

#include <chrono>
#include <iostream>
#include <string>
#include <thread>

namespace {

struct WindowSearch {
    DWORD processId;
    HWND window = nullptr;
    bool found = false;
};

BOOL CALLBACK findVisibleWindow(HWND window, LPARAM parameter)
{
    auto& search = *reinterpret_cast<WindowSearch*>(parameter);
    DWORD processId = 0;
    GetWindowThreadProcessId(window, &processId);
    if (processId != search.processId || !IsWindowVisible(window))
        return TRUE;

    wchar_t title[128]{};
    GetWindowTextW(window, title, static_cast<int>(std::size(title)));
    search.found = std::wstring(title) == L"StackPad";
    if (search.found)
        search.window = window;
    return search.found ? FALSE : TRUE;
}

}

int wmain(int argc, wchar_t** argv)
{
    if (argc != 2) {
        std::cerr << "usage: qt_window_smoke <stackpad.exe>\n";
        return 2;
    }

    std::wstring command = L"\"" + std::wstring(argv[1]) + L"\"";
    HANDLE job = CreateJobObjectW(nullptr, nullptr);
    if (!job) {
        std::cerr << "failed to create GUI process job: " << GetLastError() << '\n';
        return 1;
    }
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation,
                                 &limits, sizeof(limits))) {
        std::cerr << "failed to configure GUI process job: " << GetLastError() << '\n';
        CloseHandle(job);
        return 1;
    }

    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION process{};
    if (!CreateProcessW(argv[1], command.data(), nullptr, nullptr, FALSE,
                        CREATE_SUSPENDED,
                        nullptr, nullptr, &startup, &process)) {
        std::cerr << "failed to launch GUI process: " << GetLastError() << '\n';
        CloseHandle(job);
        return 1;
    }

    if (!AssignProcessToJobObject(job, process.hProcess)) {
        const DWORD error = GetLastError();
        TerminateProcess(process.hProcess, 1);
        WaitForSingleObject(process.hProcess, 5000);
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
        CloseHandle(job);
        std::cerr << "failed to assign suspended GUI process to kill-on-close job: "
                  << error << '\n';
        return 1;
    }
    if (ResumeThread(process.hThread) == static_cast<DWORD>(-1)) {
        const DWORD error = GetLastError();
        TerminateJobObject(job, 1);
        WaitForSingleObject(process.hProcess, 5000);
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
        CloseHandle(job);
        std::cerr << "failed to resume GUI process: " << error << '\n';
        return 1;
    }

    bool found = false;
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(10);
    HWND window = nullptr;
    while (std::chrono::steady_clock::now() < deadline) {
        if (WaitForSingleObject(process.hProcess, 0) == WAIT_OBJECT_0)
            break;
        WindowSearch search{process.dwProcessId};
        EnumWindows(findVisibleWindow, reinterpret_cast<LPARAM>(&search));
        if (search.found) {
            found = true;
            window = search.window;
            break;
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(50));
    }

    if (found) {
        PostMessageW(window, WM_CLOSE, 0, 0);
        WaitForSingleObject(process.hProcess, 5000);
    }
    CloseHandle(process.hThread);
    CloseHandle(process.hProcess);
    CloseHandle(job);

    if (!found) {
        std::cerr << "GUI process did not show a visible StackPad window within 10 seconds\n";
        return 1;
    }
    return 0;
}

#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#include <algorithm>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <functional>
#include <string>
#include <thread>
#include <vector>

namespace {
using namespace std::chrono_literals;

struct Process {
    HANDLE process = nullptr;
    HANDLE thread = nullptr;
    ~Process() {
        if (process && WaitForSingleObject(process, 0) == WAIT_TIMEOUT)
            TerminateProcess(process, 99);
        if (thread) CloseHandle(thread);
        if (process) CloseHandle(process);
    }
};

bool waitFor(const std::function<bool()>& ready, std::chrono::steady_clock::time_point deadline) {
    while (std::chrono::steady_clock::now() < deadline) {
        if (ready()) return true;
        std::this_thread::sleep_for(10ms);
    }
    return ready();
}
}

int wmain(int argc, wchar_t** argv) {
    if (argc != 3 || !FreeConsole() || !AllocConsole()) return 2;
    const std::filesystem::path root(argv[2]);
    const auto frontend = root / L"frontend";
    const auto backend = root / L"backend";
    std::filesystem::remove(frontend / L"worker.pid");
    std::filesystem::remove(backend / L"worker.pid");
    if (!SetConsoleCtrlHandler(nullptr, FALSE)) return 4;
    auto command = L"\"" + std::wstring(argv[1]) + L"\" run-project \"" + root.wstring() + L"\"";
    STARTUPINFOW startup{sizeof(startup)};
    PROCESS_INFORMATION info{};
    if (!CreateProcessW(nullptr, command.data(), nullptr, nullptr, FALSE, 0,
                        nullptr, root.c_str(), &startup, &info)) return 3;
    Process cli{info.hProcess, info.hThread};
    if (!SetConsoleCtrlHandler(nullptr, TRUE)) return 4;

    const auto deadline = std::chrono::steady_clock::now() + 12s;
    std::vector<HANDLE> workers;
    struct WorkerCleanup {
        std::vector<HANDLE>& workers;
        ~WorkerCleanup() {
            for (HANDLE worker : workers) CloseHandle(worker);
        }
    } cleanup{workers};
    const auto ready = [&] {
        DWORD pids[2]{};
        const std::filesystem::path markers[] = {
            frontend / L"worker.pid", backend / L"worker.pid"
        };
        for (std::size_t i = 0; i < 2; ++i) {
            std::ifstream pidFile(markers[i]);
            if (!(pidFile >> pids[i])) return false;
        }
        if (pids[0] == pids[1]) return false;
        if (workers.empty()) {
            for (DWORD pid : pids) {
                HANDLE worker = OpenProcess(SYNCHRONIZE, FALSE, pid);
                if (!worker) {
                    for (HANDLE opened : workers) CloseHandle(opened);
                    workers.clear();
                    return false;
                }
                workers.push_back(worker);
            }
        }

        DWORD consoleProcesses[16]{};
        const DWORD count = GetConsoleProcessList(consoleProcesses, 16);
        return count == 2 && count <= 16
            && std::find(consoleProcesses, consoleProcesses + count, GetCurrentProcessId())
                != consoleProcesses + count
            && std::find(consoleProcesses, consoleProcesses + count, info.dwProcessId)
                != consoleProcesses + count;
    };
    if (!waitFor(ready, deadline)) return 5;
    if (GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) == 0) return 6;
    if (WaitForSingleObject(cli.process, 5000) != WAIT_OBJECT_0) return 7;
    DWORD exitCode = 0;
    if (!GetExitCodeProcess(cli.process, &exitCode) || exitCode != 130) return 8;
    for (HANDLE worker : workers) {
        if (WaitForSingleObject(worker, 5000) != WAIT_OBJECT_0) return 9;
    }
    return 0;
}

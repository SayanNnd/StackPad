#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <Windows.h>
#include <fcntl.h>
#include <io.h>
#include <string>
#endif

#include <charconv>
#include <chrono>
#include <cstdio>
#include <string_view>
#include <thread>

namespace {

using namespace std::chrono_literals;

#ifdef _WIN32
int spawn_grandchild() {
    constexpr DWORD path_capacity = 32768;
    std::wstring executable(path_capacity, L'\0');
    const auto length = GetModuleFileNameW(nullptr, executable.data(), path_capacity);
    if (length == 0 || length == path_capacity) {
        return 1;
    }

    wchar_t command[] = L"testhelper --sleep-child";
    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION child{};
    // Keep the inherited job, but don't inherit the harness's pipe handles.
    if (!CreateProcessW(executable.c_str(), command, nullptr, nullptr, FALSE,
                        CREATE_NO_WINDOW, nullptr, nullptr, &startup, &child)) {
        return 1;
    }

    CloseHandle(child.hThread);
    std::printf("%lu\n", child.dwProcessId);
    std::fflush(stdout);
    const auto waited = WaitForSingleObject(child.hProcess, INFINITE);
    CloseHandle(child.hProcess);
    return waited == WAIT_OBJECT_0 ? 0 : 1;
}

BOOL WINAPI on_console_event(DWORD event) {
    if (event != CTRL_BREAK_EVENT) {
        return FALSE;
    }
    std::puts("ack");
    std::fflush(stdout);
    return TRUE;
}

int ignore_term() {
    if (!SetConsoleCtrlHandler(on_console_event, TRUE)) {
        return 1;
    }
    std::puts("ready");
    std::fflush(stdout);
    Sleep(INFINITE);
    return 1;
}
#endif

} // namespace

int main(int argc, char* argv[]) {
    const std::string_view command = argc > 1 ? argv[1] : "";
    if (argc == 3 && (command == "print-lines" || command == "exit")) {
        const std::string_view argument = argv[2];
        const auto end = argument.data() + argument.size();
        int value = 0;
        const auto [ptr, ec] = std::from_chars(argument.data(), end, value);
        if (ec == std::errc{} && ptr == end && value >= 0) {
            if (command == "exit") {
                return value;
            }
            for (int i = 0; i < value; ++i) {
                std::printf("stdout %d\n", i + 1);
                std::fprintf(stderr, "stderr %d\n", i + 1);
            }
            return 0;
        }
    }
    if (command == "slow-output") {
        const bool step = argc == 3 && std::string_view(argv[2]) == "--step";
        if (argc == 2 || step) {
            if (step && std::setvbuf(stdin, nullptr, _IONBF, 0) != 0) {
                return 1;
            }
#ifdef _WIN32
            if (step && _setmode(_fileno(stdin), _O_BINARY) == -1) {
                return 1;
            }
#endif
            for (int i = 1; i <= 3; ++i) {
                if (i > 1) {
                    if (step && std::getchar() == EOF) {
                        return 1;
                    }
                    std::this_thread::sleep_for(100ms);
                }
                std::printf("stdout %d\n", i);
                std::fflush(stdout);
            }
            return 0;
        }
    }
    if (argc == 2) {
#ifdef _WIN32
        if (command == "spawn-grandchild") {
            return spawn_grandchild();
        }
        if (command == "--sleep-child") {
            std::this_thread::sleep_for(30s);
            return 0;
        }
        if (command == "ignore-term") {
            return ignore_term();
        }
#endif
    }
    std::fputs("testhelper: invalid command or arguments\n", stderr);
    return 2;
}

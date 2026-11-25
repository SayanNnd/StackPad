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
#include <filesystem>
#include <fstream>
#include <iterator>
#include <string_view>
#include <thread>

namespace {

using namespace std::chrono_literals;

#ifdef _WIN32
HANDLE cooperative_stop_event = nullptr;
HANDLE quick_stop_event = nullptr;
HANDLE descendant_ack_event = nullptr;
HANDLE descendant_done_event = nullptr;

BOOL WINAPI on_cooperative_stop(DWORD event) {
    return event == CTRL_BREAK_EVENT && SetEvent(cooperative_stop_event);
}

int cooperative_stop() {
    cooperative_stop_event = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!cooperative_stop_event) return 1;
    if (!SetConsoleCtrlHandler(on_cooperative_stop, TRUE)) {
        CloseHandle(cooperative_stop_event);
        cooperative_stop_event = nullptr;
        return 1;
    }
    std::puts("ready");
    std::fflush(stdout);
    const auto result = WaitForSingleObject(cooperative_stop_event, INFINITE);
    if (result == WAIT_OBJECT_0) {
        std::puts("ack");
        std::fflush(stdout);
    }
    SetConsoleCtrlHandler(on_cooperative_stop, FALSE);
    CloseHandle(cooperative_stop_event);
    cooperative_stop_event = nullptr;
    return result == WAIT_OBJECT_0 ? 37 : 1;
}

BOOL WINAPI on_quick_stop(DWORD event) {
    return event == CTRL_BREAK_EVENT && SetEvent(quick_stop_event);
}

BOOL WINAPI on_graceful_descendant_stop(DWORD event) {
    if (event != CTRL_BREAK_EVENT) return FALSE;
    SetEvent(descendant_ack_event);
    std::this_thread::sleep_for(100ms);
    SetEvent(descendant_done_event);
    return TRUE;
}

std::wstring event_name(const wchar_t* suffix, DWORD pid) {
    return std::wstring(L"Local\\StackPad-6-3-") + suffix + L"-" + std::to_wstring(pid);
}

int graceful_descendant(DWORD parent_pid) {
    const auto ack_name = event_name(L"ack", parent_pid);
    const auto done_name = event_name(L"done", parent_pid);
    HANDLE ack = OpenEventW(EVENT_MODIFY_STATE, FALSE, ack_name.c_str());
    if (!ack) return 1;
    descendant_ack_event = ack;
    descendant_done_event = CreateEventW(nullptr, TRUE, FALSE, done_name.c_str());
    if (!descendant_done_event) {
        CloseHandle(ack);
        return 1;
    }
    if (!SetConsoleCtrlHandler(on_graceful_descendant_stop, TRUE)) return 1;
    const auto ready_name = event_name(L"ready", parent_pid);
    HANDLE ready = OpenEventW(EVENT_MODIFY_STATE, FALSE, ready_name.c_str());
    if (!ready) return 1;
    SetEvent(ready);
    CloseHandle(ready);
    WaitForSingleObject(descendant_done_event, INFINITE);
    SetConsoleCtrlHandler(on_graceful_descendant_stop, FALSE);
    CloseHandle(descendant_done_event);
    CloseHandle(ack);
    return 49;
}

int quick_stop_with_grandchild() {
    const DWORD pid = GetCurrentProcessId();
    const auto ready_name = event_name(L"ready", pid);
    const auto ack_name = event_name(L"ack", pid);
    const auto done_name = event_name(L"done", pid);
    HANDLE ready = CreateEventW(nullptr, TRUE, FALSE, ready_name.c_str());
    HANDLE ack = CreateEventW(nullptr, TRUE, FALSE, ack_name.c_str());
    HANDLE done = CreateEventW(nullptr, TRUE, FALSE, done_name.c_str());
    if (!ready || !ack || !done) return 1;
    quick_stop_event = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!quick_stop_event) return 1;
    if (!SetConsoleCtrlHandler(on_quick_stop, TRUE)) return 1;

    constexpr DWORD path_capacity = 32768;
    std::wstring executable(path_capacity, L'\0');
    const auto length = GetModuleFileNameW(nullptr, executable.data(), path_capacity);
    if (length == 0 || length == path_capacity) return 1;
    executable.resize(length);
    auto command = std::wstring(L"\"") + executable + L"\" --graceful-descendant "
                  + std::to_wstring(pid);
    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION child{};
    if (!CreateProcessW(executable.c_str(), command.data(), nullptr, nullptr, FALSE,
                        0, nullptr, nullptr, &startup, &child)) return 1;
    CloseHandle(child.hThread);
    if (WaitForSingleObject(ready, 5000) != WAIT_OBJECT_0) {
        CloseHandle(child.hProcess);
        return 1;
    }
    std::printf("%lu\n", child.dwProcessId);
    std::fflush(stdout);
    CloseHandle(child.hProcess);
    CloseHandle(ready);
    CloseHandle(ack);
    CloseHandle(done);
    WaitForSingleObject(quick_stop_event, INFINITE);
    SetConsoleCtrlHandler(on_quick_stop, FALSE);
    CloseHandle(quick_stop_event);
    return 37;
}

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

int spawn_memory_grandchild() {
    constexpr DWORD path_capacity = 32768;
    std::wstring executable(path_capacity, L'\0');
    const auto length = GetModuleFileNameW(nullptr, executable.data(), path_capacity);
    if (length == 0 || length == path_capacity) return 1;
    wchar_t command[] = L"testhelper --memory-child";
    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION child{};
    if (!CreateProcessW(executable.c_str(), command, nullptr, nullptr, FALSE,
                        CREATE_NO_WINDOW, nullptr, nullptr, &startup, &child)) return 1;
    CloseHandle(child.hThread);
    std::printf("%lu\n", child.dwProcessId);
    std::fflush(stdout);
    const auto waited = WaitForSingleObject(child.hProcess, INFINITE);
    CloseHandle(child.hProcess);
    return waited == WAIT_OBJECT_0 ? 0 : 1;
}

int spawn_cpu_grandchild() {
    constexpr DWORD path_capacity = 32768;
    std::wstring executable(path_capacity, L'\0');
    const auto length = GetModuleFileNameW(nullptr, executable.data(), path_capacity);
    if (length == 0 || length == path_capacity) return 1;
    wchar_t command[] = L"testhelper --cpu-child";
    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION child{};
    if (!CreateProcessW(executable.c_str(), command, nullptr, nullptr, FALSE,
                        CREATE_NO_WINDOW, nullptr, nullptr, &startup, &child)) return 1;
    CloseHandle(child.hThread);
    std::printf("%lu\n", child.dwProcessId);
    std::fflush(stdout);
    const auto waited = WaitForSingleObject(child.hProcess, INFINITE);
    CloseHandle(child.hProcess);
    return waited == WAIT_OBJECT_0 ? 0 : 1;
}
#endif

} // namespace

int main(int argc, char* argv[]) {
    const std::string_view command = argc > 1 ? argv[1] : "";
    if (command == "package-command") {
        if (argc != 4 || argv[2] != std::string_view("run")
            || argv[3] != std::string_view("dev")) {
            std::fputs("testhelper: invalid package command arguments\n", stderr);
            return 2;
        }
        const auto cwd = std::filesystem::current_path().filename().generic_string();
        if (cwd != "frontend" && cwd != "backend") {
            std::fputs("testhelper: unexpected package working directory\n", stderr);
            return 2;
        }
        if (!std::filesystem::exists("skip-peer-wait")) {
            const auto peer = cwd == "frontend" ? "backend" : "frontend";
            std::ofstream ready("ready");
            if (!ready) return 2;
            ready.close();
            const auto deadline = std::chrono::steady_clock::now() + 10s;
            while (!std::filesystem::exists(std::filesystem::path("..") / peer / "ready")) {
                if (std::chrono::steady_clock::now() >= deadline) {
                    std::fprintf(stderr, "testhelper: timed out waiting for %s\n", peer);
                    return 2;
                }
                std::this_thread::sleep_for(1ms);
            }
        }
        std::printf("draft=%s cwd=%s\n", cwd.c_str(), cwd.c_str());
        std::printf("%s package stdout\n", cwd.c_str());
        std::fprintf(stderr, "%s package stderr\n", cwd.c_str());
#ifdef _WIN32
        if (std::filesystem::exists("hold")) {
            std::ofstream pid("worker.pid");
            if (!pid) return 2;
            pid << GetCurrentProcessId();
            pid.close();
            std::puts("held");
            std::fflush(stdout);
            while (std::filesystem::exists("hold"))
                std::this_thread::sleep_for(1ms);
            return 0;
        }
#endif
        std::ifstream marker("exit-code");
        int code = -1;
        if (!(marker >> code) || code < 0 || code > 255) {
            std::fputs("testhelper: missing or invalid exit-code marker\n", stderr);
            return 2;
        }
        return code;
    }
    if (argc == 5 && command == "concurrent-lines") {
        const std::string_view id = argv[2];
        const std::filesystem::path ready(argv[3]);
        const std::filesystem::path release(argv[4]);
        if (id.empty() || !std::ofstream(ready).good()) return 1;
        const auto deadline = std::chrono::steady_clock::now() + 10s;
        while (!std::filesystem::exists(release)) {
            if (std::chrono::steady_clock::now() >= deadline) return 1;
            std::this_thread::sleep_for(1ms);
        }
        for (int i = 1; i <= 20; ++i) {
            std::printf("%.*s:%d\n", static_cast<int>(id.size()), id.data(), i);
        }
        return 0;
    }
    if (command == "argv-check") {
        std::printf("argc=%d\n", argc - 1);
        std::printf("cwd-marker=%s\n",
                    std::filesystem::exists("cwd.marker") ? "present" : "missing");
        for (int i = 1; i < argc; ++i) {
            std::printf("arg=%s\n", argv[i]);
        }
        return 0;
    }
#ifdef _WIN32
    if (argc == 3 && command == "callback-lines") {
        const auto stdout_handle = GetStdHandle(STD_OUTPUT_HANDLE);
        const auto stderr_handle = GetStdHandle(STD_ERROR_HANDLE);
        constexpr char live[] = "live\n";
        DWORD written = 0;
        if (!WriteFile(stdout_handle, live, sizeof(live) - 1, &written, nullptr) ||
            written != sizeof(live) - 1) return 1;

        const std::filesystem::path marker(argv[2]);
        bool acknowledged = false;
        for (int i = 0; i < 500; ++i) {
            std::error_code error;
            if (std::filesystem::exists(marker, error) && !error) {
                acknowledged = true;
                break;
            }
            Sleep(10);
        }
        if (!acknowledged) return 1;

        const std::string out = "stdout-lf\nstdout-crlf\r\n\n" +
                                std::string(8192, 'L') + "\nstdout-final";
        const std::string err = "stderr-lf\nstderr-crlf\r\n\nstderr-final";
        return WriteFile(stdout_handle, out.data(), static_cast<DWORD>(out.size()),
                         &written, nullptr) && written == out.size() &&
                       WriteFile(stderr_handle, err.data(), static_cast<DWORD>(err.size()),
                                 &written, nullptr) && written == err.size()
                   ? 0 : 1;
    }
#endif
#ifdef _WIN32
    if ((argc == 2 || argc == 3) && command == "launch-check") {
        wchar_t override_value[128]{};
        wchar_t inherited_value[128]{};
        std::size_t value_size = 0;
        const auto override_error = _wgetenv_s(
            &value_size, override_value, std::size(override_value), L"STACKPAD_PROCESS_TEST_VALUE");
        const auto inherited_error = _wgetenv_s(
            &value_size, inherited_value, std::size(inherited_value), L"STACKPAD_PRESERVE_TEST_VALUE");

        const auto stdout_handle = GetStdHandle(STD_OUTPUT_HANDLE);
        const auto stderr_handle = GetStdHandle(STD_ERROR_HANDLE);
        const auto stdout_type = GetFileType(stdout_handle);
        const auto stderr_type = GetFileType(stderr_handle);
        constexpr DWORD chunk_size = 64 * 1024;
        char chunk[chunk_size]{};
        for (int i = 0; i < 16; ++i) {
            DWORD written = 0;
            if (!WriteFile(stdout_handle, chunk, chunk_size, &written, nullptr) ||
                written != chunk_size ||
                !WriteFile(stderr_handle, chunk, chunk_size, &written, nullptr) ||
                written != chunk_size) {
                return 1;
            }
        }

        wchar_t directory[32768]{};
        const auto length = GetCurrentDirectoryW(static_cast<DWORD>(std::size(directory)), directory);
        if (length == 0 || length >= std::size(directory)) {
            return 1;
        }

        const wchar_t* marker_name = L"launch.marker";
        const wchar_t* temporary_name = L"launch.marker.tmp";
        const auto marker = CreateFileW(temporary_name, GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS,
                                        FILE_ATTRIBUTE_NORMAL, nullptr);
        if (marker == INVALID_HANDLE_VALUE) {
            return 1;
        }
        const DWORD flags[4] = {
            stdout_type == FILE_TYPE_PIPE ? 1u : 0u,
            stderr_type == FILE_TYPE_PIPE ? 1u : 0u,
            stdout_handle != stderr_handle ? 1u : 0u,
            override_error == 0 && std::wstring_view(override_value) == L"override-value" &&
                    inherited_error == 0 &&
                    std::wstring_view(inherited_value) == L"preserved-value"
                ? 1u
                : 0u};
        DWORD written = 0;
        const auto cwd_bytes = static_cast<DWORD>((length + 1) * sizeof(wchar_t));
        const auto process_id = GetCurrentProcessId();
        const bool marker_written =
            WriteFile(marker, &length, sizeof(length), &written, nullptr) &&
            written == sizeof(length) &&
            WriteFile(marker, directory, cwd_bytes, &written, nullptr) &&
            written == cwd_bytes &&
            WriteFile(marker, &process_id, sizeof(process_id), &written, nullptr) &&
            written == sizeof(process_id) &&
            WriteFile(marker, flags, sizeof(flags), &written, nullptr) &&
            written == sizeof(flags);
        CloseHandle(marker);
        if (!marker_written || !MoveFileExW(temporary_name, marker_name, MOVEFILE_REPLACE_EXISTING)) {
            return 1;
        }
        if (argc == 3 && std::string_view(argv[2]) == "hold") {
            Sleep(30000);
        }
        return 0;
    }
#endif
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
    if (argc == 3 && command == "emit") {
        std::puts(argv[2]);
        return 0;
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
    if (argc >= 2) {
#ifdef _WIN32
        if (command == "spawn-grandchild") {
            return spawn_grandchild();
        }
        if (command == "--sleep-child") {
            std::this_thread::sleep_for(30s);
            return 0;
        }
        if (command == "--memory-child") {
            constexpr std::size_t bytes = 64 * 1024 * 1024;
            auto* memory = static_cast<unsigned char*>(VirtualAlloc(
                nullptr, bytes, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE));
            if (!memory) return 1;
            for (std::size_t i = 0; i < bytes; i += 4096) memory[i] = 1;
            std::this_thread::sleep_for(30s);
            VirtualFree(memory, 0, MEM_RELEASE);
            return 0;
        }
        if (command == "--cpu-child") {
            volatile std::uint64_t work = 1;
            while (true)
                for (int i = 0; i < 100000; ++i) work = work * 1664525u + 1013904223u;
            return work == 0 ? 1 : 0;
        }
        if (command == "spawn-cpu-child") return spawn_cpu_grandchild();
        if (command == "spawn-memory-grandchild") return spawn_memory_grandchild();
        if (command == "ignore-term") {
            return ignore_term();
        }
        if (command == "cooperative-stop") {
            return cooperative_stop();
        }
        if (command == "quick-stop-grandchild") {
            return quick_stop_with_grandchild();
        }
        if (command == "--graceful-descendant" && argc == 3) {
            DWORD parent_pid = 0;
            const auto arg = std::string_view(argv[2]);
            const auto parsed = std::from_chars(arg.data(), arg.data() + arg.size(), parent_pid);
            if (parsed.ec == std::errc{} && parsed.ptr == arg.data() + arg.size()) {
                return graceful_descendant(parent_pid);
            }
        }
#endif
    }
    std::fputs("testhelper: invalid command or arguments\n", stderr);
    return 2;
}

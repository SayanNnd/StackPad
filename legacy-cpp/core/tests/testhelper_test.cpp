#define WIN32_LEAN_AND_MEAN
#include <Windows.h>

#include <catch2/catch_test_macros.hpp>

#include <algorithm>
#include <charconv>
#include <cstddef>
#include <memory>
#include <optional>
#include <string>
#include <system_error>
#include <utility>

namespace {

constexpr DWORD timeout_ms = 5000;
constexpr wchar_t helper_path[] = STACKPAD_TESTHELPER_PATH;

struct CloseHandleOnExit {
    void operator()(HANDLE handle) const {
        if (handle != INVALID_HANDLE_VALUE) {
            CloseHandle(handle);
        }
    }
};
using Handle = std::unique_ptr<void, CloseHandleOnExit>;

void require_win(BOOL success, const char* operation) {
    if (!success) {
        const auto error = GetLastError();
        FAIL(operation << " failed (Win32 " << error << ')');
    }
}

struct Pipe {
    Handle read;
    Handle write;

    explicit Pipe(SECURITY_ATTRIBUTES& security, bool child_reads = false) {
        HANDLE reader = nullptr;
        HANDLE writer = nullptr;
        require_win(CreatePipe(&reader, &writer, &security, 0), "CreatePipe");
        read.reset(reader);
        write.reset(writer);
        require_win(SetHandleInformation(child_reads ? write.get() : read.get(),
                                         HANDLE_FLAG_INHERIT, 0),
                    "SetHandleInformation");
    }
};

struct StartupAttributes {
    std::unique_ptr<std::byte[]> storage;
    LPPROC_THREAD_ATTRIBUTE_LIST list;

    StartupAttributes() {
        SIZE_T size = 0;
        InitializeProcThreadAttributeList(nullptr, 2, 0, &size);
        REQUIRE(size > 0);
        storage = std::make_unique<std::byte[]>(size);
        list = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.get());
        require_win(InitializeProcThreadAttributeList(list, 2, 0, &size),
                    "InitializeProcThreadAttributeList");
    }

    ~StartupAttributes() { DeleteProcThreadAttributeList(list); }
};

std::string read_available(HANDLE pipe) {
    DWORD size = 0;
    if (!PeekNamedPipe(pipe, nullptr, 0, nullptr, &size, nullptr)) {
        const auto error = GetLastError();
        REQUIRE(error == ERROR_BROKEN_PIPE);
        return {};
    }
    std::string text(size, '\0');
    if (size != 0) {
        DWORD read = 0;
        require_win(ReadFile(pipe, text.data(), size, &read, nullptr), "ReadFile");
        text.resize(read);
    }
    return text;
}

class Helper {
public:
    enum class Stdin { null, pipe };

    explicit Helper(const wchar_t* args, DWORD flags = CREATE_NO_WINDOW,
                    Stdin stdin_mode = Stdin::null) {
        job_.reset(CreateJobObjectW(nullptr, nullptr));
        require_win(job_ != nullptr, "CreateJobObjectW");
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        require_win(SetInformationJobObject(job_.get(), JobObjectExtendedLimitInformation,
                                            &limits, sizeof(limits)),
                    "SetInformationJobObject");

        SECURITY_ATTRIBUTES security{sizeof(security), nullptr, TRUE};
        Pipe out(security);
        Pipe err(security);
        Handle in;
        if (stdin_mode == Stdin::pipe) {
            Pipe input(security, true);
            in = std::move(input.read);
            in_ = std::move(input.write);
        } else {
            in.reset(CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                                 &security, OPEN_EXISTING, 0, nullptr));
            require_win(in.get() != INVALID_HANDLE_VALUE, "CreateFileW(NUL)");
        }
        HANDLE streams[] = {in.get(), out.write.get(), err.write.get()};
        HANDLE jobs[] = {job_.get()};
        StartupAttributes attributes;
        // Assign the job at creation, before any child code can run or launch descendants.
        require_win(UpdateProcThreadAttribute(attributes.list, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST,
                                               jobs, sizeof(jobs), nullptr, nullptr),
                    "UpdateProcThreadAttribute(job)");
        require_win(UpdateProcThreadAttribute(attributes.list, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                                               streams, sizeof(streams), nullptr, nullptr),
                    "UpdateProcThreadAttribute(streams)");
        STARTUPINFOEXW startup{};
        startup.StartupInfo.cb = sizeof(startup);
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = streams[0];
        startup.StartupInfo.hStdOutput = streams[1];
        startup.StartupInfo.hStdError = streams[2];
        startup.lpAttributeList = attributes.list;

        auto command = std::wstring(L"\"") + helper_path + L"\" " + args;
        PROCESS_INFORMATION child{};
        require_win(CreateProcessW(helper_path, command.data(), nullptr, nullptr, TRUE,
                                   flags | EXTENDED_STARTUPINFO_PRESENT, nullptr, nullptr,
                                   &startup.StartupInfo, &child),
                    "CreateProcessW(testhelper)");
        const Handle thread(child.hThread);
        process_.reset(child.hProcess);
        pid = child.dwProcessId;
        out_ = std::move(out.read);
        err_ = std::move(err.read);
    }

    DWORD pid = 0;

    [[nodiscard]] bool running(DWORD ms = 0) const { return wait(ms) == WAIT_TIMEOUT; }

    DWORD exit_code() const {
        REQUIRE(wait(timeout_ms) == WAIT_OBJECT_0);
        DWORD code = 0;
        require_win(GetExitCodeProcess(process_.get(), &code), "GetExitCodeProcess");
        return code;
    }

    std::string stdout_text() const { return read_available(out_.get()); }
    std::string stderr_text() const { return read_available(err_.get()); }

    void step() const {
        constexpr char byte = '.';
        DWORD written = 0;
        require_win(WriteFile(in_.get(), &byte, 1, &written, nullptr), "WriteFile(stdin)");
        REQUIRE(written == 1);
    }

    std::optional<std::string> next_line(DWORD ms = timeout_ms) {
        const auto deadline = GetTickCount64() + ms;
        for (auto state = wait(0);; state = wait(10)) {
            pending_ += stdout_text();
            if (const auto end = pending_.find('\n'); end != std::string::npos) {
                auto line = pending_.substr(0, end);
                pending_.erase(0, end + 1);
                if (!line.empty() && line.back() == '\r') {
                    line.pop_back();
                }
                return line;
            }
            if (state == WAIT_OBJECT_0 || GetTickCount64() >= deadline) {
                return std::nullopt;
            }
        }
    }

    bool owns(HANDLE child) const {
        BOOL member = FALSE;
        require_win(IsProcessInJob(child, job_.get(), &member), "IsProcessInJob");
        return member != FALSE;
    }

    void force_stop(DWORD code) const {
        require_win(TerminateJobObject(job_.get(), code), "TerminateJobObject");
    }

private:
    DWORD wait(DWORD ms) const {
        const auto state = WaitForSingleObject(process_.get(), ms);
        require_win(state != WAIT_FAILED, "WaitForSingleObject");
        return state;
    }

    Handle process_;
    Handle in_;
    Handle out_;
    Handle err_;
    std::string pending_;
    Handle job_; // Closed first, terminating the whole tree even after a failed REQUIRE.
};

class ConsoleIfNeeded {
public:
    ConsoleIfNeeded() {
        DWORD pid = 0;
        if (GetConsoleProcessList(&pid, 1) == 0) {
            require_win(AllocConsole(), "AllocConsole");
            allocated_ = true;
        }
    }

    ~ConsoleIfNeeded() {
        if (allocated_) {
            FreeConsole();
        }
    }

private:
    bool allocated_ = false;
};

} // namespace

TEST_CASE("testhelper print-lines honors counts on stdout and stderr", "[testhelper]") {
    Helper helper(L"print-lines 3");
    REQUIRE(helper.exit_code() == 0);
    const auto out = helper.stdout_text();
    const auto err = helper.stderr_text();
    CHECK(std::count(out.begin(), out.end(), '\n') == 3);
    CHECK(std::count(err.begin(), err.end(), '\n') == 3);
}

TEST_CASE("testhelper exit forwards the exact nonzero code", "[testhelper]") {
    const Helper helper(L"exit 3");
    REQUIRE(helper.exit_code() == 3);
}

TEST_CASE("testhelper slow-output emits three lines without stdin", "[testhelper]") {
    const Helper helper(L"slow-output");
    REQUIRE(helper.exit_code() == 0);
    const auto out = helper.stdout_text();
    CHECK(std::count(out.begin(), out.end(), '\n') == 3);
}

TEST_CASE("testhelper slow-output --step flushes spaced lines while running", "[testhelper]") {
    Helper helper(L"slow-output --step", CREATE_NO_WINDOW, Helper::Stdin::pipe);
    const auto first = helper.next_line();
    REQUIRE(first.has_value());
    REQUIRE_FALSE(helper.next_line(200).has_value());
    REQUIRE(helper.running());

    const auto release_at = GetTickCount64();
    helper.step();
    const auto second = helper.next_line();
    REQUIRE(second.has_value());
    CHECK(GetTickCount64() - release_at >= 50);

    REQUIRE_FALSE(helper.next_line(200).has_value());
    REQUIRE(helper.running());
    helper.step();
    REQUIRE(helper.next_line().has_value());
    REQUIRE(helper.exit_code() == 0);
    CHECK_FALSE(helper.next_line().has_value());
}

TEST_CASE("testhelper spawn-grandchild reports a living child in its job", "[testhelper]") {
    Helper helper(L"spawn-grandchild");
    const auto line = helper.next_line();
    REQUIRE(line.has_value());
    DWORD pid = 0;
    const auto end = line->data() + line->size();
    const auto result = std::from_chars(line->data(), end, pid);
    REQUIRE(result.ec == std::errc{});
    REQUIRE(result.ptr == end);
    REQUIRE(pid != 0);
    REQUIRE(pid != helper.pid);
    const Handle child(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE, pid));
    require_win(child != nullptr, "OpenProcess(reported PID)");
    REQUIRE(helper.owns(child.get()));
    REQUIRE(WaitForSingleObject(child.get(), 0) == WAIT_TIMEOUT);
}

TEST_CASE("testhelper ignore-term survives targeted Ctrl+Break until force-stopped", "[testhelper]") {
    const ConsoleIfNeeded console;
    Helper helper(L"ignore-term", CREATE_NEW_PROCESS_GROUP);
    const auto ready = helper.next_line();
    REQUIRE(ready.has_value());
    REQUIRE(*ready == "ready");
    REQUIRE(helper.pid != 0);
    REQUIRE(helper.running());
    require_win(GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, helper.pid),
                "GenerateConsoleCtrlEvent(testhelper group)");
    const auto ack = helper.next_line();
    REQUIRE(ack.has_value());
    REQUIRE(*ack == "ack");
    REQUIRE(helper.running(200));

    constexpr DWORD forced_code = 41;
    helper.force_stop(forced_code);
    REQUIRE(helper.exit_code() == forced_code);
}

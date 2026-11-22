#include "stackpad/process.hpp"

#include <catch2/catch_test_macros.hpp>

#include <Windows.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <condition_variable>
#include <filesystem>
#include <fstream>
#include <optional>
#include <stdexcept>
#include <string>
#include <system_error>
#include <thread>
#include <mutex>
#include <vector>

using namespace std::chrono_literals;

namespace {

class TemporaryFixture {
public:
    explicit TemporaryFixture(bool unicode_path = false) {
        const auto name = "stackpad-process-" +
                          std::to_string(std::chrono::steady_clock::now().time_since_epoch().count());
        root_ = std::filesystem::temp_directory_path() / name;
        if (unicode_path) {
            root_ += std::filesystem::path(L"-漢");
        }
        working_directory_ = root_ / "working directory";
        std::filesystem::create_directories(working_directory_);
    }

    ~TemporaryFixture() {
        std::error_code ignored;
        std::filesystem::remove_all(root_, ignored);
    }

    const std::filesystem::path& working_directory() const { return working_directory_; }
    std::filesystem::path marker() const { return working_directory_ / "launch.marker"; }
    std::filesystem::path tool_path() const { return root_ / "synthetic PATH"; }

private:
    std::filesystem::path root_;
    std::filesystem::path working_directory_;
};

std::filesystem::path write_launcher(const TemporaryFixture& fixture,
                                     const std::string& name) {
    std::filesystem::create_directories(fixture.tool_path());
    std::filesystem::copy_file(STACKPAD_TESTHELPER_PATH,
                               fixture.tool_path() / "test helper.exe");
    const auto launcher = fixture.tool_path() /
                          (name.ends_with(".cmd") ? name : name + ".cmd");
    std::ofstream output(launcher, std::ios::binary);
    output << "@echo off\r\n\"%~dp0test helper.exe\" argv-check %*\r\n";
    output.close();
    if (!output) throw std::runtime_error("failed to write launcher shim");
    return launcher;
}

std::string utf8(const std::filesystem::path& path) {
    const auto wide = path.wstring();
    const auto size = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, wide.data(),
                                          static_cast<int>(wide.size()), nullptr, 0,
                                          nullptr, nullptr);
    if (size == 0) throw std::system_error(GetLastError(), std::system_category());
    std::string result(size, '\0');
    if (!WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, wide.data(),
                             static_cast<int>(wide.size()), result.data(), size,
                             nullptr, nullptr))
        throw std::system_error(GetLastError(), std::system_category());
    return result;
}

void create_cwd_marker(const TemporaryFixture& fixture) {
    std::ofstream marker(fixture.working_directory() / "cwd.marker");
    if (!marker) throw std::runtime_error("failed to create cwd marker");
}

class ScopedEnvironment {
public:
    ScopedEnvironment(const wchar_t* name, const wchar_t* value) : name_(name) {
        std::array<wchar_t, 32768> buffer{};
        SetLastError(ERROR_SUCCESS);
        const auto length = GetEnvironmentVariableW(name, buffer.data(),
                                                    static_cast<DWORD>(buffer.size()));
        if (length != 0) {
            previous_ = std::wstring(buffer.data(), length);
        } else if (GetLastError() != ERROR_ENVVAR_NOT_FOUND) {
            throw std::system_error(static_cast<int>(GetLastError()), std::system_category());
        }
        if (!SetEnvironmentVariableW(name, value)) {
            throw std::system_error(static_cast<int>(GetLastError()), std::system_category());
        }
    }

    ~ScopedEnvironment() {
        SetEnvironmentVariableW(name_, previous_ ? previous_->c_str() : nullptr);
    }

private:
    const wchar_t* name_;
    std::optional<std::wstring> previous_;
};

struct LaunchMarker {
    std::filesystem::path working_directory;
    DWORD process_id = 0;
    std::array<DWORD, 4> flags{};
};

stackpad::Instance launch_check_instance(const std::filesystem::path& directory,
                                         bool hold = false) {
    stackpad::Instance instance;
    instance.id = "process-test";
    instance.workingDir = directory;
    instance.command.executable = STACKPAD_TESTHELPER_PATH;
    instance.command.args = {"launch-check"};
    if (hold) {
        instance.command.args.emplace_back("hold");
    }
    // Deliberately use different casing from the inherited Windows key.
    instance.environment["stackpad_process_test_value"] = "override-value";
    return instance;
}

bool read_marker(const std::filesystem::path& path, LaunchMarker& result) {
    std::ifstream input(path, std::ios::binary);
    if (!input) {
        return false;
    }
    DWORD path_length = 0;
    input.read(reinterpret_cast<char*>(&path_length), sizeof(path_length));
    if (!input || path_length == 0 || path_length >= 32768) {
        return false;
    }
    std::wstring directory(path_length + 1, L'\0');
    input.read(reinterpret_cast<char*>(directory.data()),
               static_cast<std::streamsize>((path_length + 1) * sizeof(wchar_t)));
    input.read(reinterpret_cast<char*>(&result.process_id), sizeof(result.process_id));
    input.read(reinterpret_cast<char*>(result.flags.data()),
               static_cast<std::streamsize>(sizeof(result.flags)));
    if (!input) {
        return false;
    }
    directory.resize(path_length);
    result.working_directory = directory;
    return true;
}

bool wait_for_marker(const std::filesystem::path& path, LaunchMarker& result) {
    const auto deadline = std::chrono::steady_clock::now() + 5s;
    while (std::chrono::steady_clock::now() < deadline) {
        if (read_marker(path, result)) {
            return true;
        }
        std::this_thread::sleep_for(10ms);
    }
    return false;
}

} // namespace

TEST_CASE("Windows backend launches with redirected pipes, cwd, and environment overrides",
          "[process][windows]") {
    TemporaryFixture fixture;
    ScopedEnvironment override_key(L"STACKPAD_PROCESS_TEST_VALUE", L"inherited-value");
    ScopedEnvironment preserved_key(L"STACKPAD_PRESERVE_TEST_VALUE", L"preserved-value");
    auto backend = stackpad::makeProcessBackend();
    auto result = backend->start(launch_check_instance(fixture.working_directory()), {});
    REQUIRE(result.has_value());
    auto run = std::move(*result);

    LaunchMarker marker;
    REQUIRE(wait_for_marker(fixture.marker(), marker));
    CHECK(std::filesystem::weakly_canonical(marker.working_directory) ==
          std::filesystem::weakly_canonical(fixture.working_directory()));
    CHECK(marker.flags[0] == 1); // stdout is a pipe
    CHECK(marker.flags[1] == 1); // stderr is a pipe
    CHECK(marker.flags[2] == 1); // separate pipe handles
    CHECK(marker.flags[3] == 1); // override and unrelated inherited key both arrived
}

TEST_CASE("Windows backend rejects a foreign process token without stopping its process",
          "[process][windows]") {
    TemporaryFixture fixture;
    auto owner = stackpad::makeProcessBackend();
    auto foreign = stackpad::makeProcessBackend();
    auto started = owner->start(launch_check_instance(fixture.working_directory(), true), {});
    REQUIRE(started.has_value());
    auto run = std::move(*started);

    LaunchMarker marker;
    REQUIRE(wait_for_marker(fixture.marker(), marker));
    const auto rejected = foreign->stop(*run);
    CHECK_FALSE(rejected.has_value());

    const auto process = OpenProcess(SYNCHRONIZE, FALSE, marker.process_id);
    REQUIRE(process != nullptr);
    CHECK(WaitForSingleObject(process, 0) == WAIT_TIMEOUT);
    CloseHandle(process);
    CHECK(owner->stop(*run).has_value());
}

TEST_CASE("Windows process backend reports a failed launch", "[process][windows]") {
    auto backend = stackpad::makeProcessBackend();
    stackpad::Instance instance;
    instance.id = "missing-process-test";
    instance.workingDir = std::filesystem::temp_directory_path();
    instance.command.executable = instance.workingDir / "stackpad-no-such-executable.exe";

    const auto result = backend->start(instance, {});
    CHECK_FALSE(result.has_value());
}

TEST_CASE("Windows backend resolves package-manager .cmd launchers on PATH and preserves arguments",
          "[process][windows][launch]") {
    for (const auto* name : {"npm", "pnpm", "yarn", "npm.cmd"}) {
        SECTION(name) {
            TemporaryFixture fixture;
            write_launcher(fixture, name);
            create_cwd_marker(fixture);
            auto instance = launch_check_instance(fixture.working_directory());
            instance.command.executable = name;
            instance.command.args = {"argument with spaces", "--mode", "fast"};
            instance.flags = {"--flag-value", "two words"};
            instance.environment["PATH"] = utf8(fixture.tool_path());
            const auto effective_path = fixture.tool_path().wstring();
            ScopedEnvironment process_path(L"PATH", effective_path.c_str());

            std::mutex mutex;
            std::condition_variable changed;
            std::vector<std::string> lines;
            std::optional<stackpad::ProcessExit> exit;
            auto backend = stackpad::makeProcessBackend();
            auto started = backend->start(instance, {
                [&](const stackpad::InstanceId&, const stackpad::LogLine& line) {
                    if (line.stream != stackpad::OutputStream::Stdout) return;
                    {
                        std::lock_guard lock(mutex);
                        lines.push_back(line.text);
                    }
                    changed.notify_all();
                },
                [&](const stackpad::InstanceId&, stackpad::ProcessExit result) {
                    {
                        std::lock_guard lock(mutex);
                        exit = result;
                    }
                    changed.notify_all();
                }
            });
            if (!started) FAIL("start failed: " << started.error().value()
                                                << " (" << started.error().message() << ")");
            REQUIRE(started.has_value());
            auto run = std::move(*started);
            {
                std::unique_lock lock(mutex);
                REQUIRE(changed.wait_for(lock, 5s, [&] { return exit.has_value(); }));
                CHECK(exit->code == 0);
            }
            CHECK(lines == std::vector<std::string>{
                "argc=6", "cwd-marker=present",
                "arg=argv-check", "arg=argument with spaces", "arg=--mode",
                "arg=fast", "arg=--flag-value", "arg=two words"});
        }
    }
}

TEST_CASE("Windows backend launches a spaced executable path and preserves arguments",
          "[process][windows][launch]") {
    TemporaryFixture fixture;
    std::filesystem::path executable;
    SECTION("absolute path") {
        executable = fixture.working_directory() / "test helper.exe";
        std::filesystem::copy_file(STACKPAD_TESTHELPER_PATH, executable);
    }
    SECTION("relative subfolder path") {
        const auto bin = fixture.working_directory() / "bin space";
        std::filesystem::create_directories(bin);
        std::filesystem::copy_file(STACKPAD_TESTHELPER_PATH, bin / "test helper.exe");
        executable = std::filesystem::path("bin space") / "test helper.exe";
    }
    create_cwd_marker(fixture);
    auto instance = launch_check_instance(fixture.working_directory());
    instance.command.executable = executable;
    instance.command.args = {"argv-check", "argument with spaces", "--mode", "fast"};
    instance.flags = {"--flag-value", "two words"};

    std::mutex mutex;
    std::condition_variable changed;
    std::vector<std::string> lines;
    std::optional<stackpad::ProcessExit> exit;
    auto backend = stackpad::makeProcessBackend();
    auto started = backend->start(instance, {
        [&](const stackpad::InstanceId&, const stackpad::LogLine& line) {
            if (line.stream != stackpad::OutputStream::Stdout) return;
            {
                std::lock_guard lock(mutex);
                lines.push_back(line.text);
            }
            changed.notify_all();
        },
        [&](const stackpad::InstanceId&, stackpad::ProcessExit result) {
            {
                std::lock_guard lock(mutex);
                exit = result;
            }
            changed.notify_all();
        }
    });
    if (!started) FAIL("start failed: " << started.error().value()
                                        << " (" << started.error().message() << ")");
    REQUIRE(started.has_value());
    auto run = std::move(*started);
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return exit.has_value(); }));
        CHECK(exit->code == 0);
    }
    CHECK(lines == std::vector<std::string>{
        "argc=6", "cwd-marker=present",
        "arg=argv-check", "arg=argument with spaces", "arg=--mode",
        "arg=fast", "arg=--flag-value", "arg=two words"});
}

TEST_CASE("Windows backend delivers live, complete stdout and stderr lines",
          "[process][windows][callbacks]") {
    TemporaryFixture fixture(true);
    auto instance = launch_check_instance(fixture.working_directory());
    instance.id = "callback-instance";
    instance.command.args = {"callback-lines", "ack.marker"};

    struct Delivery {
        stackpad::OutputStream stream;
        std::string text;
    };
    std::mutex mutex;
    std::condition_variable changed;
    std::vector<Delivery> lines;
    std::vector<stackpad::InstanceId> ids;
    auto backend = stackpad::makeProcessBackend();
    auto started = backend->start(instance, {
        [&](const stackpad::InstanceId& id, const stackpad::LogLine& line) {
            {
                std::lock_guard lock(mutex);
                ids.push_back(id);
                lines.push_back({line.stream, line.text});
                if (line.stream == stackpad::OutputStream::Stdout && line.text == "live") {
                    std::ofstream(fixture.working_directory() / "ack.marker").put('\n');
                }
            }
            changed.notify_all();
        },
        {}
    });
    REQUIRE(started.has_value());
    auto run = std::move(*started);

    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return lines.size() == 10; }));
    }
    REQUIRE(backend->stop(*run).has_value());

    const std::vector<std::string> expected_stdout = {
        "live", "stdout-lf", "stdout-crlf", "", std::string(8192, 'L'), "stdout-final"};
    const std::vector<std::string> expected_stderr = {
        "stderr-lf", "stderr-crlf", "", "stderr-final"};
    std::vector<std::string> stdout_lines;
    std::vector<std::string> stderr_lines;
    {
        std::lock_guard lock(mutex);
        REQUIRE(lines.size() == ids.size());
        CHECK(std::all_of(ids.begin(), ids.end(), [&](const auto& id) {
            return id == instance.id;
        }));
        for (const auto& line : lines) {
            (line.stream == stackpad::OutputStream::Stdout ? stdout_lines : stderr_lines)
                .push_back(line.text);
        }
    }
    CHECK(stdout_lines == expected_stdout);
    CHECK(stderr_lines == expected_stderr);
}

TEST_CASE("Windows backend reports an unrequested exit once and finished stop is a no-op",
          "[process][windows][callbacks]") {
    TemporaryFixture fixture;
    auto instance = launch_check_instance(fixture.working_directory());
    instance.command.args = {"exit", "3"};

    std::mutex mutex;
    std::condition_variable changed;
    std::vector<stackpad::ProcessExit> exits;
    auto backend = stackpad::makeProcessBackend();
    auto started = backend->start(instance, {
        {},
        [&](const stackpad::InstanceId&, stackpad::ProcessExit exit) {
            {
                std::lock_guard lock(mutex);
                exits.push_back(exit);
            }
            changed.notify_all();
        }
    });
    REQUIRE(started.has_value());
    auto run = std::move(*started);
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return !exits.empty(); }));
        REQUIRE(exits.size() == 1);
        CHECK(exits.front().code == 3);
        CHECK_FALSE(exits.front().forced);
        CHECK(exits.front().cause == stackpad::ProcessExitCause::Unrequested);
    }
    REQUIRE(backend->stop(*run).has_value());
    {
        std::lock_guard lock(mutex);
        CHECK(exits.size() == 1);
    }
}

TEST_CASE("Windows backend reports requested forced stop after draining output",
          "[process][windows][callbacks]") {
    TemporaryFixture fixture;
    auto instance = launch_check_instance(fixture.working_directory());
    instance.command.args = {"ignore-term"};

    std::mutex mutex;
    std::condition_variable changed;
    bool ready = false;
    bool exited = false;
    bool line_after_exit = false;
    std::optional<stackpad::ProcessExit> exit;
    auto backend = stackpad::makeProcessBackend();
    auto started = backend->start(instance, {
        [&](const stackpad::InstanceId&, const stackpad::LogLine& line) {
            std::lock_guard lock(mutex);
            if (exited) line_after_exit = true;
            if (line.text == "ready") {
                ready = true;
                changed.notify_all();
            }
        },
        [&](const stackpad::InstanceId&, stackpad::ProcessExit result) {
            {
                std::lock_guard lock(mutex);
                exit = result;
                exited = true;
            }
            changed.notify_all();
        }
    });
    REQUIRE(started.has_value());
    auto run = std::move(*started);
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return ready; }));
    }
    REQUIRE(backend->stop(*run).has_value());
    {
        std::lock_guard lock(mutex);
        REQUIRE(exit.has_value());
        CHECK(exit->forced);
        CHECK(exit->cause == stackpad::ProcessExitCause::RequestedStop);
        CHECK_FALSE(line_after_exit);
    }
}

TEST_CASE("Windows backend reports the actual exit code for a forced stop",
          "[process][windows][callbacks]") {
    TemporaryFixture fixture;
    std::mutex mutex;
    std::vector<stackpad::ProcessExit> exits;
    auto backend = stackpad::makeProcessBackend();
    auto started = backend->start(
        launch_check_instance(fixture.working_directory(), true), {
            {},
            [&](const stackpad::InstanceId&, stackpad::ProcessExit result) {
                std::lock_guard lock(mutex);
                exits.push_back(result);
            }
        });
    REQUIRE(started.has_value());
    auto run = std::move(*started);

    LaunchMarker marker;
    REQUIRE(wait_for_marker(fixture.marker(), marker));
    REQUIRE(marker.process_id != 0);
    const auto process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,
                                     FALSE, marker.process_id);
    REQUIRE(process != nullptr);
    REQUIRE(WaitForSingleObject(process, 0) == WAIT_TIMEOUT);

    run.reset();
    const auto release_stopped_process = WaitForSingleObject(process, 0) == WAIT_OBJECT_0;
    std::size_t callbacks_on_release = 0;
    {
        std::lock_guard lock(mutex);
        callbacks_on_release = exits.size();
    }
    if (!release_stopped_process) {
        REQUIRE(backend->stopAll().has_value());
    }
    DWORD actual_exit_code = 0;
    REQUIRE(GetExitCodeProcess(process, &actual_exit_code));
    CHECK(actual_exit_code != STILL_ACTIVE);
    {
        std::lock_guard lock(mutex);
        CHECK(release_stopped_process);
        CHECK(callbacks_on_release == 1);
        REQUIRE(exits.size() == 1);
        CHECK(exits.front().code == actual_exit_code);
        CHECK(exits.front().forced);
        CHECK(exits.front().cause == stackpad::ProcessExitCause::RequestedStop);
    }
    CloseHandle(process);
}

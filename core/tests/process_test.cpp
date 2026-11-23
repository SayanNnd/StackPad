#include "stackpad/process.hpp"
#include "stackpad/classify.hpp"

#include <catch2/catch_test_macros.hpp>

#include <Windows.h>
#include <TlHelp32.h>
#include <Psapi.h>

#include <algorithm>
#include <array>
#include <charconv>
#include <chrono>
#include <condition_variable>
#include <filesystem>
#include <fstream>
#include <memory>
#include <optional>
#include <stdexcept>
#include <string>
#include <system_error>
#include <thread>
#include <mutex>
#include <map>
#include <utility>
#include <vector>

using namespace std::chrono_literals;

namespace {

struct CloseHandleOnExit {
    void operator()(void* handle) const {
        if (handle && handle != INVALID_HANDLE_VALUE) CloseHandle(handle);
    }
};
using ScopedHandle = std::unique_ptr<void, CloseHandleOnExit>;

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

TEST_CASE("Windows backend attributes error-looking output to its own instance",
          "[process][windows][callbacks]") {
    std::mutex mutex;
    std::condition_variable changed;
    std::map<stackpad::InstanceId, std::vector<std::string>> lines{
        {"only-error", {}}, {"benign", {}}};
    std::map<stackpad::InstanceId, std::optional<stackpad::ProcessExit>> exits{
        {"only-error", std::nullopt}, {"benign", std::nullopt}};
    std::map<stackpad::InstanceId, std::size_t> errorCounts{
        {"only-error", 0}, {"benign", 0}};
    std::vector<stackpad::InstanceId> unknownIds;
    const stackpad::LineClassifier classifier;
    stackpad::ProcessCallbacks callbacks{
            [&](const stackpad::InstanceId& id, const stackpad::LogLine& line) {
                std::lock_guard lock(mutex);
                const auto found = lines.find(id);
                if (found == lines.end()) {
                    unknownIds.push_back(id);
                } else {
                    found->second.push_back(line.text);
                    if (classifier.isErrorLooking(line.text)) ++errorCounts.at(id);
                }
                changed.notify_all();
            },
            [&](const stackpad::InstanceId& id, stackpad::ProcessExit exit) {
                std::lock_guard lock(mutex);
                const auto found = exits.find(id);
                if (found == exits.end()) unknownIds.push_back(id);
                else found->second = exit;
                changed.notify_all();
            }};
    auto backend = stackpad::makeProcessBackend();
    stackpad::Instance instances[2];
    for (std::size_t i = 0; i != 2; ++i) {
        instances[i].id = i == 0 ? "only-error" : "benign";
        instances[i].workingDir = std::filesystem::current_path();
        instances[i].command.executable = STACKPAD_TESTHELPER_PATH;
        instances[i].command.args = {"emit", i == 0 ? "error: fixture failure" : "server ready"};
    }
    auto first = backend->start(instances[0], callbacks);
    REQUIRE(first.has_value());
    auto second = backend->start(instances[1], callbacks);
    REQUIRE(second.has_value());
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] {
            return exits.at("only-error") && exits.at("benign");
        }));
        CHECK(unknownIds.empty());
        CHECK(errorCounts.at("only-error") == 1);
        CHECK(errorCounts.at("benign") == 0);
        REQUIRE(lines.at("only-error").size() == 1);
        REQUIRE(lines.at("benign").size() == 1);
        CHECK(lines.at("only-error")[0] == "error: fixture failure");
        CHECK(lines.at("benign")[0] == "server ready");
        CHECK(exits.at("only-error")->code == 0);
        CHECK(exits.at("benign")->code == 0);
    }
    first->reset();
    second->reset();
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

DWORD parent_process_id(DWORD process_id) {
    ScopedHandle snapshot(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
    if (!snapshot || snapshot.get() == INVALID_HANDLE_VALUE) return 0;
    PROCESSENTRY32W entry{sizeof(entry)};
    if (!Process32FirstW(snapshot.get(), &entry)) return 0;
    do {
        if (entry.th32ProcessID == process_id) return entry.th32ParentProcessID;
    } while (Process32NextW(snapshot.get(), &entry));
    return 0;
}

DWORD direct_child_process_id(DWORD process_id) {
    ScopedHandle snapshot(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
    if (!snapshot || snapshot.get() == INVALID_HANDLE_VALUE) return 0;
    PROCESSENTRY32W entry{sizeof(entry)};
    if (!Process32FirstW(snapshot.get(), &entry)) return 0;
    do {
        if (entry.th32ParentProcessID == process_id &&
            _wcsicmp(entry.szExeFile, L"testhelper.exe") == 0) {
            return entry.th32ProcessID;
        }
    } while (Process32NextW(snapshot.get(), &entry));
    return 0;
}

class ScopedConsoleDetach {
public:
    ScopedConsoleDetach() : handles_{GetStdHandle(STD_INPUT_HANDLE),
                                    GetStdHandle(STD_OUTPUT_HANDLE),
                                    GetStdHandle(STD_ERROR_HANDLE)} {
        std::vector<DWORD> processes(32);
        auto count = GetConsoleProcessList(processes.data(),
                                           static_cast<DWORD>(processes.size()));
        if (count == 0) {
            const auto error = GetLastError();
            REQUIRE((error == ERROR_INVALID_HANDLE || error == ERROR_INVALID_PARAMETER));
            was_detached_ = true;
            return;
        }
        if (count > static_cast<DWORD>(processes.size())) {
            processes.resize(count);
            count = GetConsoleProcessList(processes.data(),
                                          static_cast<DWORD>(processes.size()));
        }
        REQUIRE(count != 0);
        processes.resize(count);
        const auto parent_id = parent_process_id(GetCurrentProcessId());
        if (std::find(processes.begin(), processes.end(), parent_id) != processes.end()) {
            console_process_ = parent_id;
        } else {
            const auto peer = std::find_if(processes.begin(), processes.end(),
                                           [](DWORD process_id) {
                                               return process_id != GetCurrentProcessId();
                                           });
            REQUIRE(peer != processes.end());
            console_process_ = *peer;
        }
        console_process_handle_.reset(OpenProcess(SYNCHRONIZE, FALSE, console_process_));
        REQUIRE(console_process_handle_ != nullptr);
        REQUIRE(FreeConsole());
        detached_ = true;
    }

    ~ScopedConsoleDetach() {
        if (detached_ && console_process_ != 0 && AttachConsole(console_process_)) {
            restore_standard_handles();
        }
    }

    bool restore() {
        if (was_detached_) {
            return consoleless() && standard_handles_unchanged();
        }
        if (detached_) {
            if (!AttachConsole(console_process_)) return false;
            detached_ = false;
        }
        return restore_standard_handles() && !consoleless();
    }

    bool consoleless() const {
        std::array<DWORD, 1> process{};
        SetLastError(ERROR_SUCCESS);
        if (GetConsoleProcessList(process.data(), 1) != 0) return false;
        const auto error = GetLastError();
        return error == ERROR_INVALID_HANDLE || error == ERROR_INVALID_PARAMETER;
    }

    bool standard_handles_unchanged() const {
        return handles_[0] == GetStdHandle(STD_INPUT_HANDLE) &&
               handles_[1] == GetStdHandle(STD_OUTPUT_HANDLE) &&
               handles_[2] == GetStdHandle(STD_ERROR_HANDLE);
    }

private:
    bool restore_standard_handles() const {
        return SetStdHandle(STD_INPUT_HANDLE, handles_[0]) &&
               SetStdHandle(STD_OUTPUT_HANDLE, handles_[1]) &&
               SetStdHandle(STD_ERROR_HANDLE, handles_[2]) &&
               standard_handles_unchanged();
    }

    std::array<HANDLE, 3> handles_;
    DWORD console_process_ = 0;
    ScopedHandle console_process_handle_;
    bool detached_ = false;
    bool was_detached_ = false;
};

} // namespace

TEST_CASE("Windows backend samples owned process metrics and rejects ended runs",
          "[process][windows][metrics]") {
    TemporaryFixture fixture;
    auto backend = stackpad::makeProcessBackend();
    auto instance = launch_check_instance(fixture.working_directory());
    instance.command.args = {"spawn-memory-grandchild"};
    std::mutex mutex;
    std::condition_variable changed;
    DWORD child_id = 0;
    auto started = backend->start(instance, {
        [&](const stackpad::InstanceId&, const stackpad::LogLine& line) {
            DWORD parsed = 0;
            const auto [end, error] = std::from_chars(line.text.data(),
                                                       line.text.data() + line.text.size(), parsed);
            if (error == std::errc{} && end == line.text.data() + line.text.size()) {
                std::lock_guard lock(mutex);
                child_id = parsed;
                changed.notify_all();
            }
        }, {}});
    REQUIRE(started.has_value());
    auto run = std::move(*started);
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return child_id != 0; }));
    }
    const auto child = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, child_id);
    const ScopedHandle child_handle(child);
    REQUIRE(child_handle != nullptr);
    PROCESS_MEMORY_COUNTERS_EX child_memory{};
    child_memory.cb = sizeof(child_memory);
    const auto memory_deadline = std::chrono::steady_clock::now() + 10s;
    bool child_committed = false;
    while (std::chrono::steady_clock::now() < memory_deadline) {
        if (GetProcessMemoryInfo(child_handle.get(), reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&child_memory),
                                 sizeof(child_memory)) &&
            child_memory.WorkingSetSize >= 48ULL * 1024 * 1024) {
            child_committed = true;
            break;
        }
        std::this_thread::yield();
    }
    REQUIRE(child_committed);
    const auto first = backend->sampleMetrics(*run);
    REQUIRE(first.has_value());
    CHECK_FALSE(first->cpuPercent);
    CHECK(first->workingSetBytes >= 48ULL * 1024 * 1024);

    std::optional<stackpad::ProcessMetrics> sample;
    const auto deadline = std::chrono::steady_clock::now() + 10s;
    while (std::chrono::steady_clock::now() < deadline && (!sample || !sample->cpuPercent)) {
        auto result = backend->sampleMetrics(*run);
        if (result && result->cpuPercent) sample = *result;
        else std::this_thread::yield();
    }
    REQUIRE(sample);
    REQUIRE(sample->cpuPercent);
    CHECK(*sample->cpuPercent >= 0.0);
    CHECK(*sample->cpuPercent <= 100.0);
    CHECK(sample->workingSetBytes > 0);

    REQUIRE(backend->stop(*run));
    CHECK_FALSE(backend->sampleMetrics(*run));
}

TEST_CASE("Windows backend CPU percentage matches owned child CPU utilization",
          "[process][windows][metrics]") {
    TemporaryFixture fixture;
    auto backend = stackpad::makeProcessBackend();
    auto instance = launch_check_instance(fixture.working_directory());
    instance.command.args = {"spawn-cpu-child"};
    std::mutex mutex;
    std::condition_variable changed;
    DWORD child_id = 0;
    auto started = backend->start(instance, {
        [&](const stackpad::InstanceId&, const stackpad::LogLine& line) {
            DWORD parsed = 0;
            const auto [end, error] = std::from_chars(line.text.data(),
                                                       line.text.data() + line.text.size(), parsed);
            if (error == std::errc{} && end == line.text.data() + line.text.size()) {
                std::lock_guard lock(mutex);
                child_id = parsed;
                changed.notify_all();
            }
        }, {}});
    REQUIRE(started.has_value());
    auto run = std::move(*started);

    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return child_id != 0; }));
    }
    const auto child = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, child_id);
    const ScopedHandle child_handle(child);
    REQUIRE(child_handle != nullptr);
    const auto baseline = backend->sampleMetrics(*run);
    REQUIRE(baseline);
    REQUIRE_FALSE(baseline->cpuPercent);
    const auto ticks = [](FILETIME value) {
        return (static_cast<std::uint64_t>(value.dwHighDateTime) << 32) | value.dwLowDateTime;
    };
    FILETIME creation{}, exit{}, kernel_before{}, user_before{};
    REQUIRE(GetProcessTimes(child_handle.get(), &creation, &exit, &kernel_before, &user_before));
    const auto wall_start = std::chrono::steady_clock::now();
    const auto cpu_deadline = wall_start + 10s;
    std::uint64_t cpu_ticks = 0;
    FILETIME kernel_after{}, user_after{};
    while (std::chrono::steady_clock::now() < cpu_deadline) {
        REQUIRE(GetProcessTimes(child_handle.get(), &creation, &exit, &kernel_after, &user_after));
        cpu_ticks = ticks(kernel_after) - ticks(kernel_before) +
                    ticks(user_after) - ticks(user_before);
        if (cpu_ticks >= 2'000'000) break;
        std::this_thread::sleep_for(20ms);
    }
    REQUIRE(cpu_ticks >= 2'000'000);
    const auto second = backend->sampleMetrics(*run);
    const auto wall_end = std::chrono::steady_clock::now();
    REQUIRE(second);
    REQUIRE(second->cpuPercent);
    REQUIRE(GetProcessTimes(child_handle.get(), &creation, &exit, &kernel_after, &user_after));
    const auto wall = std::chrono::duration<double>(wall_end - wall_start).count();
    const auto cpu_seconds =
        static_cast<double>(ticks(kernel_after) - ticks(kernel_before) +
                            ticks(user_after) - ticks(user_before)) / 1e7;
    const auto expected = 100.0 * cpu_seconds /
        (wall * static_cast<double>(GetActiveProcessorCount(ALL_PROCESSOR_GROUPS)));
    CHECK(*second->cpuPercent > 0.0);
    CHECK(*second->cpuPercent >= expected * 0.5);
    CHECK(*second->cpuPercent <= expected * 1.5 + 0.5);
    REQUIRE(backend->stop(*run));
}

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

TEST_CASE("Windows backend stops one instance without affecting another",
          "[process][windows][job]") {
    TemporaryFixture first_fixture;
    TemporaryFixture second_fixture;
    auto backend = stackpad::makeProcessBackend();
    auto first = backend->start(launch_check_instance(first_fixture.working_directory(), true), {});
    auto second = backend->start(launch_check_instance(second_fixture.working_directory(), true), {});
    REQUIRE(first.has_value());
    REQUIRE(second.has_value());
    auto first_run = std::move(*first);
    auto second_run = std::move(*second);

    LaunchMarker first_marker;
    LaunchMarker second_marker;
    REQUIRE(wait_for_marker(first_fixture.marker(), first_marker));
    REQUIRE(wait_for_marker(second_fixture.marker(), second_marker));
    const ScopedHandle first_process(OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                                                 FALSE, first_marker.process_id));
    const ScopedHandle second_process(OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                                                  FALSE, second_marker.process_id));
    REQUIRE(first_process != nullptr);
    REQUIRE(second_process != nullptr);
    BOOL first_in_job = FALSE;
    BOOL second_in_job = FALSE;
    REQUIRE(IsProcessInJob(first_process.get(), nullptr, &first_in_job));
    REQUIRE(IsProcessInJob(second_process.get(), nullptr, &second_in_job));
    CHECK(first_in_job);
    CHECK(second_in_job);

    REQUIRE(backend->stop(*first_run).has_value());
    CHECK(WaitForSingleObject(first_process.get(), 5'000) == WAIT_OBJECT_0);
    CHECK(WaitForSingleObject(second_process.get(), 0) == WAIT_TIMEOUT);
    CHECK(backend->stop(*second_run).has_value());
    CHECK(WaitForSingleObject(second_process.get(), 5'000) == WAIT_OBJECT_0);
}

TEST_CASE("Windows backend sends Ctrl+Break only to the requested detached run",
          "[process][windows][callbacks]") {
    ScopedConsoleDetach detached_host;
    TemporaryFixture first_fixture;
    TemporaryFixture second_fixture;
    std::mutex mutex;
    std::condition_variable changed;
    std::array<bool, 2> ready{};
    std::array<bool, 2> acknowledged{};
    std::array<std::optional<stackpad::ProcessExit>, 2> exits;
    auto backend = stackpad::makeProcessBackend();
    const auto callbacks = [&](std::size_t index) {
        return stackpad::ProcessCallbacks{
            [&, index](const stackpad::InstanceId&, const stackpad::LogLine& line) {
                {
                    std::lock_guard lock(mutex);
                    if (line.text == "ready") ready[index] = true;
                    if (line.text == "ack") acknowledged[index] = true;
                }
                changed.notify_all();
            },
            [&, index](const stackpad::InstanceId&, stackpad::ProcessExit exit) {
                {
                    std::lock_guard lock(mutex);
                    exits[index] = exit;
                }
                changed.notify_all();
            }
        };
    };
    auto first_instance = launch_check_instance(first_fixture.working_directory());
    auto second_instance = launch_check_instance(second_fixture.working_directory());
    first_instance.id = "cooperative-a";
    second_instance.id = "cooperative-b";
    first_instance.command.args = {"cooperative-stop"};
    second_instance.command.args = {"cooperative-stop"};
    auto first = backend->start(first_instance, callbacks(0));
    REQUIRE(first.has_value());
    auto first_run = std::move(*first);
    auto second = backend->start(second_instance, callbacks(1));
    REQUIRE(second.has_value());
    auto second_run = std::move(*second);
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return ready[0] && ready[1]; }));
    }

    REQUIRE(backend->stop(*first_run).has_value());
    CHECK(detached_host.consoleless());
    CHECK(detached_host.standard_handles_unchanged());
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return exits[0].has_value(); }));
        REQUIRE(acknowledged[0]);
        REQUIRE(exits[0].has_value());
        CHECK(exits[0]->code == 37);
        CHECK_FALSE(exits[0]->forced);
        CHECK(exits[0]->cause == stackpad::ProcessExitCause::RequestedStop);
        CHECK_FALSE(changed.wait_for(lock, 500ms,
                                     [&] { return acknowledged[1] || exits[1].has_value(); }));
        CHECK_FALSE(acknowledged[1]);
        CHECK_FALSE(exits[1].has_value());
    }
    REQUIRE(backend->stop(*second_run).has_value());
    CHECK(detached_host.consoleless());
    CHECK(detached_host.standard_handles_unchanged());
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return exits[1].has_value(); }));
        REQUIRE(acknowledged[1]);
        CHECK(exits[1]->code == 37);
        CHECK_FALSE(exits[1]->forced);
        CHECK(exits[1]->cause == stackpad::ProcessExitCause::RequestedStop);
    }
    REQUIRE(detached_host.restore());
}

TEST_CASE("Windows backend gives a signaled grandchild time to exit after its launcher exits",
          "[process][windows][job]") {
    ScopedConsoleDetach detached_host;
    TemporaryFixture fixture;
    auto instance = launch_check_instance(fixture.working_directory());
    instance.command.args = {"quick-stop-grandchild"};

    std::mutex mutex;
    std::condition_variable changed;
    DWORD child_id = 0;
    std::optional<stackpad::ProcessExit> exit;
    auto backend = stackpad::makeProcessBackend();
    auto started = backend->start(instance, {
        [&](const stackpad::InstanceId&, const stackpad::LogLine& line) {
            DWORD parsed = 0;
            const auto [end, error] = std::from_chars(line.text.data(),
                                                       line.text.data() + line.text.size(), parsed);
            if (error == std::errc{} && end == line.text.data() + line.text.size()) {
                {
                    std::lock_guard lock(mutex);
                    child_id = parsed;
                }
                changed.notify_all();
            }
        },
        [&](const stackpad::InstanceId&, stackpad::ProcessExit value) {
            {
                std::lock_guard lock(mutex);
                exit = value;
            }
            changed.notify_all();
        }
    });
    REQUIRE(started.has_value());
    auto run = std::move(*started);
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return child_id != 0; }));
    }
    const DWORD launcher_id = parent_process_id(child_id);
    REQUIRE(launcher_id != 0);
    const auto ack_name = L"Local\\StackPad-6-3-ack-" + std::to_wstring(launcher_id);
    const ScopedHandle acknowledged(OpenEventW(SYNCHRONIZE, FALSE, ack_name.c_str()));
    const ScopedHandle child(OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                                         FALSE, child_id));
    const ScopedHandle launcher(OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                                            FALSE, launcher_id));
    REQUIRE(acknowledged != nullptr);
    REQUIRE(child != nullptr);
    REQUIRE(launcher != nullptr);
    REQUIRE(WaitForSingleObject(child.get(), 0) == WAIT_TIMEOUT);
    REQUIRE(WaitForSingleObject(launcher.get(), 0) == WAIT_TIMEOUT);

    REQUIRE(backend->stop(*run).has_value());
    CHECK(detached_host.consoleless());
    CHECK(WaitForSingleObject(acknowledged.get(), 5'000) == WAIT_OBJECT_0);
    CHECK(WaitForSingleObject(launcher.get(), 5'000) == WAIT_OBJECT_0);
    CHECK(WaitForSingleObject(child.get(), 5'000) == WAIT_OBJECT_0);
    DWORD child_exit = STILL_ACTIVE;
    REQUIRE(GetExitCodeProcess(child.get(), &child_exit));
    CHECK(child_exit == 49);
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return exit.has_value(); }));
        REQUIRE(exit.has_value());
        CHECK(exit->code == 37);
        CHECK_FALSE(exit->forced);
        CHECK(exit->cause == stackpad::ProcessExitCause::RequestedStop);
    }
    CHECK(detached_host.standard_handles_unchanged());
    REQUIRE(detached_host.restore());
}

TEST_CASE("Windows backend stops a launcher and its spawned grandchild together",
          "[process][windows][job]") {
    TemporaryFixture fixture;
    auto instance = launch_check_instance(fixture.working_directory());
    instance.command.args = {"spawn-grandchild"};

    std::mutex mutex;
    std::condition_variable changed;
    DWORD child_id = 0;
    auto backend = stackpad::makeProcessBackend();
    auto started = backend->start(instance, {
        [&](const stackpad::InstanceId&, const stackpad::LogLine& line) {
            DWORD parsed = 0;
            const auto [end, error] = std::from_chars(line.text.data(),
                                                       line.text.data() + line.text.size(), parsed);
            if (error == std::errc{} && end == line.text.data() + line.text.size()) {
                {
                    std::lock_guard lock(mutex);
                    child_id = parsed;
                }
                changed.notify_all();
            }
        },
        {}
    });
    REQUIRE(started.has_value());
    auto run = std::move(*started);
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return child_id != 0; }));
    }
    const DWORD launcher_id = parent_process_id(child_id);
    REQUIRE(launcher_id != 0);
    const ScopedHandle launcher(OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                                            FALSE, launcher_id));
    const ScopedHandle child(OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                                         FALSE, child_id));
    REQUIRE(launcher != nullptr);
    REQUIRE(child != nullptr);
    BOOL launcher_in_job = FALSE;
    BOOL child_in_job = FALSE;
    REQUIRE(IsProcessInJob(launcher.get(), nullptr, &launcher_in_job));
    REQUIRE(IsProcessInJob(child.get(), nullptr, &child_in_job));
    CHECK(launcher_in_job);
    CHECK(child_in_job);
    REQUIRE(WaitForSingleObject(launcher.get(), 0) == WAIT_TIMEOUT);
    REQUIRE(WaitForSingleObject(child.get(), 0) == WAIT_TIMEOUT);

    REQUIRE(backend->stop(*run).has_value());
    CHECK(WaitForSingleObject(launcher.get(), 5'000) == WAIT_OBJECT_0);
    CHECK(WaitForSingleObject(child.get(), 5'000) == WAIT_OBJECT_0);
}

TEST_CASE("Windows backend stopAll drains multiple owned trees and exits once",
          "[process][windows][job]") {
    TemporaryFixture fixture;
    auto backend = stackpad::makeProcessBackend();
    std::vector<ScopedHandle> processes;
    std::mutex mutex;
    std::condition_variable changed;
    std::vector<DWORD> child_ids;
    std::vector<stackpad::InstanceId> exits;
    std::vector<std::unique_ptr<stackpad::ProcessHandle>> runs;
    for (int i = 0; i < 2; ++i) {
        auto instance = launch_check_instance(fixture.working_directory());
        instance.id += std::to_string(i);
        instance.command.args = {"spawn-grandchild"};
        auto started = backend->start(instance, {
            [&](const stackpad::InstanceId&, const stackpad::LogLine& line) {
                DWORD id = 0;
                const auto [end, error] = std::from_chars(line.text.data(),
                    line.text.data() + line.text.size(), id);
                if (error == std::errc{} && end == line.text.data() + line.text.size()) {
                    { std::lock_guard lock(mutex); child_ids.push_back(id); }
                    changed.notify_all();
                }
            },
            [&](const stackpad::InstanceId& id, stackpad::ProcessExit) {
                std::lock_guard lock(mutex);
                exits.push_back(id);
            }});
        REQUIRE(started.has_value());
        runs.push_back(std::move(*started));
    }
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return child_ids.size() == 2; }));
        for (auto id : child_ids) {
            const auto launcher_id = parent_process_id(id);
            REQUIRE(launcher_id != 0);
            processes.emplace_back(OpenProcess(SYNCHRONIZE, FALSE, launcher_id));
            processes.emplace_back(OpenProcess(SYNCHRONIZE, FALSE, id));
            REQUIRE(processes[processes.size() - 2] != nullptr);
            REQUIRE(processes.back() != nullptr);
        }
    }
    REQUIRE(backend->stopAll().has_value());
    for (const auto& process : processes)
        CHECK(WaitForSingleObject(process.get(), 5'000) == WAIT_OBJECT_0);
    {
        std::lock_guard lock(mutex);
        CHECK(exits.size() == 2);
        CHECK(exits[0] != exits[1]);
    }
    CHECK(backend->stopAll().has_value());
    { std::lock_guard lock(mutex); CHECK(exits.size() == 2); }
}

TEST_CASE("Windows backend token release stops its active tree and drains callbacks",
          "[process][windows][job]") {
    TemporaryFixture fixture;
    auto instance = launch_check_instance(fixture.working_directory());
    instance.command.args = {"spawn-grandchild"};
    std::mutex mutex;
    std::condition_variable changed;
    DWORD child_id = 0;
    int lines = 0;
    int exits = 0;
    auto backend = stackpad::makeProcessBackend();
    auto started = backend->start(instance, {
        [&](const stackpad::InstanceId&, const stackpad::LogLine& line) {
            DWORD id = 0;
            const auto [end, error] = std::from_chars(line.text.data(),
                line.text.data() + line.text.size(), id);
            if (error == std::errc{} && end == line.text.data() + line.text.size()) {
                { std::lock_guard lock(mutex); child_id = id; ++lines; }
                changed.notify_all();
            }
        },
        [&](const stackpad::InstanceId&, stackpad::ProcessExit) {
            std::lock_guard lock(mutex);
            ++exits;
        }});
    REQUIRE(started.has_value());
    auto run = std::move(*started);
    { std::unique_lock lock(mutex); REQUIRE(changed.wait_for(lock, 5s, [&] { return child_id != 0; })); }
    const auto launcher_id = parent_process_id(child_id);
    const ScopedHandle launcher(OpenProcess(SYNCHRONIZE, FALSE, launcher_id));
    const ScopedHandle child(OpenProcess(SYNCHRONIZE, FALSE, child_id));
    REQUIRE(launcher != nullptr);
    REQUIRE(child != nullptr);
    run.reset();
    CHECK(WaitForSingleObject(launcher.get(), 5'000) == WAIT_OBJECT_0);
    CHECK(WaitForSingleObject(child.get(), 5'000) == WAIT_OBJECT_0);
    { std::lock_guard lock(mutex); CHECK(lines == 1); CHECK(exits == 1); }
    CHECK(backend->stopAll().has_value());
    { std::lock_guard lock(mutex); CHECK(lines == 1); CHECK(exits == 1); }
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

TEST_CASE("Windows backend keeps concurrent instance output separate and ordered",
          "[process][windows][callbacks]") {
    TemporaryFixture fixture(true);
    const auto ready_one = fixture.working_directory() / "one.ready";
    const auto ready_two = fixture.working_directory() / "two.ready";
    const auto release = fixture.working_directory() / "release";
    std::mutex mutex;
    std::condition_variable changed;
    std::vector<std::pair<stackpad::InstanceId, std::string>> lines;
    std::vector<stackpad::InstanceId> exits;
    auto backend = stackpad::makeProcessBackend();

    const auto make_instance = [&](std::string id, const std::filesystem::path& ready) {
        auto instance = launch_check_instance(fixture.working_directory());
        instance.id = id;
        instance.command.args = {"concurrent-lines", id, ready.filename().string(),
                                 release.filename().string()};
        return instance;
    };
    const auto callbacks = [&] {
        return stackpad::ProcessCallbacks{
            [&](const stackpad::InstanceId& callback_id, const stackpad::LogLine& line) {
                {
                    std::lock_guard lock(mutex);
                    lines.emplace_back(callback_id, line.text);
                }
                changed.notify_all();
            },
            [&](const stackpad::InstanceId& callback_id, stackpad::ProcessExit) {
                {
                    std::lock_guard lock(mutex);
                    exits.push_back(callback_id);
                }
                changed.notify_all();
            }};
    };

    auto started_one = backend->start(make_instance("instance-one", ready_one), callbacks());
    REQUIRE(started_one.has_value());
    auto run_one = std::move(*started_one);
    auto started_two = backend->start(make_instance("instance-two", ready_two), callbacks());
    REQUIRE(started_two.has_value());
    auto run_two = std::move(*started_two);

    const auto deadline = std::chrono::steady_clock::now() + 5s;
    while ((!std::filesystem::exists(ready_one) || !std::filesystem::exists(ready_two)) &&
           std::chrono::steady_clock::now() < deadline) {
        std::this_thread::yield();
    }
    REQUIRE(std::filesystem::exists(ready_one));
    REQUIRE(std::filesystem::exists(ready_two));
    std::ofstream(release).put('\n');
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return exits.size() == 2; }));
    }

    CHECK(backend->stop(*run_one).has_value());
    CHECK(backend->stop(*run_two).has_value());
    std::vector<std::string> one_lines;
    std::vector<std::string> two_lines;
    {
        std::lock_guard lock(mutex);
        CHECK(lines.size() == 40);
        for (const auto& [id, text] : lines) {
            if (id == "instance-one") one_lines.push_back(text);
            else if (id == "instance-two") two_lines.push_back(text);
            else FAIL("unexpected instance id: " << id);
        }
    }
    std::vector<std::string> expected_one;
    std::vector<std::string> expected_two;
    for (int i = 1; i <= 20; ++i) {
        expected_one.push_back("instance-one:" + std::to_string(i));
        expected_two.push_back("instance-two:" + std::to_string(i));
    }
    CHECK(one_lines == expected_one);
    CHECK(two_lines == expected_two);
}

TEST_CASE("Windows backend isolates a failed instance from a blocked survivor",
          "[process][windows][callbacks]") {
    TemporaryFixture fixture(true);
    const auto ready = fixture.working_directory() / "survivor.ready";
    const auto release = fixture.working_directory() / "survivor.release";
    std::mutex mutex;
    std::condition_variable changed;
    std::vector<std::pair<stackpad::InstanceId, stackpad::ProcessExit>> exits;
    std::vector<std::pair<stackpad::InstanceId, std::string>> lines;
    auto backend = stackpad::makeProcessBackend();
    const auto callbacks = [&] {
        return stackpad::ProcessCallbacks{
            [&](const stackpad::InstanceId& id, const stackpad::LogLine& line) {
                {
                    std::lock_guard lock(mutex);
                    lines.emplace_back(id, line.text);
                }
                changed.notify_all();
            },
            [&](const stackpad::InstanceId& id, stackpad::ProcessExit exit) {
                {
                    std::lock_guard lock(mutex);
                    exits.emplace_back(id, exit);
                }
                changed.notify_all();
            }};
    };

    auto survivor = launch_check_instance(fixture.working_directory());
    survivor.id = "survivor";
    survivor.command.args = {"concurrent-lines", survivor.id, ready.filename().string(),
                             release.filename().string()};
    auto started_survivor = backend->start(survivor, callbacks());
    REQUIRE(started_survivor.has_value());
    auto survivor_run = std::move(*started_survivor);

    const auto ready_deadline = std::chrono::steady_clock::now() + 5s;
    while (!std::filesystem::exists(ready) &&
           std::chrono::steady_clock::now() < ready_deadline) {
        std::this_thread::yield();
    }
    REQUIRE(std::filesystem::exists(ready));

    auto failing = launch_check_instance(fixture.working_directory());
    failing.id = "failing";
    failing.command.args = {"exit", "7"};
    auto started_failing = backend->start(failing, callbacks());
    REQUIRE(started_failing.has_value());
    auto failing_run = std::move(*started_failing);
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] {
            return std::any_of(exits.begin(), exits.end(), [](const auto& entry) {
                return entry.first == "failing";
            });
        }));
        REQUIRE(exits.size() == 1);
        CHECK(exits.front().second.code == 7);
        CHECK(exits.front().second.cause == stackpad::ProcessExitCause::Unrequested);
        CHECK(lines.empty());
    }

    std::ofstream(release).put('\n');
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return exits.size() == 2; }));
    }
    CHECK(backend->stop(*failing_run).has_value());
    CHECK(backend->stop(*survivor_run).has_value());
    {
        std::lock_guard lock(mutex);
        REQUIRE(exits.size() == 2);
        CHECK(exits[1].first == "survivor");
        CHECK(exits[1].second.code == 0);
        CHECK(exits[1].second.cause == stackpad::ProcessExitCause::Unrequested);
        REQUIRE(lines.size() == 20);
        for (int i = 1; i <= 20; ++i) {
            CHECK(lines[static_cast<std::size_t>(i - 1)].first == "survivor");
            CHECK(lines[static_cast<std::size_t>(i - 1)].second ==
                  "survivor:" + std::to_string(i));
        }
    }
}

TEST_CASE("Windows backend reports an unrequested exit once and finished stop is a no-op",
          "[process][windows][callbacks]") {
    TemporaryFixture fixture;
    TemporaryFixture peer_fixture;
    auto instance = launch_check_instance(fixture.working_directory());
    instance.command.args = {"exit", "3"};

    std::mutex mutex;
    std::condition_variable changed;
    std::vector<stackpad::ProcessExit> exits;
    auto backend = stackpad::makeProcessBackend();
    auto peer = backend->start(
        launch_check_instance(peer_fixture.working_directory(), true), {});
    REQUIRE(peer.has_value());
    auto peer_run = std::move(*peer);
    LaunchMarker peer_marker;
    REQUIRE(wait_for_marker(peer_fixture.marker(), peer_marker));
    const ScopedHandle peer_process(OpenProcess(
        SYNCHRONIZE, FALSE, peer_marker.process_id));
    REQUIRE(peer_process != nullptr);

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
    REQUIRE(backend->stop(*run).has_value());
    {
        std::lock_guard lock(mutex);
        CHECK(exits.size() == 1);
        CHECK(exits.front().code == 3);
        CHECK_FALSE(exits.front().forced);
        CHECK(exits.front().cause == stackpad::ProcessExitCause::Unrequested);
    }
    CHECK(WaitForSingleObject(peer_process.get(), 0) == WAIT_TIMEOUT);
    REQUIRE(backend->stop(*peer_run).has_value());
    CHECK(WaitForSingleObject(peer_process.get(), 5'000) == WAIT_OBJECT_0);
}

TEST_CASE("Windows backend reports requested forced stop after draining output",
          "[process][windows][callbacks]") {
    ScopedConsoleDetach detached_host;
    TemporaryFixture fixture;
    auto instance = launch_check_instance(fixture.working_directory());
    instance.command.args = {"ignore-term"};

    std::mutex mutex;
    std::condition_variable changed;
    bool ready = false;
    bool acknowledged = false;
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
            }
            if (line.text == "ack") acknowledged = true;
            changed.notify_all();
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
    const auto process_id = direct_child_process_id(GetCurrentProcessId());
    REQUIRE(process_id != 0);
    const ScopedHandle process(OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                                           FALSE, process_id));
    REQUIRE(process != nullptr);
    REQUIRE(WaitForSingleObject(process.get(), 0) == WAIT_TIMEOUT);
    const auto stop_started = std::chrono::steady_clock::now();
    REQUIRE(backend->stop(*run).has_value());
    const auto stop_elapsed = std::chrono::steady_clock::now() - stop_started;
    CHECK(stop_elapsed >= 400ms);
    CHECK(stop_elapsed < 5s);
    CHECK(WaitForSingleObject(process.get(), 5'000) == WAIT_OBJECT_0);
    DWORD actual_exit_code = STILL_ACTIVE;
    REQUIRE(GetExitCodeProcess(process.get(), &actual_exit_code));
    CHECK(actual_exit_code != STILL_ACTIVE);
    {
        std::lock_guard lock(mutex);
        CHECK(acknowledged);
        REQUIRE(exit.has_value());
        CHECK(exit->code == actual_exit_code);
        CHECK(exit->forced);
        CHECK(exit->cause == stackpad::ProcessExitCause::RequestedStop);
        CHECK_FALSE(line_after_exit);
    }
    CHECK(detached_host.consoleless());
    REQUIRE(detached_host.restore());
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

TEST_CASE("InstanceStatus applies actual backend intentional-stop details",
          "[process][windows][status]") {
    TemporaryFixture fixture;
    auto instance = launch_check_instance(fixture.working_directory());
    instance.command.args = {"ignore-term"};
    std::mutex mutex;
    std::condition_variable changed;
    bool ready = false;
    std::optional<stackpad::ProcessExit> exit;
    auto backend = stackpad::makeProcessBackend();
    auto started = backend->start(instance, {
        [&](const stackpad::InstanceId&, const stackpad::LogLine& line) {
            if (line.text == "ready") {
                {
                    std::lock_guard lock(mutex);
                    ready = true;
                }
                changed.notify_all();
            }
        },
        [&](const stackpad::InstanceId&, stackpad::ProcessExit result) {
            {
                std::lock_guard lock(mutex);
                exit = result;
            }
            changed.notify_all();
        }
    });
    REQUIRE(started.has_value());
    auto run = std::move(*started);
    stackpad::InstanceStatus status;
    REQUIRE(status.transitionTo(stackpad::InstanceState::Starting));
    REQUIRE(status.transitionTo(stackpad::InstanceState::Running));
    {
        std::unique_lock lock(mutex);
        REQUIRE(changed.wait_for(lock, 5s, [&] { return ready; }));
    }
    REQUIRE(backend->stop(*run).has_value());
    {
        std::lock_guard lock(mutex);
        REQUIRE(exit.has_value());
        REQUIRE(exit->cause == stackpad::ProcessExitCause::RequestedStop);
        REQUIRE(status.transitionTo(stackpad::InstanceState::Stopped, *exit));
    }
    CHECK(status.state() == stackpad::InstanceState::Stopped);
    REQUIRE(status.exit().has_value());
    CHECK(status.exit()->code == exit->code);
    CHECK(status.exit()->forced == exit->forced);
    CHECK(status.exit()->cause == exit->cause);
}

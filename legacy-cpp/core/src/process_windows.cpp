#include "stackpad/process.hpp"

#define NOMINMAX
#include <Windows.h>
#include <Psapi.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <memory>
#include <mutex>
#include <stdexcept>
#include <thread>
#include <utility>
#include <vector>

namespace stackpad {
namespace {

struct Handle {
    HANDLE value = nullptr;
    Handle() = default;
    explicit Handle(HANDLE handle) : value(handle) {}
    ~Handle() { if (value && value != INVALID_HANDLE_VALUE) CloseHandle(value); }
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    Handle(Handle&& other) noexcept : value(std::exchange(other.value, nullptr)) {}
    Handle& operator=(Handle&& other) noexcept {
        if (this != &other) {
            if (value && value != INVALID_HANDLE_VALUE) CloseHandle(value);
            value = std::exchange(other.value, nullptr);
        }
        return *this;
    }
    HANDLE get() const { return value; }
};

std::wstring widen(const std::string& text) {
    if (text.empty()) return {};
    const int size = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text.data(),
                                          static_cast<int>(text.size()), nullptr, 0);
    if (!size) throw std::system_error(GetLastError(), std::system_category());
    std::wstring result(size, L'\0');
    if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text.data(),
                             static_cast<int>(text.size()), result.data(), size))
        throw std::system_error(GetLastError(), std::system_category());
    return result;
}

std::wstring quote(const std::wstring& arg, bool always = false) {
    if (!always && arg.empty()) return L"\"\"";
    if (!always && arg.find_first_of(L" \t\n\v\"") == std::wstring::npos) return arg;
    std::wstring out = L"\"";
    size_t slashes = 0;
    for (wchar_t c : arg) {
        if (c == L'\\') { ++slashes; continue; }
        if (c == L'"') out.append(slashes * 2 + 1, L'\\');
        else out.append(slashes, L'\\');
        out += c;
        slashes = 0;
    }
    out.append(slashes * 2, L'\\');
    out += L'"';
    return out;
}

bool sameName(const std::wstring& left, const std::wstring& right) {
    return CompareStringOrdinal(left.data(), static_cast<int>(left.size()),
                                right.data(), static_cast<int>(right.size()), TRUE) == CSTR_EQUAL;
}

std::vector<wchar_t> environmentBlock(const Instance& instance) {
    struct Snapshot {
        LPWCH value = GetEnvironmentStringsW();
        ~Snapshot() { if (value) FreeEnvironmentStringsW(value); }
    } snapshot;
    if (!snapshot.value) throw std::system_error(GetLastError(), std::system_category());
    std::vector<std::pair<std::wstring, std::wstring>> values;
    auto set = [&values](std::wstring name, std::wstring value) {
        auto found = std::find_if(values.begin(), values.end(),
                                  [&](const auto& entry) { return sameName(entry.first, name); });
        if (found == values.end()) values.emplace_back(std::move(name), std::move(value));
        else *found = {std::move(name), std::move(value)};
    };
    auto inherited = snapshot.value;
    for (auto p = inherited; *p; p += wcslen(p) + 1) {
        std::wstring entry(p);
        const auto split = entry.find(L'=' , entry[0] == L'=' ? 1 : 0);
        if (split != std::wstring::npos) {
            set(entry.substr(0, split), entry.substr(split + 1));
        }
    }
    for (const auto& [key, value] : instance.environment) {
        auto name = widen(key);
        auto contents = widen(value);
        if (name.empty() || name.find(L'=') != std::wstring::npos ||
            name.find(L'\0') != std::wstring::npos ||
            contents.find(L'\0') != std::wstring::npos)
            throw std::system_error(std::make_error_code(std::errc::invalid_argument));
        set(std::move(name), std::move(contents));
    }
    std::sort(values.begin(), values.end(), [](const auto& a, const auto& b) {
        return CompareStringOrdinal(a.first.data(), static_cast<int>(a.first.size()),
                                    b.first.data(), static_cast<int>(b.first.size()), TRUE) == CSTR_LESS_THAN;
    });
    std::vector<wchar_t> block;
    for (const auto& [name, value] : values) {
        auto entry = name + L"=" + value;
        block.insert(block.end(), entry.begin(), entry.end());
        block.push_back(L'\0');
    }
    block.push_back(L'\0');
    if (values.empty()) block.push_back(L'\0');
    return block;
}

std::wstring environmentValue(const std::vector<wchar_t>& block, const std::wstring& name) {
    for (auto p = block.data(); *p; p += wcslen(p) + 1) {
        const std::wstring entry(p);
        const auto split = entry.find(L'=');
        if (split != std::wstring::npos && sameName(entry.substr(0, split), name))
            return entry.substr(split + 1);
    }
    return {};
}

bool fileExists(const std::wstring& path) {
    const auto attributes = GetFileAttributesW(path.c_str());
    return attributes != INVALID_FILE_ATTRIBUTES &&
           !(attributes & FILE_ATTRIBUTE_DIRECTORY);
}

std::wstring resolveExecutable(const std::wstring& name, const std::wstring& cwd,
                               const std::vector<wchar_t>& env) {
    const bool explicitPath = name.find_first_of(L"\\/") != std::wstring::npos;
    const auto extension = std::filesystem::path(name).extension().wstring();
    if (!explicitPath && (name.find(L':') != std::wstring::npos))
        throw std::system_error(std::make_error_code(std::errc::invalid_argument));
    auto exists = [&](const std::wstring& candidate) -> std::wstring {
        return fileExists(candidate) ? candidate : std::wstring{};
    };
    auto candidateNames = [&] {
        std::vector<std::wstring> names;
        if (!extension.empty()) names.push_back(name);
        else {
            names.push_back(name + L".cmd");
            names.push_back(name + L".exe");
            names.push_back(name);
        }
        return names;
    }();
    if (explicitPath) {
        if (name.size() >= 2 && name[1] == L':' && (name.size() < 3 || (name[2] != L'\\' && name[2] != L'/')))
            throw std::system_error(std::make_error_code(std::errc::invalid_argument));
        std::filesystem::path path(name);
        if (path.is_relative())
            path = (cwd.empty() ? std::filesystem::current_path() : std::filesystem::path(cwd)) / path;
        const auto stem = path.stem().wstring();
        for (const auto& candidate : candidateNames) {
            const auto suffix = candidate == name ? extension : candidate.substr(name.size());
            if (auto found = exists((path.parent_path() / (stem + suffix)).wstring()); !found.empty())
                return found;
        }
        throw std::system_error(std::make_error_code(std::errc::no_such_file_or_directory));
    }
    auto path = environmentValue(env, L"PATH");
    size_t begin = 0;
    while (begin <= path.size()) {
        const auto end = path.find(L';', begin);
        auto directory = path.substr(begin, end == std::wstring::npos ? end : end - begin);
        if (directory.size() >= 2 && directory.front() == L'"' && directory.back() == L'"')
            directory = directory.substr(1, directory.size() - 2);
        if (!directory.empty()) {
            auto directoryPath = std::filesystem::path(directory);
            if (directoryPath.is_relative())
                directoryPath = (cwd.empty() ? std::filesystem::current_path() : std::filesystem::path(cwd)) / directoryPath;
            for (const auto& candidate : candidateNames) {
                const auto base = (directoryPath / candidate).wstring();
                if (auto found = exists(base); !found.empty()) return found;
            }
        }
        if (end == std::wstring::npos) break;
        begin = end + 1;
    }
    throw std::system_error(std::make_error_code(std::errc::no_such_file_or_directory));
}

bool safeCmdArgument(const std::wstring& value) {
    return value.find_first_of(L"\"%!&|<>^") == std::wstring::npos &&
           std::none_of(value.begin(), value.end(), [](wchar_t c) {
               return c < 32 || c == 127;
           });
}

std::error_code lastError();

bool sendCtrlBreak(HANDLE process, HANDLE job) {
    static std::mutex consoleMutex;
    std::lock_guard lock(consoleMutex);

    const DWORD pid = GetProcessId(process);
    if (!pid || pid == GetCurrentProcessId() ||
        WaitForSingleObject(process, 0) != WAIT_TIMEOUT)
        return false;

    std::array<DWORD, 64> clients{};
    SetLastError(ERROR_SUCCESS);
    const auto initialCount = GetConsoleProcessList(clients.data(), static_cast<DWORD>(clients.size()));
    const auto consoleError = GetLastError();
    if (initialCount != 0 ||
        (consoleError != ERROR_INVALID_PARAMETER && consoleError != ERROR_INVALID_HANDLE))
        return false;
    const auto stdinHandle = GetStdHandle(STD_INPUT_HANDLE);
    const auto stdoutHandle = GetStdHandle(STD_OUTPUT_HANDLE);
    const auto stderrHandle = GetStdHandle(STD_ERROR_HANDLE);
    if (!AttachConsole(pid)) return false;

    BOOL targetInJob = FALSE;
    bool isolated = IsProcessInJob(process, job, &targetInJob) && targetInJob;
    const DWORD count = isolated
        ? GetConsoleProcessList(clients.data(), static_cast<DWORD>(clients.size()))
        : 0;
    bool containsTarget = false;
    if (count && count < clients.size()) {
        for (DWORD i = 0; isolated && i < count; ++i) {
            const DWORD clientPid = clients[i];
            if (clientPid == GetCurrentProcessId()) continue;
            if (clientPid == pid) {
                containsTarget = true;
                continue;
            }
            Handle client(OpenProcess(PROCESS_QUERY_INFORMATION, FALSE, clientPid));
            BOOL inJob = FALSE;
            isolated = client.get() &&
                       IsProcessInJob(client.get(), job, &inJob) && inJob;
        }
    } else {
        isolated = false;
    }
    const bool sent = isolated && containsTarget &&
                      WaitForSingleObject(process, 0) == WAIT_TIMEOUT &&
                      GetProcessId(process) == pid &&
                      GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) != FALSE;
    const bool detached = FreeConsole() != FALSE;
    SetStdHandle(STD_INPUT_HANDLE, stdinHandle);
    SetStdHandle(STD_OUTPUT_HANDLE, stdoutHandle);
    SetStdHandle(STD_ERROR_HANDLE, stderrHandle);
    return sent && detached;
}

std::wstring systemCmd() {
    std::vector<wchar_t> path(32768);
    const UINT size = GetSystemDirectoryW(path.data(), static_cast<UINT>(path.size()));
    if (!size || size >= path.size()) throw std::system_error(lastError());
    return (std::filesystem::path(std::wstring(path.data(), size)) / L"cmd.exe").wstring();
}

class WindowsBackend;

struct Run {
    Handle process;
    Handle job;
    Handle stdoutRead;
    Handle stderrRead;
    std::thread stdoutDrain;
    std::thread stderrDrain;
    std::thread completion;
    std::atomic_bool abandonReaders = false;
    std::atomic_bool readersReady = false;
    std::atomic_bool abortCompletion = false;
    std::mutex callbackMutex;
    std::mutex stateMutex;
    std::error_code stdoutError;
    std::error_code stderrError;
    ProcessCallbacks callbacks;
    InstanceId id;
    std::optional<ProcessExit> exit;
    std::error_code finishError;
    bool ended = false;
    std::optional<ULONGLONG> previousCpu;
    std::chrono::steady_clock::time_point previousSample;

    std::error_code finish() {
        std::unique_lock lock(stateMutex);
        if (!ended && process.get()) {
            const bool rootRunning = WaitForSingleObject(process.get(), 0) == WAIT_TIMEOUT;
            const bool signaled = rootRunning && sendCtrlBreak(process.get(), job.get());
            if (signaled) {
                exit = ProcessExit{0, false, ProcessExitCause::RequestedStop};
                const auto deadline = std::chrono::steady_clock::now() +
                                      std::chrono::milliseconds(500);
                lock.unlock();
                while (std::chrono::steady_clock::now() < deadline) {
                    lock.lock();
                    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION info{};
                    const bool queried = job.get() &&
                        QueryInformationJobObject(job.get(), JobObjectBasicAccountingInformation,
                                                  &info, sizeof(info), nullptr);
                    if (!queried) {
                        if (!finishError) finishError = lastError();
                        lock.unlock();
                        break;
                    }
                    const bool empty = info.ActiveProcesses == 0;
                    const bool runEnded = ended;
                    lock.unlock();
                    if (empty || runEnded) break;
                    Sleep(10);
                }
                lock.lock();
            }
            if (!ended && job.get()) {
                JOBOBJECT_BASIC_ACCOUNTING_INFORMATION info{};
                if (!QueryInformationJobObject(job.get(), JobObjectBasicAccountingInformation,
                                               &info, sizeof(info), nullptr)) {
                    if (!finishError) finishError = lastError();
                    abortCompletion = true;
                    abandonReaders = true;
                    job = Handle{};
                } else if (info.ActiveProcesses != 0) {
                    BOOL rootInJob = FALSE;
                    const bool ownedRoot = IsProcessInJob(process.get(), job.get(), &rootInJob) &&
                                           rootInJob;
                    if (ownedRoot && WaitForSingleObject(process.get(), 0) == WAIT_TIMEOUT) {
                        if (TerminateProcess(process.get(), 1)) {
                            if (rootRunning)
                                exit = ProcessExit{0, true, ProcessExitCause::RequestedStop};
                        } else {
                            const auto terminateError = lastError();
                            if (WaitForSingleObject(process.get(), 0) != WAIT_OBJECT_0) {
                                finishError = terminateError;
                                abortCompletion = true;
                                abandonReaders = true;
                                job = Handle{};
                            }
                        }
                    }
                    if (job.get() && !TerminateJobObject(job.get(), 1)) {
                        finishError = lastError();
                        abortCompletion = true;
                        abandonReaders = true;
                        job = Handle{};
                    }
                }
            }
        }
        lock.unlock();
        if (completion.joinable()) completion.join();
        else {
            abandonReaders = true;
            readersReady = true;
            if (process.get()) {
                TerminateProcess(process.get(), 1);
                WaitForSingleObject(process.get(), 5000);
            }
            if (job.get()) job = Handle{};
            if (stdoutDrain.joinable()) stdoutDrain.join();
            if (stderrDrain.joinable()) stderrDrain.join();
        }
        return finishError ? finishError : (stdoutError ? stdoutError : stderrError);
    }
    ~Run() { (void)finish(); }
};

class WinHandle final : public ProcessHandle {
public:
    WinHandle(const WindowsBackend* owner, std::shared_ptr<Run> run)
        : owner(owner), run(std::move(run)) {}
    const WindowsBackend* owner;
    std::shared_ptr<Run> run;
};

std::error_code lastError() { return {static_cast<int>(GetLastError()), std::system_category()}; }

class WindowsBackend final : public ProcessBackend {
public:
    ~WindowsBackend() override { (void)stopAll(); }

    std::expected<std::unique_ptr<ProcessHandle>, std::error_code>
    start(const Instance& instance, ProcessCallbacks callbacks) override {
        try {
            const auto requestedExecutable = instance.command.executable.wstring();
            const auto cwd = instance.workingDir.wstring();
            if (requestedExecutable.empty() || requestedExecutable.find(L'\0') != std::wstring::npos ||
                cwd.find(L'\0') != std::wstring::npos)
                return std::unexpected(std::make_error_code(std::errc::invalid_argument));
            auto env = environmentBlock(instance);
            const auto executable = resolveExecutable(requestedExecutable, cwd, env);
            const auto extension = std::filesystem::path(executable).extension().wstring();
            if (sameName(extension, L".bat"))
                return std::unexpected(std::make_error_code(std::errc::not_supported));
            const bool cmdShim = sameName(extension, L".cmd");
            const auto cmd = cmdShim ? systemCmd() : std::wstring{};
            if (cmdShim && (executable.find_first_of(L"\"%!") != std::wstring::npos ||
                            std::any_of(executable.begin(), executable.end(),
                                        [](wchar_t c) { return c < 32 || c == 127; })))
                return std::unexpected(std::make_error_code(std::errc::invalid_argument));
            std::wstring command;
            if (cmdShim) {
                command = quote(cmd) + L" /d /s /v:off /c \"\"" + executable + L"\"";
            } else {
                command = quote(executable);
            }
            auto appendArg = [&command, cmdShim](const std::string& arg) {
                auto value = widen(arg);
                if (value.find(L'\0') != std::wstring::npos)
                    throw std::system_error(std::make_error_code(std::errc::invalid_argument));
                if (cmdShim && !safeCmdArgument(value))
                    throw std::system_error(std::make_error_code(std::errc::invalid_argument));
                command += L" " + quote(value, cmdShim);
            };
            for (const auto& arg : instance.command.args) appendArg(arg);
            for (const auto& arg : instance.flags) appendArg(arg);
            if (cmdShim) command += L"\"";

            SECURITY_ATTRIBUTES security{sizeof(security), nullptr, TRUE};
            HANDLE outReadRaw = nullptr, outWriteRaw = nullptr;
            HANDLE errReadRaw = nullptr, errWriteRaw = nullptr;
            if (!CreatePipe(&outReadRaw, &outWriteRaw, &security, 0))
                return std::unexpected(lastError());
            Handle outRead(outReadRaw), outWrite(outWriteRaw);
            if (!SetHandleInformation(outRead.get(), HANDLE_FLAG_INHERIT, 0))
                return std::unexpected(lastError());
            if (!CreatePipe(&errReadRaw, &errWriteRaw, &security, 0))
                return std::unexpected(lastError());
            Handle errRead(errReadRaw), errWrite(errWriteRaw);
            if (!SetHandleInformation(errRead.get(), HANDLE_FLAG_INHERIT, 0))
                return std::unexpected(lastError());

            Handle stdinHandle(CreateFileW(L"NUL", GENERIC_READ,
                                           FILE_SHARE_READ | FILE_SHARE_WRITE, &security,
                                           OPEN_EXISTING, 0, nullptr));
            if (!stdinHandle.get() || stdinHandle.get() == INVALID_HANDLE_VALUE)
                return std::unexpected(lastError());

            Handle job(CreateJobObjectW(nullptr, nullptr));
            if (!job.get()) return std::unexpected(lastError());
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if (!SetInformationJobObject(job.get(), JobObjectExtendedLimitInformation,
                                          &limits, sizeof(limits)))
                return std::unexpected(lastError());

            SIZE_T attrSize = 0;
            InitializeProcThreadAttributeList(nullptr, 2, 0, &attrSize);
            std::vector<std::byte> attrStorage(attrSize);
            auto attributes = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(attrStorage.data());
            if (!InitializeProcThreadAttributeList(attributes, 2, 0, &attrSize))
                return std::unexpected(lastError());
            struct AttrCleanup {
                LPPROC_THREAD_ATTRIBUTE_LIST p;
                ~AttrCleanup() { DeleteProcThreadAttributeList(p); }
            } cleanup{attributes};
            HANDLE inherited[] = {stdinHandle.get(), outWrite.get(), errWrite.get()};
            if (!UpdateProcThreadAttribute(attributes, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                                           inherited, sizeof(inherited), nullptr, nullptr))
                return std::unexpected(lastError());
            HANDLE jobs[] = {job.get()};
            if (!UpdateProcThreadAttribute(attributes, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST,
                                           jobs, sizeof(jobs), nullptr, nullptr))
                return std::unexpected(lastError());

            STARTUPINFOEXW startup{};
            startup.StartupInfo.cb = sizeof(startup);
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.StartupInfo.hStdOutput = outWrite.get();
            startup.StartupInfo.hStdError = errWrite.get();
            startup.StartupInfo.hStdInput = stdinHandle.get();
            startup.lpAttributeList = attributes;

            std::vector<wchar_t> mutableCommand(command.begin(), command.end());
            mutableCommand.push_back(L'\0');

            PROCESS_INFORMATION processInfo{};
            if (!CreateProcessW(cmdShim ? cmd.c_str() : executable.c_str(), mutableCommand.data(),
                                nullptr, nullptr, TRUE,
                                CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT |
                                    CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP,
                                env.data(), cwd.empty() ? nullptr : cwd.c_str(),
                                &startup.StartupInfo, &processInfo))
                return std::unexpected(lastError());
            Handle process(processInfo.hProcess), thread(processInfo.hThread);
            outWrite = Handle{};
            errWrite = Handle{};
            auto run = std::make_shared<Run>();
            run->process = std::move(process);
            run->job = std::move(job);
            run->stdoutRead = std::move(outRead);
            run->stderrRead = std::move(errRead);
            run->callbacks = callbacks;
            run->id = instance.id;
            auto out = run->stdoutRead.get(), err = run->stderrRead.get();
            auto abandon = &run->abandonReaders;
            auto ready = &run->readersReady;
            auto callbackMutex = &run->callbackMutex;
            auto stdoutError = &run->stdoutError;
            auto stderrError = &run->stderrError;
            auto stdoutRead = &run->stdoutRead;
            auto stderrRead = &run->stderrRead;
            auto drainPipe = [abandon, ready, callbackMutex, callback = callbacks.onLine,
                              id = instance.id](HANDLE pipe, OutputStream stream,
                                                std::error_code* readError, Handle* readHandle) {
                while (!ready->load() && !abandon->load()) Sleep(1);
                if (abandon->load()) return;
                char buffer[4096];
                std::string pending;
                bool eof = false;
                while (!abandon->load()) {
                    DWORD available = 0;
                    if (!PeekNamedPipe(pipe, nullptr, 0, nullptr, &available, nullptr)) {
                        const auto error = GetLastError();
                        eof = error == ERROR_BROKEN_PIPE;
                        if (!eof) {
                            *readError = {static_cast<int>(error), std::system_category()};
                            CloseHandle(pipe);
                            readHandle->value = nullptr;
                        }
                        break;
                    }
                    if (!available) {
                        Sleep(10);
                        continue;
                    }
                    DWORD bytes = 0;
                    if (!ReadFile(pipe, buffer, (std::min)(available, static_cast<DWORD>(sizeof(buffer))),
                                  &bytes, nullptr)) {
                        const auto error = GetLastError();
                        eof = error == ERROR_BROKEN_PIPE;
                        if (!eof) {
                            *readError = {static_cast<int>(error), std::system_category()};
                            CloseHandle(pipe);
                            readHandle->value = nullptr;
                        }
                        break;
                    }
                    if (!bytes) {
                        eof = true;
                        break;
                    }
                    for (DWORD i = 0; i < bytes; ++i) {
                        if (buffer[i] == '\n') {
                            if (!pending.empty() && pending.back() == '\r') pending.pop_back();
                            if (callback) {
                                std::lock_guard lock(*callbackMutex);
                                callback(id, LogLine{stream, pending});
                            }
                            pending.clear();
                        } else pending += buffer[i];
                    }
                }
                if (eof && !abandon->load() && !pending.empty() && callback) {
                    std::lock_guard lock(*callbackMutex);
                    callback(id, LogLine{stream, pending});
                }
            };
            auto token = std::unique_ptr<ProcessHandle>(new WinHandle(this, run));
            runs.push_back(run);
            try {
                run->stdoutDrain = std::thread(drainPipe, out, OutputStream::Stdout,
                                               stdoutError, stdoutRead);
                run->stderrDrain = std::thread(drainPipe, err, OutputStream::Stderr,
                                               stderrError, stderrRead);
            } catch (...) {
                run->abandonReaders = true;
                run->readersReady = true;
                throw;
            }
            run->completion = std::thread([raw = run.get()] {
                while (!raw->readersReady.load()) Sleep(1);
                bool valid = true;
                DWORD wait = WAIT_TIMEOUT;
                while (wait == WAIT_TIMEOUT && !raw->abortCompletion.load())
                    wait = WaitForSingleObject(raw->process.get(), 50);
                if (wait != WAIT_OBJECT_0) {
                    std::lock_guard lock(raw->stateMutex);
                    if (!raw->finishError) raw->finishError = wait == WAIT_FAILED
                        ? lastError() : std::make_error_code(std::errc::operation_canceled);
                    raw->abandonReaders = true;
                    raw->job = Handle{};
                    valid = false;
                }
                DWORD code = 0;
                if (valid && !GetExitCodeProcess(raw->process.get(), &code)) {
                    std::lock_guard lock(raw->stateMutex);
                    raw->finishError = lastError();
                    raw->abandonReaders = true;
                    raw->job = Handle{};
                    valid = false;
                }
                while (valid && !raw->abortCompletion.load()) {
                    std::unique_lock lock(raw->stateMutex);
                    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION info{};
                    if (!QueryInformationJobObject(raw->job.get(), JobObjectBasicAccountingInformation,
                                                   &info, sizeof(info), nullptr)) {
                        raw->finishError = lastError();
                        raw->abandonReaders = true;
                        raw->job = Handle{};
                        valid = false;
                        break;
                    }
                    if (info.ActiveProcesses == 0) break;
                    lock.unlock();
                    Sleep(10);
                }
                if (raw->stdoutDrain.joinable()) raw->stdoutDrain.join();
                if (raw->stderrDrain.joinable()) raw->stderrDrain.join();
                std::lock_guard stateLock(raw->stateMutex);
                ProcessExit result{code, false, ProcessExitCause::Unrequested};
                if (raw->exit) {
                    result.forced = raw->exit->forced;
                    result.cause = raw->exit->cause;
                }
                raw->ended = true;
                if (valid) {
                    raw->exit = result;
                    if (raw->callbacks.onExit) {
                        std::lock_guard callbackLock(raw->callbackMutex);
                        raw->callbacks.onExit(raw->id, result);
                    }
                }
            });
            run->readersReady = true;
            return token;
        } catch (const std::system_error& e) {
            return std::unexpected(e.code());
        } catch (...) {
            return std::unexpected(std::make_error_code(std::errc::not_enough_memory));
        }
    }

    std::expected<void, std::error_code> stop(const ProcessHandle& token) override {
        auto handle = dynamic_cast<const WinHandle*>(&token);
        if (!handle || handle->owner != this)
            return std::unexpected(std::make_error_code(std::errc::invalid_argument));
        if (auto error = handle->run->finish()) return std::unexpected(error);
        return {};
    }
    std::expected<void, std::error_code> stopAll() override {
        std::error_code error;
        for (auto it = runs.begin(); it != runs.end();) {
            if (auto run = it->lock()) {
                if (auto current = run->finish(); current && !error) error = current;
                ++it;
            }
            else it = runs.erase(it);
        }
        if (error) return std::unexpected(error);
        return {};
    }
    std::expected<ProcessMetrics, std::error_code>
    sampleMetrics(const ProcessHandle& token) override {
        auto handle = dynamic_cast<const WinHandle*>(&token);
        if (!handle || handle->owner != this)
            return std::unexpected(std::make_error_code(std::errc::invalid_argument));
        auto& run = *handle->run;
        std::lock_guard lock(run.stateMutex);
        if (run.ended || !run.job.get())
            return std::unexpected(std::make_error_code(std::errc::no_such_process));

        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION accounting{};
        if (!QueryInformationJobObject(run.job.get(), JobObjectBasicAccountingInformation,
                                       &accounting, sizeof(accounting), nullptr))
            return std::unexpected(lastError());
        const ULONGLONG cpu = accounting.TotalUserTime.QuadPart + accounting.TotalKernelTime.QuadPart;
        const auto sampledAt = std::chrono::steady_clock::now();

        std::vector<std::byte> buffer(sizeof(JOBOBJECT_BASIC_PROCESS_ID_LIST) +
                                      sizeof(ULONG_PTR) * 32);
        JOBOBJECT_BASIC_PROCESS_ID_LIST* processIds = nullptr;
        for (;;) {
            processIds = reinterpret_cast<JOBOBJECT_BASIC_PROCESS_ID_LIST*>(buffer.data());
            const auto capacity = static_cast<DWORD>((buffer.size() -
                offsetof(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList)) / sizeof(ULONG_PTR));
            processIds->NumberOfAssignedProcesses = capacity;
            if (QueryInformationJobObject(run.job.get(), JobObjectBasicProcessIdList,
                                          processIds, static_cast<DWORD>(buffer.size()), nullptr))
                break;
            const auto error = GetLastError();
            if (error != ERROR_MORE_DATA)
                return std::unexpected(std::error_code(static_cast<int>(error), std::system_category()));
            buffer.resize(buffer.size() * 2);
        }
        std::uint64_t workingSet = 0;
        for (DWORD i = 0; i < processIds->NumberOfProcessIdsInList; ++i) {
            const auto pid = static_cast<DWORD>(processIds->ProcessIdList[i]);
            Handle process(OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ,
                                       FALSE, pid));
            if (!process.get()) {
                const auto error = GetLastError();
                if (error == ERROR_INVALID_PARAMETER || error == ERROR_NOT_FOUND) continue;
                return std::unexpected(std::error_code(static_cast<int>(error), std::system_category()));
            }
            BOOL inJob = FALSE;
            if (!IsProcessInJob(process.get(), run.job.get(), &inJob)) {
                const auto error = GetLastError();
                return std::unexpected(std::error_code(static_cast<int>(error), std::system_category()));
            }
            if (!inJob || GetProcessId(process.get()) != pid) continue;
            PROCESS_MEMORY_COUNTERS_EX memory{};
            memory.cb = sizeof(memory);
            if (!GetProcessMemoryInfo(process.get(),
                    reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&memory), sizeof(memory))) {
                const auto error = GetLastError();
                if (error == ERROR_INVALID_PARAMETER || error == ERROR_NOT_FOUND) continue;
                return std::unexpected(std::error_code(static_cast<int>(error), std::system_category()));
            }
            workingSet += memory.WorkingSetSize;
        }
        std::optional<double> cpuPercent;
        if (run.previousCpu && cpu >= *run.previousCpu) {
            const auto elapsed = std::chrono::duration<double>(sampledAt - run.previousSample).count();
            if (elapsed > 0) {
                const auto delta = cpu - *run.previousCpu;
                const DWORD processors = std::max<DWORD>(1, GetActiveProcessorCount(ALL_PROCESSOR_GROUPS));
                cpuPercent = std::clamp((static_cast<double>(delta) / 10'000'000.0) /
                                        elapsed / processors * 100.0, 0.0, 100.0);
            }
        }
        run.previousCpu = cpu;
        run.previousSample = sampledAt;
        return ProcessMetrics{cpuPercent, workingSet};
    }
private:
    std::vector<std::weak_ptr<Run>> runs;
};
} // namespace

std::unique_ptr<ProcessBackend> makeProcessBackend() {
    return std::make_unique<WindowsBackend>();
}
} // namespace stackpad

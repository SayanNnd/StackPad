#include "stackpad/detect.hpp"
#include "stackpad/logstore.hpp"
#include "stackpad/process.hpp"
#include "stackpad/session.hpp"
#include "stackpad/store.hpp"

#include <atomic>
#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <cstdlib>
#include <filesystem>
#include <iostream>
#include <mutex>
#include <random>
#include <string>
#include <string_view>
#include <system_error>
#include <unordered_map>
#include <vector>
#ifdef _WIN32
#include <windows.h>
#endif

namespace {

std::string pathText(const std::filesystem::path& path) {
    const auto value = path.generic_u8string();
    return {reinterpret_cast<const char*>(value.data()), value.size()};
}

std::string stackName(stackpad::DetectedStack stack) {
    switch (stack) {
    case stackpad::DetectedStack::Node: return "Node";
    case stackpad::DetectedStack::Vite: return "Vite";
    case stackpad::DetectedStack::Expo: return "Expo";
    default: return "Unknown";
    }
}

int run(bool validCommand, const std::filesystem::path& path) {
    if (!validCommand) {
        std::cerr << "Usage: stackpad-cli detect <directory>\n";
        return 2;
    }
    std::error_code error;
    if (!std::filesystem::is_directory(path, error) || error) {
        std::cerr << "Invalid or missing directory: " << pathText(path) << '\n';
        return 2;
    }

    stackpad::Detector detector;
    const auto detection = detector.detect(path);
    std::cout << "Root stack: " << stackName(detection.stack) << '\n';
    for (const auto& draft : detector.suggestInstances(path)) {
        std::cout << "Draft: " << draft.name << '\n'
                  << "  Stack: " << stackName(draft.stack) << '\n'
                  << "  Path: " << pathText(draft.workingDir) << '\n'
                  << "  Command: " << pathText(draft.command.executable);
        for (const auto& arg : draft.command.args) std::cout << ' ' << arg;
        std::cout << '\n';
    }
    return 0;
}

#ifdef _WIN32
std::atomic_bool interrupted = false;
BOOL WINAPI handleConsoleSignal(DWORD signal) {
    if (signal != CTRL_C_EVENT && signal != CTRL_BREAK_EVENT) return FALSE;
    interrupted.store(true, std::memory_order_relaxed);
    return TRUE;
}

std::string shortId() {
    static std::mt19937_64 random(std::random_device{}());
    static constexpr char digits[] = "0123456789abcdef";
    std::string id(12, '0');
    for (auto& digit : id) digit = digits[random() & 15];
    return id;
}

int runProject(int argc, wchar_t* argv[]) {
    if (argc != 3) {
        std::cerr << "Usage: stackpad-cli run-project <directory>\n";
        return 2;
    }
    std::filesystem::path root(argv[2]);
    std::error_code error;
    if (!std::filesystem::is_directory(root, error) || error) {
        std::cerr << "Invalid or missing directory: " << pathText(root) << '\n';
        return 2;
    }
    root = std::filesystem::weakly_canonical(root, error);
    if (error) {
        std::cerr << "Invalid or missing directory\n";
        return 2;
    }

    stackpad::ProjectStore store;
    auto listed = store.list();
    if (!listed) {
        std::cerr << "Could not read saved projects\n";
        return 1;
    }
    stackpad::Project project;
    for (const auto& saved : *listed) {
        std::error_code pathError;
        auto savedRoot = std::filesystem::weakly_canonical(saved.project.root, pathError);
        if (!pathError && savedRoot == root) {
            project = saved.project;
            break;
        }
    }
    const bool freshProject = project.id.empty();
    if (freshProject) {
        stackpad::Detector detector;
        project.root = root;
        project.name = pathText(root.filename());
        if (project.name.empty()) project.name = pathText(root);
        do { project.id = "cli-" + shortId(); }
        while (std::any_of(listed->begin(), listed->end(), [&](const auto& saved) {
            return saved.project.id == project.id;
        }));
        project.instances = detector.suggestInstances(root);
        if (project.instances.empty()) {
            std::cerr << "No runnable project drafts found\n";
            return 1;
        }
        for (std::size_t i = 0; i < project.instances.size(); ++i) {
            auto& instance = project.instances[i];
            instance.id = "cli-" + shortId();
        }
        if (!store.addMetadata(stackpad::Project{project.id, project.name, project.root, {}, project.lastRun})) {
            std::cerr << "Could not save project metadata\n";
            return 1;
        }
        for (const auto& instance : project.instances) {
            if (!store.addInstanceMetadata(project.id, instance)) {
                (void)store.remove(project.id);
                std::cerr << "Could not save instance metadata\n";
                return 1;
            }
        }
    }
    if (project.instances.empty()) {
        std::cerr << "No runnable project drafts found\n";
        return 1;
    }

    std::unordered_map<std::string, std::size_t> names;
    for (const auto& instance : project.instances) ++names[instance.name];
    auto backend = stackpad::makeProcessBackend();
    std::mutex outputMutex;
    std::mutex waitMutex;
    std::condition_variable changed;
    std::atomic_bool failed = false;
    std::vector<std::string> labels;
    for (const auto& instance : project.instances)
        labels.push_back(names[instance.name] == 1 ? instance.name :
            instance.name + " (" + pathText(instance.workingDir.lexically_relative(root)) + ")");
    wchar_t* appdata = nullptr;
    std::size_t appdataSize = 0;
    if (_wdupenv_s(&appdata, &appdataSize, L"APPDATA") != 0 || !appdata || !*appdata) {
        std::free(appdata);
        std::cerr << "APPDATA is required\n";
        return 1;
    }
    stackpad::LogStore logs(std::filesystem::path(appdata) / L"stackpad" / L"logs");
    std::free(appdata);
    auto session = std::make_unique<stackpad::Session>(project, *backend, logs, store,
        [&](const stackpad::SessionEvent& event) {
            const auto found = std::find_if(project.instances.begin(), project.instances.end(),
                [&](const auto& i) { return i.id == event.instanceId; });
            if (found == project.instances.end()) return;
            const auto index = static_cast<std::size_t>(found - project.instances.begin());
            std::lock_guard lock(outputMutex);
            if (const auto* line = std::get_if<stackpad::SessionLogLine>(&event.data)) {
                auto& stream = line->line.stream == stackpad::OutputStream::Stdout ? std::cout : std::cerr;
                stream << '[' << labels[index] << "] " << line->line.text << '\n' << std::flush;
                if (line->saveError) std::cerr << '[' << labels[index] << "] Warning: could not save log\n";
            } else if (std::holds_alternative<stackpad::LogOpenWarning>(event.data)) {
                std::cerr << '[' << labels[index] << "] Warning: could not open log\n";
            } else if (const auto* instanceStatus = std::get_if<stackpad::InstanceStatus>(&event.data);
                       instanceStatus && instanceStatus->state() == stackpad::InstanceState::Failed) {
                failed = true;
                if (!instanceStatus->exit())
                    std::cerr << '[' << labels[index] << "] Could not start command: launch failed\n";
            } else if (const auto* finalStatus = std::get_if<stackpad::InstanceStatus>(&event.data);
                       finalStatus && finalStatus->state() == stackpad::InstanceState::Exited) {
                if (auto exit = finalStatus->exit(); exit && exit->code != 0) failed = true;
            }
            changed.notify_all();
        });
    interrupted.store(false, std::memory_order_relaxed);
    SetConsoleCtrlHandler(handleConsoleSignal, TRUE);
    const auto started = session->runAll();
    if (!started) failed = true;
    {
        std::unique_lock lock(waitMutex);
        changed.wait_for(lock, std::chrono::milliseconds(100), [&] { return interrupted.load(); });
    }
    bool wasInterrupted = interrupted.load();
    while (!wasInterrupted) {
        bool allDone = true;
        for (const auto& instance : project.instances) {
            auto status = session->status(instance.id);
            if (status && (status->state() == stackpad::InstanceState::Running ||
                           status->state() == stackpad::InstanceState::Starting)) {
                allDone = false;
                break;
            }
        }
        if (allDone) break;
        std::unique_lock lock(waitMutex);
        changed.wait_for(lock, std::chrono::milliseconds(100), [&] { return interrupted.load(); });
        wasInterrupted = interrupted.load();
    }
    bool stopFailed = false;
    if (wasInterrupted && !session->stopAll()) stopFailed = true;
    session.reset();
    SetConsoleCtrlHandler(handleConsoleSignal, FALSE);
    return stopFailed ? 1 : (wasInterrupted ? 130 : (failed ? 1 : 0));
}

std::string utf8(const wchar_t* value) {
    const int size = WideCharToMultiByte(CP_UTF8, 0, value, -1, nullptr, 0, nullptr, nullptr);
    if (size <= 1) return {};
    std::string result(static_cast<std::size_t>(size), '\0');
    WideCharToMultiByte(CP_UTF8, 0, value, -1, result.data(), size, nullptr, nullptr);
    result.pop_back();
    return result;
}

int runCommand(int argc, wchar_t* argv[]) {
    if (argc < 3) {
        std::cerr << "Usage: stackpad-cli run <command> [args...]\n";
        return 2;
    }
    stackpad::Instance instance;
    instance.id = "cli-run";
    instance.name = utf8(std::filesystem::path(argv[2]).stem().c_str());
    instance.workingDir = std::filesystem::current_path();
    instance.command.executable = argv[2];
    for (int i = 3; i < argc; ++i) instance.command.args.push_back(utf8(argv[i]));

    auto backend = stackpad::makeProcessBackend();
    std::mutex mutex;
    std::condition_variable changed;
    bool exited = false;
    std::uint32_t exitCode = 1;
    auto started = backend->start(instance, {
        [&instance](const stackpad::InstanceId&, const stackpad::LogLine& line) {
            auto& stream = line.stream == stackpad::OutputStream::Stdout ? std::cout : std::cerr;
            stream << '[' << instance.name << "] " << line.text << '\n' << std::flush;
        },
        [&](const stackpad::InstanceId&, stackpad::ProcessExit result) {
            {
                std::lock_guard lock(mutex);
                exitCode = result.code;
                exited = true;
            }
            changed.notify_one();
        }});
    if (!started) {
        std::cerr << "Could not start command: " << started.error().message() << '\n';
        return 1;
    }
    auto token = std::move(*started);
    {
        std::unique_lock lock(mutex);
        changed.wait(lock, [&] { return exited; });
    }
    token.reset();
    return static_cast<int>(exitCode);
}
#endif
}

#ifdef _MSC_VER
int wmain(int argc, wchar_t* argv[]) {
    if (argc > 1 && std::wstring_view(argv[1]) == L"run") return runCommand(argc, argv);
    if (argc > 1 && std::wstring_view(argv[1]) == L"run-project") return runProject(argc, argv);
    return run(argc == 3 && argv[1] == std::wstring_view(L"detect"),
               argc > 2 ? std::filesystem::path(argv[2]) : std::filesystem::path{});
}
#else
int main(int argc, char* argv[]) {
    if (argc > 1 && std::string_view(argv[1]) == "run") {
        std::cerr << "stackpad-cli run is supported on Windows only\n";
        return 2;
    }
    if (argc > 1 && std::string_view(argv[1]) == "run-project") {
        std::cerr << "stackpad-cli run-project is supported on Windows only\n";
        return 2;
    }
    return run(argc == 3 && std::string_view(argv[1]) == "detect",
               argc > 2 ? std::filesystem::path(argv[2]) : std::filesystem::path{});
}
#endif

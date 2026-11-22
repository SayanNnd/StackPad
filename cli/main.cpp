#include "stackpad/detect.hpp"
#include "stackpad/process.hpp"

#include <condition_variable>
#include <filesystem>
#include <iostream>
#include <mutex>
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
struct RunningCommand {
    std::mutex mutex;
    std::condition_variable changed;
    bool exited = false;
    std::uint32_t exitCode = 1;
    std::unique_ptr<stackpad::ProcessHandle> token;
};

int runProject(int argc, wchar_t* argv[]) {
    if (argc != 3) {
        std::cerr << "Usage: stackpad-cli run-project <directory>\n";
        return 2;
    }
    const std::filesystem::path root(argv[2]);
    std::error_code error;
    if (!std::filesystem::is_directory(root, error) || error) {
        std::cerr << "Invalid or missing directory: " << pathText(root) << '\n';
        return 2;
    }

    stackpad::Detector detector;
    auto drafts = detector.suggestInstances(root);
    if (drafts.empty()) {
        std::cerr << "No runnable project drafts found in: " << pathText(root) << '\n';
        return 1;
    }

    std::unordered_map<std::string, std::size_t> names;
    for (const auto& draft : drafts) ++names[draft.name];
    auto backend = stackpad::makeProcessBackend();
    std::mutex outputMutex;
    std::vector<RunningCommand> runs(drafts.size());
    bool failed = false;
    for (std::size_t i = 0; i < drafts.size(); ++i) {
        auto& instance = drafts[i];
        instance.id = "cli-project-" + std::to_string(i);
        const auto label = names[instance.name] == 1
            ? instance.name
            : instance.name + " (" + pathText(instance.workingDir.lexically_relative(root)) + ")";
        auto& run = runs[i];
        auto started = backend->start(instance, {
            [label, &outputMutex](const stackpad::InstanceId&, const stackpad::LogLine& line) {
                std::lock_guard lock(outputMutex);
                auto& stream = line.stream == stackpad::OutputStream::Stdout ? std::cout : std::cerr;
                stream << '[' << label << "] " << line.text << '\n' << std::flush;
            },
            [&run](const stackpad::InstanceId&, stackpad::ProcessExit result) {
                {
                    std::lock_guard lock(run.mutex);
                    run.exitCode = result.code;
                    run.exited = true;
                }
                run.changed.notify_one();
            }});
        if (!started) {
            std::lock_guard lock(outputMutex);
            std::cerr << '[' << label << "] Could not start command: " << started.error().message() << '\n';
            failed = true;
            continue;
        }
        run.token = std::move(*started);
    }

    for (auto& run : runs) {
        if (!run.token) continue;
        {
            std::unique_lock lock(run.mutex);
            run.changed.wait(lock, [&] { return run.exited; });
        }
        if (run.exitCode != 0) failed = true;
        run.token.reset();
    }
    return failed ? 1 : 0;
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

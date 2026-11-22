#include "stackpad/detect.hpp"

#include <filesystem>
#include <iostream>
#include <string>
#include <string_view>
#include <system_error>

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
}

#ifdef _MSC_VER
int wmain(int argc, wchar_t* argv[]) {
    return run(argc == 3 && argv[1] == std::wstring_view(L"detect"),
               argc > 2 ? std::filesystem::path(argv[2]) : std::filesystem::path{});
}
#else
int main(int argc, char* argv[]) {
    return run(argc == 3 && std::string_view(argv[1]) == "detect",
               argc > 2 ? std::filesystem::path(argv[2]) : std::filesystem::path{});
}
#endif

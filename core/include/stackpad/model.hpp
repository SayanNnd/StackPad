#pragma once

#include <chrono>
#include <filesystem>
#include <map>
#include <optional>
#include <string>
#include <vector>

namespace stackpad {

using ProjectId = std::string;
using InstanceId = std::string;

enum class DetectedStack { Unknown, Node, Vite, Expo };
enum class InstanceState { Idle, Starting, Running, Exited, Failed, Stopped };

struct Command {
    std::filesystem::path executable;
    std::vector<std::string> args; // Unquoted UTF-8 argument tokens.
};

struct Instance {
    InstanceId id; // Nonempty and unique within its project once configured.
    std::string name;
    std::filesystem::path workingDir;
    DetectedStack stack = DetectedStack::Unknown;
    Command command;
    std::vector<std::string> flags; // Appended to command.args, in order.
    std::map<std::string, std::string> environment; // Overrides inherited values.
    std::optional<std::string> manualUrl;
};

struct Project {
    ProjectId id; // Nonempty and unique in the project store.
    std::string name;
    std::filesystem::path root;
    std::vector<Instance> instances;
    std::optional<std::chrono::sys_seconds> lastRun = std::nullopt; // Persisted by ProjectStore.
};

} // namespace stackpad

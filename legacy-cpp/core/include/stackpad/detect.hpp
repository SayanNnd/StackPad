#pragma once

#include "stackpad/model.hpp"

#include <filesystem>
#include <optional>
#include <vector>

namespace stackpad {

enum class PackageManager { Npm, Pnpm, Yarn, Bun };

struct Detection {
    DetectedStack stack = DetectedStack::Unknown;
    std::optional<Command> command;
};

class Detector {
public:
    // A recognized stack need not have a runnable command. Bad or unreadable
    // input can return Unknown with no command.
    [[nodiscard]] Detection detect(const std::filesystem::path& folder) const;
    // Probe lockfiles; default to npm when none is found.
    [[nodiscard]] PackageManager packageManager(const std::filesystem::path& folder) const;

    // Root is depth 0; scan through depth 2, skipping dependency, VCS and build
    // directories. Return runnable drafts only; caller assigns IDs before use.
    [[nodiscard]] std::vector<Instance> suggestInstances(
        const std::filesystem::path& root) const;
};

} // namespace stackpad

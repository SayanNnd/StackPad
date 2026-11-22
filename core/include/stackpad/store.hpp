#pragma once

#include "stackpad/model.hpp"

#include <expected>
#include <filesystem>
#include <optional>
#include <system_error>
#include <vector>

namespace stackpad {

enum class StoreErrorKind { Io, CorruptFile, UnsupportedVersion, InvalidProject, AlreadyExists, NotFound };

struct StoreError {
    StoreErrorKind kind;
    std::error_code cause;
    std::optional<std::filesystem::path> backup;
};

class ProjectStore {
public:
    ProjectStore(); // Uses the per-user StackPad config file.
    explicit ProjectStore(std::filesystem::path file);

    // Missing store starts empty. A corrupt or unsupported store is backed up
    // and reported, not replaced. Mutations write atomically.
    [[nodiscard]] std::expected<std::vector<Project>, StoreError> list() const;
    [[nodiscard]] std::expected<void, StoreError> add(const Project& project);
    [[nodiscard]] std::expected<void, StoreError> update(const Project& project);
    [[nodiscard]] std::expected<void, StoreError> remove(const ProjectId& project);

private:
    std::filesystem::path file_;
};

} // namespace stackpad

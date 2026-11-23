#pragma once

#include "stackpad/model.hpp"

#include <array>
#include <cstdint>
#include <expected>
#include <filesystem>
#include <map>
#include <optional>
#include <string_view>
#include <system_error>
#include <vector>

namespace stackpad {

struct ProjectSummary {
    Project project; // Environment maps are empty.
    std::map<InstanceId, bool> hasSavedOverrides; // One entry per instance ID.
};

enum class StoreErrorKind {
    Io, CorruptFile, UnsupportedVersion, InvalidProject, AlreadyExists,
    NotFound, VaultLocked, VaultAuthenticationFailed, CryptoFailure
};

struct StoreError {
    StoreErrorKind kind;
    std::error_code cause;
    std::optional<std::filesystem::path> backup;
};

class ProjectStore {
public:
    ProjectStore(); // Uses the per-user StackPad config file.
    explicit ProjectStore(std::filesystem::path file);
    ~ProjectStore();

    ProjectStore(const ProjectStore&) = delete;
    ProjectStore& operator=(const ProjectStore&) = delete;
    ProjectStore(ProjectStore&&) = delete;
    ProjectStore& operator=(ProjectStore&&) = delete;

    // Unlocking a missing store prepares a new vault in memory; first write
    // initializes its file. Existing files are never changed by unlock.
    [[nodiscard]] bool isUnlocked() const noexcept;
    [[nodiscard]] std::expected<void, StoreError> unlock(std::string_view passphrase);
    void lock() noexcept;

    // Metadata remains readable while locked. Launch only from listUnlocked(),
    // or block when this summary says the selected instance has saved overrides.
    [[nodiscard]] std::expected<std::vector<ProjectSummary>, StoreError> list() const;
    [[nodiscard]] std::expected<std::vector<Project>, StoreError> listUnlocked() const;

    // Full project writes require unlock. Metadata writes preserve ciphertext
    // and vault state. addMetadata atomically adds a project and its instances
    // without overrides; addInstanceMetadata adds one instance without
    // overrides; updateMetadata cannot add/remove IDs.
    [[nodiscard]] std::expected<void, StoreError> add(const Project& project);
    [[nodiscard]] std::expected<void, StoreError> addMetadata(const Project& project);
    [[nodiscard]] std::expected<void, StoreError>
        addInstanceMetadata(const ProjectId& project, const Instance& instance);
    [[nodiscard]] std::expected<void, StoreError> update(const Project& project);
    [[nodiscard]] std::expected<void, StoreError> updateMetadata(const Project& project);
    // Explicit project deletion is allowed while locked.
    [[nodiscard]] std::expected<void, StoreError> remove(const ProjectId& project);

private:
    std::filesystem::path file_;
    std::array<std::uint8_t, 32> key_{};
    std::array<std::uint8_t, 16> pendingSalt_{};
    bool unlocked_ = false;
    bool vaultInitialized_ = false;
};

} // namespace stackpad

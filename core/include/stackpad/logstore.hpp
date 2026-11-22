#pragma once

#include "stackpad/model.hpp"
#include "stackpad/process.hpp"

#include <expected>
#include <filesystem>
#include <memory>
#include <system_error>

namespace stackpad {

class LogStore {
public:
    class File {
    public:
        File(File&&) noexcept;
        ~File();
        [[nodiscard]] const std::filesystem::path& path() const;

        // Adds a timestamp and stream tag. After the cap and truncation marker,
        // further appends are successful no-ops. Accepts only loggable output.
        [[nodiscard]] std::expected<void, std::error_code> append(const LogLine& line);

    private:
        friend class LogStore;
        class Impl;
        explicit File(std::unique_ptr<Impl> impl);
        std::unique_ptr<Impl> impl_;
    };

    explicit LogStore(std::filesystem::path logsDirectory);
    // Opens a new file named by project, instance and start time. IDs are
    // encoded as filename components, not paths. Never replaces existing logs.
    [[nodiscard]] std::expected<File, std::error_code> open(
        const ProjectId& project, const InstanceId& instance) const;

private:
    std::filesystem::path directory_;
};

} // namespace stackpad

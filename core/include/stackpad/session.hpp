#pragma once

#include "stackpad/model.hpp"
#include "stackpad/process.hpp"
#include "stackpad/store.hpp"
#include "stackpad/urlscan.hpp"

#include <expected>
#include <filesystem>
#include <functional>
#include <memory>
#include <optional>
#include <system_error>
#include <variant>

namespace stackpad {

class LogStore;

struct SessionLogLine {
    LogLine line;
    bool errorLooking;
    std::error_code saveError; // Does not change status or suppress live output.
};

struct LogOpenWarning {
    std::error_code code; // No path or launch settings.
};

struct SessionEvent {
    InstanceId instanceId;
    std::variant<InstanceStatus, SessionLogLine, InstanceUrls, LogOpenWarning> data;
};

class Session {
public:
    using EventCallback = std::function<void(const SessionEvent&)>;

    // One saved project; services must outlive the session. Call public methods
    // from one owner thread. Events are serialized per session and may arrive
    // on the owner or worker threads. Running precedes run output; the
    // terminal status follows it. Copy anything retained after the call.
    // The callback must not throw, reenter, destroy the session, or wait for
    // the owner thread. Captured state must remain valid through teardown.
    Session(Project project, ProcessBackend& backend, const LogStore& logs,
            ProjectStore& store, EventCallback onEvent);
    ~Session(); // Stops only this session's runs and waits for callbacks.

    // Batch actions attempt every applicable instance; return the first error.
    [[nodiscard]] std::expected<void, std::error_code> runAll();
    [[nodiscard]] std::expected<void, std::error_code> stopAll();
    // If the run log cannot be opened, emit LogOpenWarning and still launch
    // with live output. Log-open failure alone is not a start error.
    [[nodiscard]] std::expected<void, std::error_code> start(const InstanceId& instance);
    [[nodiscard]] std::expected<void, std::error_code> stop(const InstanceId& instance);
    [[nodiscard]] std::expected<void, std::error_code> restart(const InstanceId& instance);

    // Persist before adding an idle instance with a new ID. The folder may
    // match another instance's. Failure leaves the session unchanged.
    [[nodiscard]] std::expected<void, StoreError> addInstance(Instance instance);
    // Replace an existing instance by ID. Persist before accepting the edit;
    // running instances keep their current settings until next start.
    [[nodiscard]] std::expected<void, StoreError> updateInstance(Instance instance);
    [[nodiscard]] std::optional<InstanceStatus> status(const InstanceId& instance) const;
    // Log for this instance's latest launch attempt in this session, even
    // after exit. Absent if unknown or no log was opened for that attempt;
    // never falls back to an older run's log.
    [[nodiscard]] std::optional<std::filesystem::path> logPath(const InstanceId& instance) const;
    // Latest periodic sample; absent if unavailable or not running.
    [[nodiscard]] std::optional<ProcessMetrics> metrics(const InstanceId& instance) const;

private:
    class Impl;
    std::unique_ptr<Impl> impl_;
};

} // namespace stackpad

#pragma once

#include "stackpad/model.hpp"

#include <cstdint>
#include <expected>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <system_error>

namespace stackpad {

enum class OutputStream { Stdout, Stderr };

struct LogLine {
    OutputStream stream;
    std::string text;
};

enum class ProcessExitCause { Unrequested, RequestedStop };

struct ProcessExit {
    std::uint32_t code;
    bool forced;
    ProcessExitCause cause = ProcessExitCause::Unrequested;
};

class InstanceStatus {
public:
    [[nodiscard]] InstanceState state() const;
    [[nodiscard]] std::optional<ProcessExit> exit() const;

    // Idle/Exited/Failed/Stopped -> Starting -> Running or Failed (no exit).
    // Running with exit details -> Stopped for RequestedStop; otherwise
    // Exited for code 0 or Failed for nonzero.
    // Reject invalid transitions without changing status.
    bool transitionTo(InstanceState next, std::optional<ProcessExit> exit = std::nullopt);

private:
    InstanceState state_ = InstanceState::Idle;
    std::optional<ProcessExit> exit_;
};

// Sample the owned tree, not just its launcher.
struct ProcessMetrics {
    std::optional<double> cpuPercent; // 0–100 across the machine; absent before baseline.
    std::uint64_t workingSetBytes;
};

struct ProcessCallbacks {
    std::function<void(const InstanceId&, const LogLine&)> onLine;
    std::function<void(const InstanceId&, ProcessExit)> onExit;
};

// Backend-issued run token, not a PID or detachable OS handle.
class ProcessHandle {
public:
    // If still active, releasing the token stops its tree and drains callbacks.
    virtual ~ProcessHandle() = default;
    ProcessHandle(const ProcessHandle&) = delete;
    ProcessHandle& operator=(const ProcessHandle&) = delete;

protected:
    ProcessHandle() = default;
};

class ProcessBackend {
public:
    // Concrete destructors stop all owned trees and join callback delivery.
    // Except for sampleMetrics, call methods and release tokens on the owner
    // thread. The backend must outlive its tokens.
    virtual ~ProcessBackend() = default;

    // Copies launch inputs needed after return. No callbacks on failed start.
    // On success, callbacks can start before return on a worker thread. Calls
    // are serialized per run. Lines exclude LF or CRLF; flush a final partial
    // line. Exit is last, after the owned tree ends. Callback references are
    // valid only during the call.
    // Callbacks must not throw, reenter the backend, or wait for the owner
    // thread. Captured state must remain valid until delivery is drained.
    [[nodiscard]] virtual std::expected<std::unique_ptr<ProcessHandle>, std::error_code>
    start(const Instance& instance, ProcessCallbacks callbacks) = 0;

    // Acts only on a run issued by this backend. Graceful attempt, then force
    // after a grace period. Success means the whole tree and its callbacks are
    // finished. Report RequestedStop only when the stop successfully acts on
    // the still-running launched process; keep its actual code and forced flag.
    // Cleaning up descendants after the launched process has already exited
    // does not change its exit cause. A finished run is a successful no-op.
    // Foreign tokens fail without action.
    [[nodiscard]] virtual std::expected<void, std::error_code> stop(
        const ProcessHandle& run) = 0;
    // Apply the same stop semantics to every owned run, even after an error.
    [[nodiscard]] virtual std::expected<void, std::error_code> stopAll() = 0;
    // May be called on a sampling thread during stop, but not during token
    // release. Returns an error for an ended run or an unavailable sample.
    [[nodiscard]] virtual std::expected<ProcessMetrics, std::error_code> sampleMetrics(
        const ProcessHandle& run) = 0;
};

#ifdef _WIN32
[[nodiscard]] std::unique_ptr<ProcessBackend> makeProcessBackend();
#endif

} // namespace stackpad

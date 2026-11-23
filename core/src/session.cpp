#include "stackpad/session.hpp"

#include "stackpad/classify.hpp"
#include "stackpad/logstore.hpp"

#include <map>
#include <mutex>
#include <algorithm>
#include <condition_variable>
#include <thread>
#include <utility>
#include <vector>

namespace stackpad {

namespace {
using EventData = std::variant<InstanceStatus, SessionLogLine, InstanceUrls, LogOpenWarning>;
using PendingEvent = std::variant<LogLine, ProcessExit>;

std::error_code notSupported() {
    return std::make_error_code(std::errc::operation_not_supported);
}

bool containsSecret(std::string_view text, const std::vector<std::string>& secrets) {
    return std::any_of(secrets.begin(), secrets.end(), [&](const auto& secret) {
        return !secret.empty() && text.find(secret) != std::string_view::npos;
    });
}

std::string redact(std::string_view text, const std::vector<std::string>& secrets) {
    if (containsSecret("[REDACTED]", secrets)) {
        auto safe = std::string(text);
        for (const auto& secret : secrets) {
            if (secret.empty()) continue;
            for (auto pos = safe.find(secret); pos != std::string::npos;
                 pos = safe.find(secret, pos + 1))
                safe.replace(pos, secret.size(), "*");
        }
        return safe;
    }
    std::vector<std::pair<std::size_t, std::size_t>> ranges;
    for (const auto& secret : secrets) {
        if (secret.empty()) continue;
        for (auto pos = text.find(secret); pos != std::string_view::npos;
             pos = text.find(secret, pos + 1))
            ranges.emplace_back(pos, pos + secret.size());
    }
    if (ranges.empty()) return std::string(text);
    std::sort(ranges.begin(), ranges.end());
    std::string safe;
    std::size_t cursor = 0;
    for (const auto& [begin, end] : ranges) {
        if (begin > cursor) safe.append(text.substr(cursor, begin - cursor));
        if (end > cursor) {
            safe += "[REDACTED]";
            cursor = end;
        }
    }
    safe.append(text.substr(cursor));
    return containsSecret(safe, secrets) ? std::string{} : safe;
}
}

class Session::Impl {
public:
    struct CallbackContext;

    struct Entry {
        InstanceId id;
        InstanceStatus status;
        std::unique_ptr<ProcessHandle> token;
        std::optional<LogStore::File> log;
        std::optional<std::filesystem::path> latestPath;
        std::shared_ptr<CallbackContext> callback;
        UrlScanner urls{std::nullopt};
        std::vector<PendingEvent> pending;
        std::vector<std::string> redactions;
        std::optional<ProcessMetrics> metrics;
    };

    struct CallbackContext {
        Entry* entry;
    };

    Impl(Project value, ProcessBackend& processBackend, const LogStore& logStore,
         ProjectStore& projectStore, EventCallback callback)
        : projectId(std::move(value.id)), backend(processBackend), logs(logStore),
           store(projectStore), onEvent(std::move(callback)) {
        for (auto& instance : value.instances) {
            entries.try_emplace(instance.id, instance.id);
        }
        sampler = std::jthread([this](std::stop_token stop) {
            std::unique_lock waitLock(samplerWaitMutex);
            while (!stop.stop_requested()) {
                samplerCv.wait_for(waitLock, stop, std::chrono::seconds(1), [] { return false; });
                if (stop.stop_requested()) break;
                waitLock.unlock();
                sampleAll();
                waitLock.lock();
            }
        });
    }

    void sampleAll() {
        std::lock_guard sampleLock(samplingMutex);
        std::vector<std::pair<InstanceId, ProcessHandle*>> active;
        {
            std::lock_guard lock(mutex);
            // samplingMutex remains held through every call; retirement takes
            // it too, so these borrowed tokens stay alive until sampling ends.
            for (auto& [id, entry] : entries)
                if (entry.token && entry.status.state() == InstanceState::Running)
                    active.emplace_back(id, entry.token.get());
        }
        for (const auto& [id, token] : active) {
            auto result = backend.sampleMetrics(*token);
            std::lock_guard lock(mutex);
            auto found = entries.find(id);
            if (found == entries.end() || found->second.token.get() != token ||
                found->second.status.state() != InstanceState::Running) continue;
            found->second.metrics = result ? std::optional<ProcessMetrics>(*result) : std::nullopt;
        }
    }

    void emit(const InstanceId& id, EventData data) {
        if (onEvent) onEvent(SessionEvent{id, std::move(data)});
    }

    void transition(Entry& entry, InstanceState state,
                    std::optional<ProcessExit> exit = std::nullopt) {
        if (entry.status.transitionTo(state, std::move(exit)))
            emit(entry.id, entry.status);
    }

    void lineLocked(Entry& entry, const LogLine& line) {
        auto safe = line;
        std::error_code saveError;
        if (entry.log) {
            auto saved = entry.log->append(safe);
            if (!saved) {
                entry.log.reset();
                saveError = saved.error();
                emit(entry.id, LogOpenWarning{saved.error()});
            }
        }
        const bool errorLooking = classifier.isErrorLooking(safe.text);
        emit(entry.id, SessionLogLine{safe, errorLooking, saveError});
        if (auto urls = entry.urls.scan(safe.text)) {
            if ((urls->browser && containsSecret(*urls->browser, entry.redactions)) ||
                (urls->expo && containsSecret(*urls->expo, entry.redactions))) return;
            emit(entry.id, *urls);
        }
    }

    void exitLocked(Entry& entry, ProcessExit exit) {
        const auto terminal = exit.cause == ProcessExitCause::RequestedStop
            ? InstanceState::Stopped
            : exit.code == 0 ? InstanceState::Exited : InstanceState::Failed;
        transition(entry, terminal, exit);
        entry.redactions.clear();
        entry.pending.clear();
    }

    void line(const std::shared_ptr<CallbackContext>& context, const LogLine& value) {
        std::lock_guard lock(mutex);
        auto& entry = *context->entry;
        if (entry.callback != context) return;
        auto safe = value;
        safe.text = redact(value.text, entry.redactions);
        if (entry.status.state() == InstanceState::Starting)
            entry.pending.emplace_back(std::move(safe));
        else
            lineLocked(entry, safe);
    }

    void exited(const std::shared_ptr<CallbackContext>& context, ProcessExit value) {
        std::lock_guard lock(mutex);
        auto& entry = *context->entry;
        if (entry.callback != context) return;
        if (entry.status.state() == InstanceState::Starting)
            entry.pending.emplace_back(value);
        else
            exitLocked(entry, value);
    }

    ProjectId projectId;
    ProcessBackend& backend;
    const LogStore& logs;
    ProjectStore& store;
    EventCallback onEvent;
    std::map<InstanceId, Entry> entries;
    LineClassifier classifier;
    mutable std::mutex mutex;
    std::mutex samplingMutex;
    std::mutex samplerWaitMutex;
    std::condition_variable_any samplerCv;
    std::jthread sampler;
};

Session::Session(Project project, ProcessBackend& backend, const LogStore& logs,
                 ProjectStore& store, EventCallback onEvent)
    : impl_(std::make_unique<Impl>(std::move(project), backend, logs, store,
                                  std::move(onEvent))) {}

Session::~Session() {
    if (!impl_) return;
    auto& impl = *impl_;
    impl.sampler.request_stop();
    impl.samplerCv.notify_all();
    if (impl.sampler.joinable()) impl.sampler.join();
    std::vector<ProcessHandle*> tokens;
    {
        std::lock_guard lock(impl.mutex);
        for (auto& [id, entry] : impl.entries) {
            (void)id;
            if (entry.token) tokens.push_back(entry.token.get());
        }
    }
    for (auto* token : tokens) (void)impl.backend.stop(*token);

    std::vector<std::unique_ptr<ProcessHandle>> released;
    {
        std::lock_guard lock(impl.mutex);
        for (auto& [id, entry] : impl.entries) {
            (void)id;
            if (entry.token) released.push_back(std::move(entry.token));
        }
    }
    released.clear(); // Token destruction drains callbacks; Impl remains alive.
    {
        std::lock_guard lock(impl.mutex);
        for (auto& [id, entry] : impl.entries) {
            (void)id;
            entry.callback.reset();
        }
    }
}

std::expected<void, std::error_code> Session::start(const InstanceId& id) {
    auto& impl = *impl_;
    Instance launch;
    std::string projectId;
    std::unique_ptr<ProcessHandle> oldToken;
    std::shared_ptr<Impl::CallbackContext> context;
    {
        std::lock_guard lock(impl.mutex);
        auto found = impl.entries.find(id);
        if (found == impl.entries.end())
            return std::unexpected(std::make_error_code(std::errc::no_such_file_or_directory));
        auto& entry = found->second;
        if (entry.status.state() == InstanceState::Starting ||
            entry.status.state() == InstanceState::Running)
            return std::unexpected(std::make_error_code(std::errc::operation_in_progress));
        oldToken = std::move(entry.token);
        entry.log.reset();
        entry.latestPath.reset();
        entry.pending.clear();
        entry.redactions.clear();
        context = std::make_shared<Impl::CallbackContext>(Impl::CallbackContext{&entry});
        entry.callback = context;
        impl.transition(entry, InstanceState::Starting);
        projectId = impl.projectId;
    }
    {
        std::lock_guard samplingLock(impl.samplingMutex);
    // The local owner keeps oldToken alive while waiting for any sampler that
    // may have borrowed its pointer; never release it under the Session mutex.
    oldToken.reset();
    }

    if (impl.store.isUnlocked()) {
        auto saved = impl.store.listUnlocked();
        if (!saved) {
            std::lock_guard lock(impl.mutex);
            auto& entry = *context->entry;
            if (entry.callback == context) impl.transition(entry, InstanceState::Failed);
            return std::unexpected(saved.error().cause ? saved.error().cause : notSupported());
        }
        const auto savedProject = std::find_if(saved->begin(), saved->end(),
            [&](const Project& value) { return value.id == projectId; });
        if (savedProject == saved->end()) {
            std::lock_guard lock(impl.mutex);
            auto& entry = *context->entry;
            if (entry.callback == context) impl.transition(entry, InstanceState::Failed);
            return std::unexpected(std::make_error_code(std::errc::no_such_file_or_directory));
        }
        const auto savedInstance = std::find_if(savedProject->instances.begin(), savedProject->instances.end(),
            [&](const Instance& value) { return value.id == id; });
        if (savedInstance == savedProject->instances.end()) {
            std::lock_guard lock(impl.mutex);
            auto& entry = *context->entry;
            if (entry.callback == context) impl.transition(entry, InstanceState::Failed);
            return std::unexpected(std::make_error_code(std::errc::no_such_file_or_directory));
        }
        launch = *savedInstance;
    } else {
        auto summaries = impl.store.list();
        if (!summaries) {
            std::lock_guard lock(impl.mutex);
            auto& entry = *context->entry;
            if (entry.callback == context) impl.transition(entry, InstanceState::Failed);
            return std::unexpected(summaries.error().cause ? summaries.error().cause : notSupported());
        }
        const auto summary = std::find_if(summaries->begin(), summaries->end(),
            [&](const ProjectSummary& value) { return value.project.id == projectId; });
        if (summary == summaries->end()) {
            std::lock_guard lock(impl.mutex);
            auto& entry = *context->entry;
            if (entry.callback == context) impl.transition(entry, InstanceState::Failed);
            return std::unexpected(std::make_error_code(std::errc::no_such_file_or_directory));
        }
        const auto savedInstance = std::find_if(summary->project.instances.begin(),
            summary->project.instances.end(), [&](const Instance& value) { return value.id == id; });
        if (savedInstance == summary->project.instances.end()) {
            std::lock_guard lock(impl.mutex);
            auto& entry = *context->entry;
            if (entry.callback == context) impl.transition(entry, InstanceState::Failed);
            return std::unexpected(std::make_error_code(std::errc::no_such_file_or_directory));
        }
        const auto overrides = summary->hasSavedOverrides.find(id);
        if (overrides == summary->hasSavedOverrides.end() || overrides->second) {
            std::lock_guard lock(impl.mutex);
            auto& entry = *context->entry;
            if (entry.callback == context) impl.transition(entry, InstanceState::Failed);
            return std::unexpected(std::make_error_code(std::errc::permission_denied));
        }
        launch = *savedInstance;
    }
    {
        std::lock_guard lock(impl.mutex);
        auto& entry = *context->entry;
        entry.urls = UrlScanner(launch.manualUrl);
        for (const auto& [key, value] : launch.environment) {
            (void)key;
            if (!value.empty() && std::find(entry.redactions.begin(), entry.redactions.end(), value) == entry.redactions.end())
                entry.redactions.push_back(value);
        }
    }

    auto opened = impl.logs.open(projectId, id);
    {
        std::lock_guard lock(impl.mutex);
        auto& entry = *context->entry;
        if (opened) {
            entry.latestPath = opened->path();
            entry.log.emplace(std::move(*opened));
        } else {
            impl.emit(id, LogOpenWarning{opened.error()});
        }
    }

    auto result = impl.backend.start(launch, {
        [&impl, context](const InstanceId&, const LogLine& line) {
            impl.line(context, line);
        },
        [&impl, context](const InstanceId&, ProcessExit exit) {
            impl.exited(context, exit);
        },
    });
    if (!result) {
        std::lock_guard lock(impl.mutex);
        auto& entry = *context->entry;
        if (entry.callback == context) {
            entry.log.reset();
            entry.redactions.clear();
            impl.transition(entry, InstanceState::Failed);
        }
        return std::unexpected(result.error());
    }

    {
        std::lock_guard lock(impl.mutex);
        auto& entry = *context->entry;
        entry.token = std::move(*result);
        entry.metrics.reset();
        if (entry.status.state() == InstanceState::Starting) {
            impl.transition(entry, InstanceState::Running);
            auto pending = std::move(entry.pending);
            for (const auto& event : pending) {
                if (const auto* line = std::get_if<LogLine>(&event))
                    impl.lineLocked(entry, *line);
                else
                    impl.exitLocked(entry, std::get<ProcessExit>(event));
            }
            if (entry.status.state() != InstanceState::Running)
                entry.redactions.clear();
        } else if (entry.status.state() != InstanceState::Running) {
            entry.redactions.clear();
        }
    }
    return {};
}

std::expected<void, std::error_code> Session::stop(const InstanceId& id) {
    auto& impl = *impl_;
    ProcessHandle* token = nullptr;
    {
        std::lock_guard lock(impl.mutex);
        auto found = impl.entries.find(id);
        if (found == impl.entries.end())
            return std::unexpected(std::make_error_code(std::errc::no_such_file_or_directory));
        if (!found->second.token) return {};
        token = found->second.token.get();
    }

    auto result = impl.backend.stop(*token);
    if (!result) return std::unexpected(result.error()); // Keep exact token for retry.

    std::unique_ptr<ProcessHandle> released;
    bool stillRunning;
    {
        std::lock_guard lock(impl.mutex);
        auto found = impl.entries.find(id);
        if (found == impl.entries.end()) return {};
        stillRunning = found->second.status.state() == InstanceState::Running;
        released = std::move(found->second.token);
        found->second.callback.reset();
        found->second.redactions.clear();
    }
    {
        std::lock_guard samplingLock(impl.samplingMutex);
        released.reset();
    }
    if (stillRunning)
        return std::unexpected(std::make_error_code(std::errc::protocol_error));
    return {};
}

std::expected<void, std::error_code> Session::restart(const InstanceId& id) {
    auto stopped = stop(id);
    if (!stopped) return stopped;
    return start(id);
}

std::expected<void, std::error_code> Session::runAll() {
    auto& impl = *impl_;
    std::vector<InstanceId> ids;
    {
        std::lock_guard lock(impl.mutex);
        for (const auto& [id, entry] : impl.entries)
            if (entry.status.state() != InstanceState::Starting &&
                entry.status.state() != InstanceState::Running)
                ids.push_back(id);
    }
    std::error_code first;
    for (const auto& id : ids) {
        auto result = start(id);
        if (!result && !first) first = result.error();
    }
    if (first) return std::unexpected(first);
    return {};
}

std::expected<void, std::error_code> Session::stopAll() {
    std::vector<InstanceId> ids;
    {
        std::lock_guard lock(impl_->mutex);
        for (const auto& [id, entry] : impl_->entries) {
            (void)entry;
            ids.push_back(id);
        }
    }
    std::error_code first;
    for (const auto& id : ids) {
        auto result = stop(id);
        if (!result && !first) first = result.error();
    }
    if (first) return std::unexpected(first);
    return {};
}

std::expected<void, StoreError> Session::addInstance(Instance instance) {
    auto& impl = *impl_;
    const auto existingSummary = impl.store.list();
    if (!existingSummary) return std::unexpected(existingSummary.error());
    const auto savedProject = std::find_if(existingSummary->begin(), existingSummary->end(),
        [&](const ProjectSummary& value) { return value.project.id == impl.projectId; });
    if (savedProject == existingSummary->end())
        return std::unexpected(StoreError{StoreErrorKind::NotFound, {}, {}});
    if (std::any_of(savedProject->project.instances.begin(), savedProject->project.instances.end(),
            [&](const Instance& value) { return value.id == instance.id; }))
        return std::unexpected(StoreError{StoreErrorKind::AlreadyExists, {}, {}});
    if (impl.entries.contains(instance.id))
        return std::unexpected(StoreError{StoreErrorKind::AlreadyExists, {}, {}});
    if (impl.store.isUnlocked()) {
        auto projects = impl.store.listUnlocked();
        if (!projects) return std::unexpected(projects.error());
        auto project = std::find_if(projects->begin(), projects->end(),
            [&](const Project& value) { return value.id == impl.projectId; });
        if (project == projects->end())
            return std::unexpected(StoreError{StoreErrorKind::NotFound, {}, {}});
        if (std::any_of(project->instances.begin(), project->instances.end(),
                [&](const Instance& value) { return value.id == instance.id; }))
            return std::unexpected(StoreError{StoreErrorKind::AlreadyExists, {}, {}});
        project->instances.push_back(instance);
        if (auto result = impl.store.update(*project); !result) return result;
    } else {
        if (!instance.environment.empty())
            return std::unexpected(StoreError{StoreErrorKind::VaultLocked, {}, {}});
        auto metadata = instance;
        metadata.environment.clear();
        if (auto result = impl.store.addInstanceMetadata(impl.projectId, metadata); !result)
            return result;
    }
    std::lock_guard lock(impl.mutex);
    impl.entries.try_emplace(instance.id, instance.id);
    return {};
}

std::expected<void, StoreError> Session::updateInstance(Instance instance) {
    auto& impl = *impl_;
    {
        std::lock_guard lock(impl.mutex);
        const auto found = impl.entries.find(instance.id);
        if (found == impl.entries.end())
            return std::unexpected(StoreError{StoreErrorKind::NotFound, {}, {}});
        if (found->second.status.state() == InstanceState::Starting ||
            found->second.status.state() == InstanceState::Running) {
            // Running settings remain untouched until next start.
        }
    }
    Project updated;
    if (impl.store.isUnlocked()) {
        auto projects = impl.store.listUnlocked();
        if (!projects) return std::unexpected(projects.error());
        auto saved = std::find_if(projects->begin(), projects->end(),
            [&](const Project& value) { return value.id == impl.projectId; });
        if (saved == projects->end())
            return std::unexpected(StoreError{StoreErrorKind::NotFound, {}, {}});
        updated = std::move(*saved);
        auto target = std::find_if(updated.instances.begin(), updated.instances.end(),
            [&](const Instance& value) { return value.id == instance.id; });
        if (target == updated.instances.end())
            return std::unexpected(StoreError{StoreErrorKind::NotFound, {}, {}});
        *target = instance;
        if (auto result = impl.store.update(updated); !result) return result;
    } else if (!instance.environment.empty())
        return std::unexpected(StoreError{StoreErrorKind::VaultLocked, {}, {}});
    else {
        auto summaries = impl.store.list();
        if (!summaries) return std::unexpected(summaries.error());
        const auto summary = std::find_if(summaries->begin(), summaries->end(),
            [&](const ProjectSummary& value) { return value.project.id == impl.projectId; });
        if (summary == summaries->end())
            return std::unexpected(StoreError{StoreErrorKind::NotFound, {}, {}});
        updated = summary->project;
        auto target = std::find_if(updated.instances.begin(), updated.instances.end(),
            [&](const Instance& value) { return value.id == instance.id; });
        if (target == updated.instances.end())
            return std::unexpected(StoreError{StoreErrorKind::NotFound, {}, {}});
        *target = instance;
        if (auto result = impl.store.updateMetadata(updated); !result) return result;
    }
    std::lock_guard lock(impl.mutex);
    return {};
}

std::optional<InstanceStatus> Session::status(const InstanceId& id) const {
    std::lock_guard lock(impl_->mutex);
    auto found = impl_->entries.find(id);
    return found == impl_->entries.end() ? std::nullopt
        : std::optional<InstanceStatus>(found->second.status);
}

std::optional<std::filesystem::path> Session::logPath(const InstanceId& id) const {
    std::lock_guard lock(impl_->mutex);
    auto found = impl_->entries.find(id);
    return found == impl_->entries.end() ? std::nullopt : found->second.latestPath;
}

std::optional<ProcessMetrics> Session::metrics(const InstanceId& id) const {
    std::lock_guard lock(impl_->mutex);
    const auto found = impl_->entries.find(id);
    return found == impl_->entries.end() ? std::nullopt : found->second.metrics;
}

} // namespace stackpad

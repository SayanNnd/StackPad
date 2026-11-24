#include "project_session_registry.hpp"

#include <QMetaObject>
#include <QVariant>
#include <algorithm>
#include <system_error>
#include <utility>

namespace {
constexpr qsizetype maxLogLines = 2000;
constexpr qsizetype maxLogBytes = 2 * 1024 * 1024;

QString fromUtf8(const std::string& value) {
    return QString::fromUtf8(value.data(), static_cast<qsizetype>(value.size()));
}
QString pathText(const std::filesystem::path& path) {
    const auto value = path.u8string();
    return QString::fromUtf8(reinterpret_cast<const char*>(value.data()), static_cast<qsizetype>(value.size()));
}
}

ProjectSessionRegistry::ProjectSessionRegistry(stackpad::ProjectStore& store, std::mutex& storeMutex,
                                               stackpad::ProcessBackend& backend,
                                               const stackpad::LogStore& logs)
    : store_(store), storeMutex_(storeMutex), backend_(backend), logs_(logs),
      owner_([this] {
          for (;;) {
              std::function<void()> task;
              {
                  std::unique_lock lock(queueMutex_);
                  ready_.wait(lock, [this] { return stopping_ || !queue_.empty(); });
                  if (stopping_ && queue_.empty()) break;
                  task = std::move(queue_.front());
                  queue_.erase(queue_.begin());
              }
              task();
          }
          sessions_.clear();
      }) {
    logPublicationTimer_ = new QTimer(this);
    logPublicationTimer_->setSingleShot(true);
    logPublicationTimer_->setInterval(16);
    connect(logPublicationTimer_, &QTimer::timeout, this,
            &ProjectSessionRegistry::publishDirtyLogs);
    qRegisterMetaType<ProjectSessionSnapshot>();
    qRegisterMetaType<stackpad::Project>();
    qRegisterMetaType<stackpad::SessionEvent>();
}

ProjectSessionRegistry::~ProjectSessionRegistry() {
    {
        std::lock_guard lock(queueMutex_);
        stopping_ = true;
    }
    ready_.notify_one();
    if (owner_.joinable()) owner_.join();
}

void ProjectSessionRegistry::enqueue(std::function<void()> task) {
    {
        std::lock_guard lock(queueMutex_);
        if (stopping_) return;
        queue_.push_back(std::move(task));
    }
    ready_.notify_one();
}

void ProjectSessionRegistry::ensure(const stackpad::ProjectId& id) {
    if (sessions_.contains(id)) return;
    stackpad::Project project;
    if (const auto cached = metadata_.find(id); cached != metadata_.end()) {
        project = cached->second;
    } else {
        std::lock_guard lock(storeMutex_);
        auto saved = store_.list();
        if (!saved) return;
        const auto found = std::find_if(saved->begin(), saved->end(),
            [&](const auto& summary) { return summary.project.id == id; });
        if (found == saved->end()) return;
        project = found->project; // list() guarantees environment maps are empty.
    }
    metadata_[id] = project;
    sessions_[id] = std::make_unique<stackpad::Session>(std::move(project), backend_, logs_, store_,
        [this, id](const stackpad::SessionEvent& event) { postEvent(id, event); });
}

void ProjectSessionRegistry::postEvent(const stackpad::ProjectId& id,
                                       const stackpad::SessionEvent& event) {
    if (const auto* log = std::get_if<stackpad::SessionLogLine>(&event.data)) {
        if (log->line.text.size() > static_cast<size_t>(maxLogBytes)) return;
        RetainedLogLine retained;
        retained.timestamp = QDateTime::currentDateTime();
        retained.stream = log->line.stream == stackpad::OutputStream::Stdout
                              ? QStringLiteral("stdout") : QStringLiteral("stderr");
        retained.text = fromUtf8(log->line.text);
        retained.errorLooking = log->errorLooking;
        retained.bytes = std::max(static_cast<qsizetype>(log->line.text.size()),
                                  static_cast<qsizetype>(retained.text.toUtf8().size()));
        if (retained.bytes > maxLogBytes) return;
        const auto key = std::make_pair(id, event.instanceId);
        bool schedule = false;
        {
            std::lock_guard lock(logMutex_);
            auto& buffer = logBuffers_[key];
            retained.sequence = buffer.nextSequence++;
            buffer.lines.push_back(std::move(retained));
            buffer.bytes += buffer.lines.back().bytes;
            while (buffer.lines.size() > maxLogLines || buffer.bytes > maxLogBytes) {
                buffer.bytes -= buffer.lines.front().bytes;
                buffer.lines.pop_front();
            }
            dirtyLogKeys_.insert(key);
            if (!logPublicationScheduled_) {
                logPublicationScheduled_ = true;
                schedule = true;
            }
        }
        if (schedule) queueLogPublication();
        return;
    }

    enqueue([this, id, event = std::move(event)] {
        const auto project = metadata_.find(id);
        if (project == metadata_.end() ||
            std::none_of(project->second.instances.begin(), project->second.instances.end(),
                         [&](const auto& instance) { return instance.id == event.instanceId; }))
            return;
        if (const auto* status = std::get_if<stackpad::InstanceStatus>(&event.data)) {
            auto& state = activity_[id];
            const bool active = status->state() == stackpad::InstanceState::Starting ||
                                status->state() == stackpad::InstanceState::Running;
            if (status->state() == stackpad::InstanceState::Starting)
                resetUrls(id, event.instanceId);
            else if (!active) {
                if (auto projectUrls = urls_.find(id); projectUrls != urls_.end())
                    projectUrls->second.erase(event.instanceId);
            }
            const bool wasActive = state.active.contains(event.instanceId);
            if (active && !wasActive) {
                if (state.active.empty()) {
                    state.started = std::chrono::steady_clock::now();
                }
                state.active.insert(event.instanceId);
            } else if (!active && wasActive) {
                state.active.erase(event.instanceId);
            }
        }
        if (const auto* urls = std::get_if<stackpad::InstanceUrls>(&event.data)) {
            const auto session = sessions_.find(id);
            const auto status = session == sessions_.end()
                ? std::optional<stackpad::InstanceStatus>{}
                : session->second->status(event.instanceId);
            if (status && (status->state() == stackpad::InstanceState::Starting ||
                           status->state() == stackpad::InstanceState::Running))
                urls_[id][event.instanceId] = *urls;
        }
        QMetaObject::invokeMethod(this, [this, projectId = fromUtf8(id), event] {
            emit sessionEvent(projectId, event);
        }, Qt::QueuedConnection);
    });
}

RetainedLogSnapshot ProjectSessionRegistry::logSnapshot(
    const QString& projectId, const QString& instanceId) const {
    const auto key = std::make_pair(projectId.toUtf8().toStdString(),
                                    instanceId.toUtf8().toStdString());
    std::lock_guard lock(logMutex_);
    const auto found = logBuffers_.find(key);
    if (found == logBuffers_.end()) return {};
    return {std::vector<RetainedLogLine>(found->second.lines.begin(),
                                         found->second.lines.end()),
            found->second.generation};
}

void ProjectSessionRegistry::clearLog(QString projectId, QString instanceId) {
    const auto id = projectId.toUtf8().toStdString();
    const auto instance = instanceId.toUtf8().toStdString();
    bool schedule = false;
    {
        std::lock_guard lock(logMutex_);
        auto& buffer = logBuffers_[{id, instance}];
        buffer.lines.clear();
        buffer.bytes = 0;
        ++buffer.generation;
        dirtyLogKeys_.insert({id, instance});
        if (!logPublicationScheduled_) {
            logPublicationScheduled_ = true;
            schedule = true;
        }
    }
    if (schedule) queueLogPublication();
}

void ProjectSessionRegistry::queueLogPublication() {
    QMetaObject::invokeMethod(this, [this] {
        if (!logPublicationTimer_->isActive()) logPublicationTimer_->start();
    }, Qt::QueuedConnection);
}

void ProjectSessionRegistry::publishDirtyLogs() {
    using Key = std::pair<stackpad::ProjectId, stackpad::InstanceId>;
    struct Publication {
        Key key;
        RetainedLogSnapshot snapshot;
    };
    std::vector<Publication> publications;
    {
        std::lock_guard lock(logMutex_);
        publications.reserve(dirtyLogKeys_.size());
        for (const auto& key : dirtyLogKeys_) {
            const auto found = logBuffers_.find(key);
            if (found == logBuffers_.end()) continue;
            publications.push_back({key,
                {std::vector<RetainedLogLine>(found->second.lines.begin(),
                                              found->second.lines.end()),
                 found->second.generation}});
        }
        dirtyLogKeys_.clear();
        logPublicationScheduled_ = false;
    }
    for (const auto& publication : publications) {
        emit logBufferChanged(fromUtf8(publication.key.first),
                              fromUtf8(publication.key.second),
                              publication.snapshot.lines, publication.snapshot.generation);
    }
}

void ProjectSessionRegistry::resetUrls(const stackpad::ProjectId& id,
                                       const stackpad::InstanceId& instanceId) {
    const auto project = metadata_.find(id);
    if (project == metadata_.end()) return;
    const auto instance = std::find_if(project->second.instances.begin(), project->second.instances.end(),
        [&](const auto& value) { return value.id == instanceId; });
    if (instance == project->second.instances.end()) return;
    urls_[id][instanceId] = stackpad::UrlScanner(instance->manualUrl).current();
}

void ProjectSessionRegistry::requestProject(QString projectId) {
    const auto id = projectId.toUtf8().toStdString();
    enqueue([this, id, projectId = std::move(projectId)] {
        stackpad::Project project;
        QString error;
        {
            std::lock_guard lock(storeMutex_);
            auto saved = store_.list();
            if (!saved) error = QStringLiteral("Could not read saved project metadata.");
            else {
                const auto found = std::find_if(saved->begin(), saved->end(),
                    [&](const auto& summary) { return summary.project.id == id; });
                if (found == saved->end()) error = QStringLiteral("Project no longer exists.");
                else project = found->project;
            }
        }
        if (error.isEmpty()) {
            metadata_[id] = project;
            ensure(id);
        }
        QMetaObject::invokeMethod(this, [this, projectId, project = std::move(project), error] {
            emit projectReady(projectId, project, error);
        }, Qt::QueuedConnection);
    });
}

void ProjectSessionRegistry::snapshot(const stackpad::ProjectId& id) {
    ensure(id);
    ProjectSessionSnapshot result;
    if (auto found = metadata_.find(id); found != metadata_.end()) {
        for (const auto& instance : found->second.instances) {
            ProjectSessionSnapshot::Instance row;
            row.id = instance.id;
            if (const auto session = sessions_.find(id); session != sessions_.end()) {
                if (auto state = session->second->status(instance.id)) row.state = state->state();
                row.metrics = session->second->metrics(instance.id);
                row.logPath = session->second->logPath(instance.id);
            }
            const bool active = row.state == stackpad::InstanceState::Starting ||
                                row.state == stackpad::InstanceState::Running;
            if (active) {
                if (const auto projectUrls = urls_.find(id); projectUrls != urls_.end()) {
                    if (const auto url = projectUrls->second.find(instance.id);
                        url != projectUrls->second.end())
                        row.urls = url->second;
                }
            }
            result.instances.push_back(std::move(row));
        }
    }
    QMetaObject::invokeMethod(this, [this, projectId = fromUtf8(id), result = std::move(result)] {
        emit snapshotReady(projectId, result);
    }, Qt::QueuedConnection);
}

void ProjectSessionRegistry::requestSnapshot(QString projectId) {
    const auto id = projectId.toUtf8().toStdString();
    enqueue([this, id] { snapshot(id); });
}

void ProjectSessionRegistry::requestActiveSnapshots() {
    {
        std::lock_guard lock(queueMutex_);
        if (stopping_ || activeSnapshotsQueued_) return;
        activeSnapshotsQueued_ = true;
        queue_.push_back([this] {
            for (const auto& [id, session] : sessions_) {
                const auto project = metadata_.find(id);
                if (project == metadata_.end()) continue;
                const bool active = std::any_of(project->second.instances.begin(),
                    project->second.instances.end(), [&](const auto& instance) {
                        const auto status = session->status(instance.id);
                        return status && (status->state() == stackpad::InstanceState::Starting ||
                                          status->state() == stackpad::InstanceState::Running);
                    });
                if (active) snapshot(id);
            }
            std::lock_guard lock(queueMutex_);
            activeSnapshotsQueued_ = false;
        });
    }
    ready_.notify_one();
}

void ProjectSessionRegistry::requestAction(QString projectId, QString action, QString instanceId) {
    const auto id = projectId.toUtf8().toStdString();
    const auto instance = instanceId.toUtf8().toStdString();
    enqueue([this, id, projectId = std::move(projectId), action = std::move(action),
             instanceId = std::move(instanceId), instance] {
        ensure(id);
        std::error_code failure;
        bool vaultBlocked = false;
        const auto session = sessions_.find(id);
        if (session == sessions_.end()) {
            failure = std::make_error_code(std::errc::no_such_file_or_directory);
        } else {
            std::map<stackpad::InstanceId, bool> wasActive;
            if (const auto project = metadata_.find(id); project != metadata_.end()) {
                for (const auto& value : project->second.instances) {
                    const auto state = session->second->status(value.id);
                    wasActive[value.id] = state &&
                        (state->state() == stackpad::InstanceState::Starting ||
                         state->state() == stackpad::InstanceState::Running);
                }
            }
            // Session start/restart reads saved launch data internally.
            if (action == "start" || action == "restart" || action == "runAll") {
                std::lock_guard lock(storeMutex_);
                if (!store_.isUnlocked()) {
                    auto saved = store_.list();
                    if (saved) {
                        const auto project = std::find_if(saved->begin(), saved->end(),
                            [&](const auto& summary) { return summary.project.id == id; });
                        if (project != saved->end()) {
                            const auto blocked = [&](const stackpad::InstanceId& instanceId) {
                                const auto override = project->hasSavedOverrides.find(instanceId);
                                if (override == project->hasSavedOverrides.end() || !override->second) return false;
                                const auto state = session->second->status(instanceId);
                                return action != "runAll" || !state
                                    || (state->state() != stackpad::InstanceState::Running
                                        && state->state() != stackpad::InstanceState::Starting);
                            };
                            if (action == "runAll") {
                                vaultBlocked = std::any_of(project->hasSavedOverrides.begin(),
                                    project->hasSavedOverrides.end(),
                                    [&](const auto& entry) { return entry.second && blocked(entry.first); });
                            } else {
                                vaultBlocked = blocked(instance);
                            }
                        }
                    }
                }
            }
            std::expected<void, std::error_code> result;
            if (action == "runAll" || action == "start" || action == "restart") {
                std::lock_guard lock(storeMutex_);
                if (action == "runAll") result = session->second->runAll();
                else if (action == "start") result = session->second->start(instance);
                else result = session->second->restart(instance);
            } else if (action == "stopAll") result = session->second->stopAll();
            else result = session->second->stop(instance);
            if (!result) failure = result.error();
            if (const auto project = metadata_.find(id); project != metadata_.end()) {
                for (const auto& value : project->second.instances) {
                    const bool selected = action == "runAll" || action == "stopAll" ||
                                          instance == value.id;
                    if (!selected) continue;
                    const auto state = session->second->status(value.id);
                    const bool active = state &&
                        (state->state() == stackpad::InstanceState::Starting ||
                         state->state() == stackpad::InstanceState::Running);
                    if ((action == "start" || action == "restart" || action == "runAll") &&
                        active && (!wasActive[value.id] || action == "restart"))
                        resetUrls(id, value.id);
                    else if ((action == "stop" || action == "stopAll") && !active)
                        urls_[id].erase(value.id);
                }
            }
        }
        QString error;
        if (failure == std::errc::permission_denied && vaultBlocked) {
            error = QStringLiteral("Unlock the vault to launch this instance.");
        } else if (failure) {
            error = QStringLiteral("Could not complete the instance action.");
        }
        snapshot(id);
        QMetaObject::invokeMethod(this, [this, projectId, action, error] {
            emit actionFinished(projectId, action, error);
        }, Qt::QueuedConnection);
    });
}

void ProjectSessionRegistry::requestRemoveProject(QString projectId) {
    const auto id = projectId.toUtf8().toStdString();
    enqueue([this, id, projectId = std::move(projectId)] {
        bool active = false;
        if (const auto session = sessions_.find(id); session != sessions_.end()) {
            if (const auto project = metadata_.find(id); project != metadata_.end()) {
                for (const auto& instance : project->second.instances) {
                    const auto status = session->second->status(instance.id);
                    if (status && (status->state() == stackpad::InstanceState::Starting ||
                                   status->state() == stackpad::InstanceState::Running)) {
                        active = true;
                        break;
                    }
                }
            }
        }

        bool removed = false;
        QString error;
        if (active) {
            error = QStringLiteral("Stop the project before removing it.");
        } else {
            std::lock_guard lock(storeMutex_);
            const auto result = store_.remove(id);
            removed = result.has_value();
            if (!removed) error = QStringLiteral("Could not remove saved project.");
        }
        if (removed) {
            sessions_.erase(id);
            metadata_.erase(id);
            urls_.erase(id);
            activity_.erase(id);
            std::lock_guard lock(logMutex_);
            for (auto it = logBuffers_.begin(); it != logBuffers_.end();) {
                if (it->first.first == id) it = logBuffers_.erase(it);
                else ++it;
            }
            for (auto it = dirtyLogKeys_.begin(); it != dirtyLogKeys_.end();) {
                if (it->first == id) it = dirtyLogKeys_.erase(it);
                else ++it;
            }
        }
        QMetaObject::invokeMethod(this, [this, projectId, removed, active, error] {
            emit projectRemovalFinished(projectId, removed, active, error);
        }, Qt::QueuedConnection);
    });
}

void ProjectSessionRegistry::requestLogPath(QString projectId, QString instanceId) {
    const auto id = projectId.toUtf8().toStdString();
    const auto instance = instanceId.toUtf8().toStdString();
    enqueue([this, id, projectId = std::move(projectId), instanceId = std::move(instanceId), instance] {
        ensure(id);
        std::optional<std::filesystem::path> path;
        if (const auto found = sessions_.find(id); found != sessions_.end())
            path = found->second->logPath(instance);
        const QString error = path ? QString{} : QStringLiteral("No saved log is available for this instance.");
        const QString text = path ? pathText(*path) : QString{};
        QMetaObject::invokeMethod(this, [this, projectId, instanceId, text, error] {
            emit logPathReady(projectId, instanceId, text, error);
        }, Qt::QueuedConnection);
    });
}

void ProjectSessionRegistry::requestUptime(QString projectId) {
    const auto id = projectId.toUtf8().toStdString();
    enqueue([this, id] {
        QVariant seconds;
        if (const auto found = activity_.find(id); found != activity_.end() &&
            !found->second.active.empty()) {
            const auto elapsed = std::chrono::steady_clock::now() - found->second.started;
            seconds = QVariant::fromValue<qlonglong>(
                std::chrono::duration_cast<std::chrono::seconds>(elapsed).count());
        }
        QMetaObject::invokeMethod(this, [this, projectId = fromUtf8(id), seconds] {
            emit uptimeReady(projectId, seconds);
        }, Qt::QueuedConnection);
    });
}

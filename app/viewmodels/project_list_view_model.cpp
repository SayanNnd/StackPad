#include "project_list_view_model.hpp"
#include "project_session_registry.hpp"
#include "project_view_model.hpp"

#include <QMetaObject>
#include <QDateTime>
#include <QRegularExpression>
#include <QTimer>

#include <algorithm>

namespace {
QString fromUtf8(const std::string& value) {
    return QString::fromUtf8(value.data(), static_cast<qsizetype>(value.size()));
}
QString pathText(const std::filesystem::path& path) {
    const auto value = path.u8string();
    return QString::fromUtf8(reinterpret_cast<const char*>(value.data()), static_cast<qsizetype>(value.size()));
}
QString stackName(stackpad::DetectedStack stack) {
    switch (stack) {
    case stackpad::DetectedStack::Node: return QStringLiteral("Node");
    case stackpad::DetectedStack::Vite: return QStringLiteral("Vite");
    case stackpad::DetectedStack::Expo: return QStringLiteral("Expo");
    default: return {};
    }
}
}

class ProjectListViewModel::Model final : public QAbstractListModel {
public:
    enum Role { ProjectIdRole = Qt::UserRole + 1, NameRole, PathRole, StackBadgesRole,
                InstanceCountRole, StatusRole, LastRunRole, RunningCountRole, CpuPercentRole, MemoryBytesRole };
    using QAbstractListModel::QAbstractListModel;
    struct Runtime {
        QString status = QStringLiteral("stopped");
        int runningCount = 0;
        double cpuPercent = 0;
        qulonglong memoryBytes = 0;
    };
    int rowCount(const QModelIndex& parent = {}) const override { return parent.isValid() ? 0 : rows.size(); }
    QVariant data(const QModelIndex& index, int role) const override {
        if (!index.isValid() || index.row() < 0 || index.row() >= rows.size()) return {};
        const auto& p = rows[index.row()];
        const auto state = runtime.find(p.id);
        const Runtime empty;
        const auto& values = state == runtime.end() ? empty : state->second;
        switch (role) {
        case ProjectIdRole: return fromUtf8(p.id);
        case NameRole: return fromUtf8(p.name);
        case PathRole: return pathText(p.root);
        case StackBadgesRole: {
            QStringList badges;
            for (const auto& instance : p.instances) {
                const auto badge = stackName(instance.stack);
                if (!badge.isEmpty() && !badges.contains(badge)) badges.push_back(badge);
            }
            return badges;
        }
        case InstanceCountRole: return static_cast<int>(p.instances.size());
        case StatusRole: return values.status;
        case LastRunRole:
            return p.lastRun ? QVariant(QDateTime::fromSecsSinceEpoch(p.lastRun->time_since_epoch().count())) : QVariant{};
        case RunningCountRole: return values.runningCount;
        case CpuPercentRole: return values.cpuPercent;
        case MemoryBytesRole: return QVariant::fromValue<qulonglong>(values.memoryBytes);
        default: return {};
        }
    }
    QHash<int, QByteArray> roleNames() const override {
        return {{ProjectIdRole, "projectId"}, {NameRole, "name"}, {PathRole, "path"},
                {StackBadgesRole, "stackBadges"}, {InstanceCountRole, "instanceCount"},
                {StatusRole, "status"}, {LastRunRole, "lastRun"}, {RunningCountRole, "runningCount"},
                {CpuPercentRole, "cpuPercent"}, {MemoryBytesRole, "memoryBytes"}};
    }
    std::vector<stackpad::Project> all;
    QVector<stackpad::Project> rows;
    std::unordered_map<std::string, Runtime> runtime;
    QString filter;
    void setRuntime(const std::string& id, Runtime value) {
        runtime[id] = std::move(value);
        const auto row = std::find_if(rows.cbegin(), rows.cend(),
            [&](const auto& project) { return project.id == id; });
        if (row == rows.cend()) return;
        const auto index = static_cast<int>(std::distance(rows.cbegin(), row));
        emit dataChanged(this->index(index, 0), this->index(index, 0),
                         {StatusRole, RunningCountRole, CpuPercentRole, MemoryBytesRole});
    }
    void apply() {
        beginResetModel();
        rows.clear();
        const auto needle = filter.toCaseFolded();
        for (const auto& p : all) {
            bool match = needle.isEmpty() || fromUtf8(p.name).toCaseFolded().contains(needle)
                         || pathText(p.root).toCaseFolded().contains(needle);
            for (const auto& instance : p.instances)
                match = match || fromUtf8(instance.name).toCaseFolded().contains(needle);
            if (match) rows.push_back(p);
        }
        endResetModel();
    }
};

ProjectListViewModel::ProjectListViewModel(stackpad::ProjectStore& store, QObject* parent)
    : ProjectListViewModel(store, nullptr, nullptr, parent) {}

ProjectListViewModel::ProjectListViewModel(stackpad::ProjectStore& store, std::mutex& storeMutex, QObject* parent)
    : ProjectListViewModel(store, &storeMutex, nullptr, parent) {}

ProjectListViewModel::ProjectListViewModel(stackpad::ProjectStore& store, std::mutex& storeMutex,
                                           ProjectSessionRegistry& sessions, QObject* parent)
    : ProjectListViewModel(store, &storeMutex, &sessions, parent) {}

ProjectListViewModel::ProjectListViewModel(stackpad::ProjectStore& store, std::mutex* storeMutex,
                                           ProjectSessionRegistry* sessions, QObject* parent)
    : QObject(parent), store_(store), storeMutex_(storeMutex ? storeMutex : &ownedStoreMutex_),
      model_(std::make_unique<Model>()), sessions_(sessions),
      worker_([this] {
          for (;;) {
              std::function<void()> task;
              {
                  std::unique_lock lock(queueMutex_);
                  queueReady_.wait(lock, [this] { return stopping_ || !queue_.empty(); });
                  if (stopping_ && queue_.empty()) return;
                  task = std::move(queue_.front());
                  queue_.erase(queue_.begin());
              }
              task();
          }
      }) {
    if (sessions_) {
        runtimeTimer_ = new QTimer(this);
        runtimeTimer_->setInterval(500);
        connect(runtimeTimer_, &QTimer::timeout, sessions_,
                &ProjectSessionRegistry::requestActiveSnapshots);
        connect(sessions_, &ProjectSessionRegistry::snapshotReady, this,
                [this](const QString& id, const ProjectSessionSnapshot& snapshot) {
                    applySnapshot(id, snapshot);
                });
        connect(sessions_, &ProjectSessionRegistry::sessionEvent, this,
                [this](const QString& id, const stackpad::SessionEvent& event) {
                    if (const auto* status = std::get_if<stackpad::InstanceStatus>(&event.data)) {
                        if (status->state() == stackpad::InstanceState::Starting ||
                            status->state() == stackpad::InstanceState::Running)
                            runtimeTimer_->start();
                        sessions_->requestSnapshot(id);
                    }
                });
        connect(sessions_, &ProjectSessionRegistry::actionFinished, this,
                [this](const QString& id, const QString& action, const QString& error) {
                    const auto found = pendingActions_.find(id.toUtf8().toStdString());
                    if (found == pendingActions_.end() || found->second != action) return;
                    pendingActions_.erase(found);
                    if (errorText_ != error) {
                        errorText_ = error;
                        emit errorTextChanged();
                    }
                });
        connect(sessions_, &ProjectSessionRegistry::projectRemovalFinished, this,
                &ProjectListViewModel::applyRegistryRemoval);
    }
    refresh();
}

ProjectListViewModel::~ProjectListViewModel() {
    { std::lock_guard lock(queueMutex_); stopping_ = true; }
    queueReady_.notify_one();
    if (worker_.joinable()) worker_.join();
}
QAbstractItemModel* ProjectListViewModel::projects() noexcept { return model_.get(); }
int ProjectListViewModel::totalCount() const noexcept { return static_cast<int>(model_->all.size()); }
QString ProjectListViewModel::searchText() const { return searchText_; }
void ProjectListViewModel::setSearchText(const QString& text) {
    if (text == searchText_) return;
    searchText_ = text;
    model_->filter = text;
    model_->apply();
    emit searchTextChanged();
    emit projectsChanged();
}
QString ProjectListViewModel::errorText() const { return errorText_; }
bool ProjectListViewModel::busy() const noexcept { return busy_; }
QString ProjectListViewModel::selectedProjectId() const { return selectedProjectId_; }
QObject* ProjectListViewModel::projectDetail() const { return projectDetail_; }
int ProjectListViewModel::runningCount() const noexcept { return runningCount_; }
double ProjectListViewModel::cpuPercent() const noexcept { return cpuPercent_; }
qulonglong ProjectListViewModel::memoryBytes() const noexcept { return memoryBytes_; }
void ProjectListViewModel::setBusy(bool value) {
    if (busy_ == value) return;
    busy_ = value;
    emit busyChanged();
}
void ProjectListViewModel::finishOperation() {
    if (--pendingOperations_ == 0) setBusy(false);
}
void ProjectListViewModel::enqueue(std::function<void()> task) {
    { std::lock_guard lock(queueMutex_); if (stopping_) return; queue_.push_back(std::move(task)); }
    queueReady_.notify_one();
}
void ProjectListViewModel::refresh() {
    ++pendingOperations_;
    setBusy(true);
    enqueue([this] {
        std::expected<std::vector<stackpad::ProjectSummary>, stackpad::StoreError> result;
        { std::lock_guard lock(*storeMutex_); result = store_.list(); }
        std::vector<stackpad::Project> projects;
        QString error;
        if (result) {
            projects.reserve(result->size());
            for (auto& summary : *result) projects.push_back(std::move(summary.project));
        } else error = QStringLiteral("Could not read saved projects.");
        QMetaObject::invokeMethod(this, [this, projects = std::move(projects), error]() mutable {
            if (error.isEmpty()) {
                model_->all = std::move(projects);
                if (!selectedProjectId_.isEmpty()
                    && std::none_of(model_->all.begin(), model_->all.end(), [this](const auto& project) {
                        return fromUtf8(project.id) == selectedProjectId_;
                    })) {
                    selectedProjectId_.clear();
                    emit selectedProjectIdChanged();
                }
                model_->apply();
                emit projectsChanged();
                publishRuntimeTotals();
            }
            if (errorText_ != error) { errorText_ = error; emit errorTextChanged(); }
            emit refreshCompleted(error.isEmpty());
            finishOperation();
        }, Qt::QueuedConnection);
    });
}
void ProjectListViewModel::removeProject(const QString& id) {
    const auto key = id.toUtf8().toStdString();
    if (sessions_) {
        if (pendingActions_.contains(key)) return;
        pendingActions_[key] = QStringLiteral("remove");
        ++pendingOperations_;
        setBusy(true);
        sessions_->requestRemoveProject(id);
        return;
    }
    ++pendingOperations_;
    setBusy(true);
    enqueue([this, key] {
        std::expected<void, stackpad::StoreError> result;
        { std::lock_guard lock(*storeMutex_); result = store_.remove(key); }
        QString error = result ? QString{} : QStringLiteral("Could not remove saved project.");
        QMetaObject::invokeMethod(this, [this, error, key] {
            if (errorText_ != error) { errorText_ = error; emit errorTextChanged(); }
            if (error.isEmpty()) {
                refresh();
                emit removeProjectCompleted(fromUtf8(key), true);
            } else {
                emit removeProjectCompleted(fromUtf8(key), false);
            }
            finishOperation();
        }, Qt::QueuedConnection);
    });
}

void ProjectListViewModel::runProject(const QString& id) {
    if (!sessions_) return;
    const auto key = id.toUtf8().toStdString();
    const auto project = std::find_if(model_->all.begin(), model_->all.end(),
        [&key](const auto& value) { return value.id == key; });
    if (project == model_->all.end() || project->instances.empty() || pendingActions_.contains(key))
        return;
    const auto state = model_->runtime.find(key);
    if (state != model_->runtime.end() &&
        (state->second.status == "running" || state->second.status == "starting" ||
         state->second.status == "stopping"))
        return;
    pendingActions_[key] = QStringLiteral("runAll");
    auto runtime = state == model_->runtime.end() ? Model::Runtime{} : state->second;
    runtime.status = QStringLiteral("starting");
    model_->setRuntime(key, runtime);
    sessions_->requestAction(id, QStringLiteral("runAll"));
    runtimeTimer_->start();
}

void ProjectListViewModel::stopProject(const QString& id) {
    if (!sessions_) return;
    const auto key = id.toUtf8().toStdString();
    const auto state = model_->runtime.find(key);
    if (state == model_->runtime.end() ||
        (state->second.status != "running" && state->second.status != "starting") ||
        pendingActions_.contains(key))
        return;
    pendingActions_[key] = QStringLiteral("stopAll");
    auto runtime = state->second;
    runtime.status = QStringLiteral("stopping");
    model_->setRuntime(key, runtime);
    sessions_->requestAction(id, QStringLiteral("stopAll"));
}

void ProjectListViewModel::applySnapshot(const QString& projectId,
                                         const ProjectSessionSnapshot& snapshot) {
    const auto key = projectId.toUtf8().toStdString();
    Model::Runtime runtime;
    bool starting = false;
    bool failed = false;
    for (const auto& instance : snapshot.instances) {
        if (instance.state == stackpad::InstanceState::Starting) starting = true;
        if (instance.state == stackpad::InstanceState::Failed) failed = true;
        if (instance.state != stackpad::InstanceState::Running) continue;
        ++runtime.runningCount;
        if (instance.metrics) {
            if (instance.metrics->cpuPercent) runtime.cpuPercent += *instance.metrics->cpuPercent;
            runtime.memoryBytes += instance.metrics->workingSetBytes;
        }
    }
    if (runtime.runningCount) runtime.status = QStringLiteral("running");
    else if (starting) runtime.status = QStringLiteral("starting");
    else if (failed) runtime.status = QStringLiteral("failed");
    model_->setRuntime(key, std::move(runtime));
    publishRuntimeTotals();
    const bool active = std::any_of(model_->runtime.begin(), model_->runtime.end(),
        [](const auto& entry) {
            return entry.second.status == "running" || entry.second.status == "starting" ||
                   entry.second.status == "stopping";
        });
    if (!active && runtimeTimer_) runtimeTimer_->stop();
}

void ProjectListViewModel::publishRuntimeTotals() {
    int running = 0;
    double cpu = 0;
    qulonglong memory = 0;
    for (const auto& project : model_->all) {
        const auto state = model_->runtime.find(project.id);
        if (state == model_->runtime.end()) continue;
        running += state->second.runningCount;
        cpu += state->second.cpuPercent;
        memory += state->second.memoryBytes;
    }
    if (running == runningCount_ && cpu == cpuPercent_ && memory == memoryBytes_) return;
    runningCount_ = running;
    cpuPercent_ = cpu;
    memoryBytes_ = memory;
    emit runtimeChanged();
}

void ProjectListViewModel::applyRegistryRemoval(const QString& projectId, bool removed,
                                               bool active, const QString& error) {
    const auto key = projectId.toUtf8().toStdString();
    const auto pending = pendingActions_.find(key);
    if (pending == pendingActions_.end() || pending->second != "remove") return;
    pendingActions_.erase(pending);
    if (removed) {
        std::erase_if(model_->all, [&key](const auto& project) { return project.id == key; });
        model_->runtime.erase(key);
        if (selectedProjectId_ == projectId) {
            selectedProjectId_.clear();
            emit selectedProjectIdChanged();
            closeProjectDetail();
        }
        model_->apply();
        emit projectsChanged();
        publishRuntimeTotals();
    }
    const auto message = active ? QStringLiteral("Stop the project before removing it.") : error;
    if (errorText_ != message) {
        errorText_ = message;
        emit errorTextChanged();
    }
    emit removeProjectCompleted(projectId, removed);
    finishOperation();
}

void ProjectListViewModel::selectProject(const QString& id) {
    const bool exists = std::any_of(model_->all.begin(), model_->all.end(), [&id](const auto& project) {
        return fromUtf8(project.id) == id;
    });
    if (!exists) return;
    if (selectedProjectId_ != id) {
        selectedProjectId_ = id;
        emit selectedProjectIdChanged();
        emit projectSelected(id);
    }
    if (!sessions_) return;
    closeProjectDetail();
    projectDetail_ = new ProjectViewModel(id, *sessions_, this);
    emit projectDetailChanged();
}

void ProjectListViewModel::closeProjectDetail() {
    if (!projectDetail_) return;
    delete projectDetail_;
    projectDetail_ = nullptr;
    emit projectDetailChanged();
}

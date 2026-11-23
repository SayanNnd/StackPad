#include "project_list_view_model.hpp"

#include <QMetaObject>
#include <QDateTime>
#include <QRegularExpression>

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
    int rowCount(const QModelIndex& parent = {}) const override { return parent.isValid() ? 0 : rows.size(); }
    QVariant data(const QModelIndex& index, int role) const override {
        if (!index.isValid() || index.row() < 0 || index.row() >= rows.size()) return {};
        const auto& p = rows[index.row()];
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
        case StatusRole: return QStringLiteral("stopped");
        case LastRunRole:
            return p.lastRun ? QVariant(QDateTime::fromSecsSinceEpoch(p.lastRun->time_since_epoch().count())) : QVariant{};
        case RunningCountRole: return 0;
        case CpuPercentRole: return 0.0;
        case MemoryBytesRole: return QVariant::fromValue<qlonglong>(0);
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
    QString filter;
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
    : ProjectListViewModel(store, nullptr, parent) {}

ProjectListViewModel::ProjectListViewModel(stackpad::ProjectStore& store, std::mutex& storeMutex, QObject* parent)
    : ProjectListViewModel(store, &storeMutex, parent) {}

ProjectListViewModel::ProjectListViewModel(stackpad::ProjectStore& store, std::mutex* storeMutex, QObject* parent)
    : QObject(parent), store_(store), storeMutex_(storeMutex ? storeMutex : &ownedStoreMutex_),
      model_(std::make_unique<Model>()),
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
      }) { refresh(); }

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
            }
            if (errorText_ != error) { errorText_ = error; emit errorTextChanged(); }
            emit refreshCompleted(error.isEmpty());
            finishOperation();
        }, Qt::QueuedConnection);
    });
}
void ProjectListViewModel::removeProject(const QString& id) {
    ++pendingOperations_;
    setBusy(true);
    const auto key = id.toUtf8().toStdString();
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

void ProjectListViewModel::selectProject(const QString& id) {
    const bool exists = std::any_of(model_->all.begin(), model_->all.end(), [&id](const auto& project) {
        return fromUtf8(project.id) == id;
    });
    if (!exists || selectedProjectId_ == id) return;
    selectedProjectId_ = id;
    emit selectedProjectIdChanged();
    emit projectSelected(id);
}

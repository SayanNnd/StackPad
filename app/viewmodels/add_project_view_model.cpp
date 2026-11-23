#include "add_project_view_model.hpp"

#include "stackpad/detect.hpp"

#include <QDir>
#include <QMetaObject>
#include <QProcess>
#include <QUuid>

#include <filesystem>
#include <functional>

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

QString commandText(const stackpad::Command& command) {
    QStringList parts{pathText(command.executable)};
    for (const auto& arg : command.args) parts.push_back(fromUtf8(arg));
    return parts.join(u' ');
}

std::filesystem::path filesystemPath(const QString& value) {
    const auto bytes = value.toUtf8();
    const auto* data = reinterpret_cast<const char8_t*>(bytes.constData());
    return std::filesystem::path(std::u8string(data, data + bytes.size()));
}
}

class AddProjectViewModel::Model final : public QAbstractListModel {
public:
    enum Role { InstanceIdRole = Qt::UserRole + 1, NameRole, WorkingDirRole, StackRole, CommandRole, SelectedRole };
    using QAbstractListModel::QAbstractListModel;
    int rowCount(const QModelIndex& parent = {}) const override { return parent.isValid() ? 0 : int(rows.size()); }
    QVariant data(const QModelIndex& index, int role) const override {
        if (!index.isValid() || index.row() < 0 || index.row() >= int(rows.size())) return {};
        const auto& row = rows[size_t(index.row())];
        switch (role) {
        case InstanceIdRole: return fromUtf8(row.instance.id);
        case NameRole: return fromUtf8(row.instance.name);
        case WorkingDirRole: return pathText(row.instance.workingDir);
        case StackRole: return stackName(row.instance.stack);
        case CommandRole: return row.command;
        case SelectedRole: return row.selected;
        default: return {};
        }
    }
    bool setData(const QModelIndex& index, const QVariant& value, int role) override {
        if (busy || !index.isValid() || index.row() < 0 || index.row() >= int(rows.size())) return false;
        auto& row = rows[size_t(index.row())];
        switch (role) {
        case NameRole: row.instance.name = value.toString().toUtf8().toStdString(); break;
        case WorkingDirRole:
            row.instance.workingDir = filesystemPath(value.toString());
            break;
        case CommandRole:
            row.command = value.toString();
            if (row.command != row.originalCommand) {
                const auto parts = QProcess::splitCommand(row.command);
                row.instance.command = {};
                if (!parts.isEmpty()) {
                    row.instance.command.executable = filesystemPath(parts.front());
                    for (qsizetype i = 1; i < parts.size(); ++i)
                        row.instance.command.args.push_back(parts[i].toUtf8().toStdString());
                }
            } else {
                row.instance.command = row.detectedCommand;
            }
            break;
        case SelectedRole: row.selected = value.toBool(); break;
        default: return false;
        }
        emit dataChanged(index, index, {role});
        if (onEdited) onEdited();
        return true;
    }
    Qt::ItemFlags flags(const QModelIndex& index) const override {
        return index.isValid() && !busy ? QAbstractListModel::flags(index) | Qt::ItemIsEditable : Qt::NoItemFlags;
    }
    void setBusy(bool value) {
        if (busy == value) return;
        busy = value;
        if (!rows.isEmpty()) emit dataChanged(index(0, 0), index(rows.size() - 1, 0));
    }
private:
    bool busy = false;
public:
    std::function<void()> onEdited;
    QHash<int, QByteArray> roleNames() const override {
        return {{InstanceIdRole, "instanceId"}, {NameRole, "name"}, {WorkingDirRole, "workingDir"},
                {StackRole, "stack"}, {CommandRole, "command"}, {SelectedRole, "selected"}};
    }
    struct Row {
        stackpad::Instance instance;
        stackpad::Command detectedCommand;
        QString command;
        QString originalCommand;
        bool selected = true;
    };
    QVector<Row> rows;
    void replace(std::vector<stackpad::Instance> instances) {
        beginResetModel();
        rows.clear();
        for (auto& instance : instances) {
            instance.id = QUuid::createUuid().toString(QUuid::WithoutBraces).toStdString();
            auto displayCommand = commandText(instance.command);
            const auto originalCommand = displayCommand;
            auto detectedCommand = instance.command;
            rows.push_back({std::move(instance), std::move(detectedCommand), std::move(displayCommand),
                            originalCommand, true});
        }
        endResetModel();
    }
    void addCustom(const std::filesystem::path& root) {
        stackpad::Instance instance;
        instance.id = QUuid::createUuid().toString(QUuid::WithoutBraces).toStdString();
        instance.name = "Custom";
        instance.workingDir = root;
        beginInsertRows({}, rows.size(), rows.size());
        rows.push_back({std::move(instance), {}, {}, {}, true});
        endInsertRows();
    }
};

AddProjectViewModel::AddProjectViewModel(QObject* parent)
    : AddProjectViewModel(nullptr, nullptr, parent) {}

AddProjectViewModel::AddProjectViewModel(stackpad::ProjectStore& store, std::mutex& storeMutex, QObject* parent)
    : AddProjectViewModel(&store, &storeMutex, parent) {}

AddProjectViewModel::AddProjectViewModel(stackpad::ProjectStore* store, std::mutex* storeMutex, QObject* parent)
    : QObject(parent), model_(std::make_unique<Model>()), store_(store), storeMutex_(storeMutex), worker_([this] {
        for (;;) {
            Request request;
            {
                std::unique_lock lock(mutex_);
                ready_.wait(lock, [this] { return stopping_ || request_.has_value(); });
                if (stopping_) return;
                request = std::move(*request_);
                request_.reset();
            }
            if (request.project) {
                bool succeeded = false;
                try {
                    std::lock_guard lock(*storeMutex_);
                    succeeded = bool(store_->addMetadata(*request.project));
                } catch (...) {}
                QMetaObject::invokeMethod(this, [this, succeeded, id = fromUtf8(request.project->id)] {
                    saving_ = false;
                    setBusy(false);
                    if (succeeded) {
                        setDirty(false);
                        model_->replace({});
                        emit instancesChanged();
                        folder_.clear();
                        emit folderChanged();
                        setErrorText({});
                        emit saved(id);
                    } else {
                        setErrorText(QStringLiteral("Could not save the project."));
                    }
                }, Qt::QueuedConnection);
                continue;
            }
            std::vector<stackpad::Instance> instances;
            QString error;
            bool succeeded = false;
            try {
                if (!std::filesystem::is_directory(request.path))
                    error = QStringLiteral("Choose an existing folder.");
                else {
                    instances = stackpad::Detector{}.suggestInstances(request.path);
                    if (instances.empty()) error = QStringLiteral("No runnable instances detected. Add one manually.");
                    succeeded = true;
                }
            } catch (const std::exception&) {
                error = QStringLiteral("Could not read the selected folder.");
            } catch (...) {
                error = QStringLiteral("Could not read the selected folder.");
            }
            QMetaObject::invokeMethod(this, [this, generation = request.generation,
                                              path = request.path, instances = std::move(instances),
                                              error, succeeded]() mutable {
                if (generation != generation_) return;
                if (succeeded) {
                    folder_ = pathText(path);
                    emit folderChanged();
                    model_->replace(std::move(instances));
                    emit instancesChanged();
                    setDirty(true);
                    if (validationAttempted_) prepareSave();
                }
                setErrorText(error);
                setBusy(false);
            }, Qt::QueuedConnection);
        }
    }) {
        model_->onEdited = [this] {
            setDirty(true);
            if (validationAttempted_) prepareSave();
        };
    }

AddProjectViewModel::~AddProjectViewModel() {
    { std::lock_guard lock(mutex_); stopping_ = true; }
    ready_.notify_one();
    if (worker_.joinable()) worker_.join();
}
QString AddProjectViewModel::folder() const { return folder_; }
QAbstractItemModel* AddProjectViewModel::instances() noexcept { return model_.get(); }
QVariantMap AddProjectViewModel::validationErrors() const { return validationErrors_; }
bool AddProjectViewModel::busy() const noexcept { return busy_; }
QString AddProjectViewModel::errorText() const { return errorText_; }
bool AddProjectViewModel::dirty() const noexcept { return dirty_; }
void AddProjectViewModel::setBusy(bool value) {
    if (busy_ == value) return;
    busy_ = value;
    model_->setBusy(value);
    emit busyChanged();
}
void AddProjectViewModel::setDirty(bool value) {
    if (dirty_ == value) return;
    dirty_ = value;
    emit dirtyChanged();
}
void AddProjectViewModel::setErrorText(QString value) {
    if (errorText_ == value) return;
    errorText_ = std::move(value);
    emit errorTextChanged();
}
void AddProjectViewModel::setFolder(const QUrl& url) {
    if (saving_) return;
    ++generation_;
    setErrorText({});
    if (!url.isLocalFile()) {
        setErrorText(QStringLiteral("Choose a local folder."));
        setBusy(false);
        return;
    }
    setBusy(true);
    auto path = filesystemPath(url.toLocalFile());
    requestDetection(std::move(path), generation_);
}
void AddProjectViewModel::requestDetection(std::filesystem::path path, quint64 generation) {
    { std::lock_guard lock(mutex_); request_ = Request{std::move(path), generation, std::nullopt}; }
    ready_.notify_one();
}
void AddProjectViewModel::addCustomInstance() {
    if (busy_) return;
    model_->addCustom(filesystemPath(folder_));
    emit instancesChanged();
    setDirty(true);
    if (validationAttempted_) prepareSave();
}
bool AddProjectViewModel::prepareSave() {
    validationAttempted_ = true;
    QVariantMap errors;
    if (folder_.isEmpty() || !QDir(folder_).exists())
        errors.insert(QStringLiteral("folder"), QStringLiteral("Choose an existing folder."));
    bool selected = false;
    for (qsizetype i = 0; i < model_->rows.size(); ++i) {
        const auto& row = model_->rows[i];
        if (!row.selected) continue;
        selected = true;
        const auto prefix = fromUtf8(row.instance.id) + u'.';
        if (QString::fromUtf8(row.instance.name).trimmed().isEmpty())
            errors.insert(prefix + QStringLiteral("name"), QStringLiteral("Enter an instance name."));
        if (row.instance.workingDir.empty())
            errors.insert(prefix + QStringLiteral("folder"), QStringLiteral("Choose an instance folder."));
        if (row.instance.command.executable.empty())
            errors.insert(prefix + QStringLiteral("command"), QStringLiteral("Enter a command."));
    }
    if (!selected)
        errors.insert(QStringLiteral("instances"), QStringLiteral("Select at least one instance."));
    for (qsizetype i = 0; i < model_->rows.size(); ++i) {
        const auto& row = model_->rows[i];
        if (!row.selected) continue;
        const auto name = QString::fromUtf8(row.instance.name).trimmed();
        if (name.isEmpty()) continue;
        for (qsizetype j = i + 1; j < model_->rows.size(); ++j) {
            const auto& other = model_->rows[j];
            if (other.selected && name.compare(QString::fromUtf8(other.instance.name).trimmed(),
                                               Qt::CaseInsensitive) == 0) {
                errors.insert(fromUtf8(row.instance.id) + QStringLiteral(".name"),
                              QStringLiteral("Instance names must be unique."));
                errors.insert(fromUtf8(other.instance.id) + QStringLiteral(".name"),
                              QStringLiteral("Instance names must be unique."));
            }
        }
    }
    const bool changed = validationErrors_ != errors;
    validationErrors_ = std::move(errors);
    if (changed) emit validationErrorsChanged();
    if (!validationErrors_.isEmpty()) {
        return false;
    }
    return true;
}
void AddProjectViewModel::save() {
    if (busy_ || !prepareSave()) return;
    if (!store_ || !storeMutex_) {
        setErrorText(QStringLiteral("Project saving is unavailable."));
        return;
    }
    stackpad::Project project;
    project.id = QUuid::createUuid().toString(QUuid::WithoutBraces).toStdString();
    project.root = filesystemPath(folder_);
    const auto name = project.root.filename().u8string();
    project.name = name.empty() ? folder_.toUtf8().toStdString()
        : std::string(reinterpret_cast<const char*>(name.data()), name.size());
    for (const auto& row : model_->rows) {
        if (!row.selected) continue;
        auto instance = row.instance;
        instance.name = QString::fromUtf8(instance.name).trimmed().toUtf8().toStdString();
        project.instances.push_back(std::move(instance));
    }
    saving_ = true;
    setBusy(true);
    {
        std::lock_guard lock(mutex_);
        request_ = Request{{}, generation_, std::move(project)};
    }
    ready_.notify_one();
}
void AddProjectViewModel::chooseFolder() {
    emit chooseFolderRequested();
}
void AddProjectViewModel::cancel() {
    if (saving_) return;
    ++generation_;
    { std::lock_guard lock(mutex_); request_.reset(); }
    model_->replace({});
    emit instancesChanged();
    folder_.clear();
    emit folderChanged();
    setErrorText({});
    if (!validationErrors_.isEmpty()) {
        validationErrors_.clear();
        emit validationErrorsChanged();
    }
    validationAttempted_ = false;
    setDirty(false);
    setBusy(false);
    emit cancelled();
}

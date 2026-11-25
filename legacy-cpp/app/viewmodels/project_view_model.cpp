#include "project_view_model.hpp"

#include <QMetaObject>
#include <QTimer>
#include <QUrl>
#include <algorithm>
#include <variant>

namespace {
QVariant validPort(const QVariant& value) {
    if (!value.isValid()) return {};
    const QUrl url(value.toString(), QUrl::StrictMode);
    const auto scheme = url.scheme().toLower();
    const auto host = url.host().toLower();
    const auto authority = value.toString().section(QStringLiteral("://"), 1, 1).section(QLatin1Char('/'), 0, 0);
    const int port = url.port(-1);
    if (!url.isValid() || (scheme != "http" && scheme != "https") ||
        (host != "localhost" && host != "127.0.0.1" && host != "::1") ||
        port < 1 || port > 65535 || authority.contains(QLatin1Char('@')) ||
        url.hasQuery() || url.hasFragment())
        return {};
    return port;
}
QString fromUtf8(const std::string& value) {
    return QString::fromUtf8(value.data(), static_cast<qsizetype>(value.size()));
}
QString stateName(stackpad::InstanceState state) {
    switch (state) {
    case stackpad::InstanceState::Starting: return QStringLiteral("starting");
    case stackpad::InstanceState::Running: return QStringLiteral("running");
    case stackpad::InstanceState::Exited: return QStringLiteral("exited");
    case stackpad::InstanceState::Failed: return QStringLiteral("failed");
    case stackpad::InstanceState::Stopped: return QStringLiteral("stopped");
    default: return QStringLiteral("idle");
    }
}
QString stackName(stackpad::DetectedStack stack) {
    switch (stack) {
    case stackpad::DetectedStack::Vite: return QStringLiteral("Vite");
    case stackpad::DetectedStack::Node: return QStringLiteral("Node");
    case stackpad::DetectedStack::Expo: return QStringLiteral("Expo");
    default: return QStringLiteral("Unknown");
    }
}
QString pathText(const std::filesystem::path& path) {
    const auto value = path.u8string();
    return QString::fromUtf8(reinterpret_cast<const char*>(value.data()), static_cast<qsizetype>(value.size()));
}
}

class ProjectViewModel::Model final : public QAbstractListModel {
public:
    struct Row {
        stackpad::Instance instance;
        QString state = QStringLiteral("idle");
        QVariant browserUrl, expoUrl, cpuPercent, memoryBytes, logPath;
    };
    enum Role { InstanceIdRole = Qt::UserRole + 1, NameRole, StackRole, CommandRole, StateRole,
                BrowserUrlRole, ExpoUrlRole, CpuRole, MemoryRole, LogPathRole, PortRole };
    int rowCount(const QModelIndex& parent = {}) const override {
        return parent.isValid() ? 0 : static_cast<int>(rows.size());
    }
    QVariant data(const QModelIndex& index, int role) const override {
        if (!index.isValid() || index.row() < 0 || index.row() >= static_cast<int>(rows.size())) return {};
        const auto& row = rows[static_cast<std::size_t>(index.row())];
        switch (role) {
        case InstanceIdRole: return fromUtf8(row.instance.id);
        case NameRole: return fromUtf8(row.instance.name);
        case StackRole: return stackName(row.instance.stack);
        case CommandRole: {
            QStringList parts{pathText(row.instance.command.executable)};
            for (const auto& arg : row.instance.command.args) parts.push_back(fromUtf8(arg));
            return parts.join(QLatin1Char(' '));
        }
        case StateRole: return row.state;
        case BrowserUrlRole: return row.browserUrl;
        case ExpoUrlRole: return row.expoUrl;
        case CpuRole: return row.cpuPercent;
        case MemoryRole: return row.memoryBytes;
        case LogPathRole: return row.logPath;
        case PortRole: return row.state == "running" ? validPort(row.browserUrl) : QVariant{};
        default: return {};
        }
    }
    QHash<int, QByteArray> roleNames() const override {
        return {{InstanceIdRole, "instanceId"}, {NameRole, "name"}, {StackRole, "stack"},
                {CommandRole, "command"}, {StateRole, "state"}, {BrowserUrlRole, "browserUrl"},
                {ExpoUrlRole, "expoUrl"}, {CpuRole, "cpuPercent"}, {MemoryRole, "memoryBytes"},
                {LogPathRole, "logPath"}, {PortRole, "port"}};
    }
    int find(const stackpad::InstanceId& id) const {
        for (int i = 0; i < static_cast<int>(rows.size()); ++i)
            if (rows[static_cast<std::size_t>(i)].instance.id == id) return i;
        return -1;
    }
    void setRows(const stackpad::Project& project) {
        beginResetModel();
        rows.clear();
        for (const auto& instance : project.instances) rows.push_back({instance});
        endResetModel();
    }
    std::vector<Row> rows;
};

ProjectViewModel::ProjectViewModel(QString projectId, ProjectSessionRegistry& registry, QObject* parent)
    : QObject(parent), id_(std::move(projectId)), registry_(registry), model_(std::make_unique<Model>()) {
    connect(&registry_, &ProjectSessionRegistry::projectReady, this,
        [this](const QString& id, const stackpad::Project& project, const QString& error) {
            if (id != id_) return;
            if (!error.isEmpty()) {
                setError(error);
                return;
            }
            name_ = fromUtf8(project.name);
            model_->setRows(project);
            loaded_ = true;
            emit projectChanged();
            requestSnapshot();
        }, Qt::QueuedConnection);
    connect(&registry_, &ProjectSessionRegistry::snapshotReady, this,
        [this](const QString& id, const ProjectSessionSnapshot& snapshot) {
            if (id != id_) return;
            snapshotPending_ = false;
            double cpu = 0;
            qulonglong memory = 0;
            bool hasCpu = false;
            bool hasMemory = false;
            for (const auto& item : snapshot.instances) {
                const int index = model_->find(item.id);
                if (index < 0) continue;
                auto& row = model_->rows[static_cast<std::size_t>(index)];
                const auto state = stateName(item.state);
                const bool active = state == "running" || state == "starting";
                const QVariant browser = active && !busy_ && item.urls.browser
                    ? QVariant(QString::fromStdString(*item.urls.browser)) : QVariant{};
                const QVariant expo = active && !busy_ && item.urls.expo
                    ? QVariant(QString::fromStdString(*item.urls.expo)) : QVariant{};
                const QVariant rowCpu = item.metrics && item.metrics->cpuPercent
                    ? QVariant(*item.metrics->cpuPercent) : QVariant{};
                const QVariant rowMemory = item.metrics
                    ? QVariant::fromValue<qulonglong>(item.metrics->workingSetBytes) : QVariant{};
                const QVariant logPath = item.logPath ? QVariant(pathText(*item.logPath)) : QVariant{};
                QVector<int> changed;
                if (row.state != state) { row.state = state; changed << Model::StateRole << Model::PortRole; }
                if (row.browserUrl != browser) { row.browserUrl = browser; changed << Model::BrowserUrlRole << Model::PortRole; }
                if (row.expoUrl != expo) { row.expoUrl = expo; changed << Model::ExpoUrlRole; }
                if (row.cpuPercent != rowCpu) { row.cpuPercent = rowCpu; changed << Model::CpuRole; }
                if (row.memoryBytes != rowMemory) { row.memoryBytes = rowMemory; changed << Model::MemoryRole; }
                if (row.logPath != logPath) { row.logPath = logPath; changed << Model::LogPathRole; }
                if (!changed.isEmpty())
                    emit model_->dataChanged(model_->index(index), model_->index(index), changed);
                if (item.metrics) {
                    if (item.metrics->cpuPercent) {
                        cpu += *item.metrics->cpuPercent;
                        hasCpu = true;
                    }
                    memory += item.metrics->workingSetBytes;
                    hasMemory = true;
                }
            }
            const QVariant nextCpu = hasCpu ? QVariant(cpu) : QVariant{};
            const QVariant nextMemory = hasMemory
                    ? QVariant::fromValue<qulonglong>(memory) : QVariant{};
            if (cpu_ != nextCpu || memory_ != nextMemory) {
                cpu_ = nextCpu;
                memory_ = nextMemory;
                emit metricsChanged();
            }
            emit projectChanged();
        }, Qt::QueuedConnection);
    connect(&registry_, &ProjectSessionRegistry::sessionEvent, this,
        [this](const QString& id, const stackpad::SessionEvent& event) {
            if (id != id_) return;
            const int index = model_->find(event.instanceId);
            if (index < 0) return;
            auto& row = model_->rows[static_cast<std::size_t>(index)];
            QVector<int> changed;
            if (const auto* status = std::get_if<stackpad::InstanceStatus>(&event.data)) {
                const auto state = stateName(status->state());
                if (row.state != state) { row.state = state; changed << Model::StateRole << Model::PortRole; }
                if (state == "starting" || state == "stopped" || state == "exited" ||
                    state == "failed" || state == "idle") {
                    if (row.browserUrl.isValid()) { row.browserUrl = {}; changed << Model::BrowserUrlRole; }
                    if (row.expoUrl.isValid()) { row.expoUrl = {}; changed << Model::ExpoUrlRole; }
                }
            } else if (const auto* urls = std::get_if<stackpad::InstanceUrls>(&event.data)) {
                if (row.state != "running" && row.state != "starting") return;
                const QVariant browser = urls->browser ? QVariant(QString::fromStdString(*urls->browser)) : QVariant{};
                const QVariant expo = urls->expo ? QVariant(QString::fromStdString(*urls->expo)) : QVariant{};
                if (row.browserUrl != browser) { row.browserUrl = browser; changed << Model::BrowserUrlRole << Model::PortRole; }
                if (row.expoUrl != expo) { row.expoUrl = expo; changed << Model::ExpoUrlRole; }
            } else if (std::holds_alternative<stackpad::LogOpenWarning>(event.data)) {
                setError(QStringLiteral("Could not open the instance log."));
            }
            if (!changed.isEmpty()) {
                emit model_->dataChanged(model_->index(index), model_->index(index), changed);
                emit projectChanged();
            }
        }, Qt::QueuedConnection);
    connect(&registry_, &ProjectSessionRegistry::actionFinished, this,
        [this](const QString& id, const QString&, const QString& error) {
            if (id != id_) return;
            busy_ = false;
            setError(error);
            emit busyChanged();
            emit actionCompleted(error.isEmpty());
            requestSnapshot();
        }, Qt::QueuedConnection);
    connect(&registry_, &ProjectSessionRegistry::logPathReady, this,
        [this](const QString& id, const QString&, const QString& path, const QString& error) {
            if (id != id_) return;
            if (!error.isEmpty()) setError(error);
            else emit logOpenRequested(path);
        }, Qt::QueuedConnection);
    connect(&registry_, &ProjectSessionRegistry::uptimeReady, this,
        [this](const QString& id, const QVariant& seconds) {
            if (id == id_ && uptime_ != seconds) { uptime_ = seconds; emit uptimeChanged(); }
        }, Qt::QueuedConnection);
    auto* timer = new QTimer(this);
    connect(timer, &QTimer::timeout, this, [this] {
        requestSnapshot();
        registry_.requestUptime(id_);
    });
    timer->start(500);
    registry_.requestProject(id_);
}
ProjectViewModel::~ProjectViewModel() = default;

QString ProjectViewModel::projectId() const { return id_; }
QString ProjectViewModel::name() const { return name_; }
QString ProjectViewModel::status() const {
    for (const auto& row : model_->rows)
        if (row.state == "running" || row.state == "starting") return row.state;
    return QStringLiteral("stopped");
}
QAbstractItemModel* ProjectViewModel::instances() const { return model_.get(); }
int ProjectViewModel::instanceCount() const { return model_->rowCount(); }
int ProjectViewModel::runningCount() const {
    int count = 0;
    for (const auto& row : model_->rows)
        if (row.state == "running") ++count;
    return count;
}
QVariant ProjectViewModel::cpuPercent() const { return cpu_; }
QVariant ProjectViewModel::memoryBytes() const {
    return memory_;
}
QVariant ProjectViewModel::uptimeSeconds() const { return uptime_; }
bool ProjectViewModel::busy() const { return busy_; }
QString ProjectViewModel::errorText() const { return error_; }

void ProjectViewModel::reportLogOpenFailure() {
    setError(QStringLiteral("Could not open the instance log."));
}

void ProjectViewModel::setError(QString error) {
    if (error_ == error) return;
    error_ = std::move(error);
    emit errorTextChanged();
}
void ProjectViewModel::requestSnapshot() {
    if (!loaded_ || snapshotPending_) return;
    snapshotPending_ = true;
    registry_.requestSnapshot(id_);
}
void ProjectViewModel::perform(QString action, QString instanceId) {
    if (busy_) return;
    for (int i = 0; i < model_->rowCount(); ++i) {
        auto& row = model_->rows[static_cast<std::size_t>(i)];
        const bool selected = action == "stopAll" || action == "runAll" ||
                              row.instance.id == instanceId.toUtf8().toStdString();
        const bool startingNewRun = action == "start" || action == "restart" || action == "runAll";
        const bool clear = selected && (action == "restart" || action == "stop" ||
            action == "stopAll" || (startingNewRun && row.state != "running" && row.state != "starting"));
        if (!clear) continue;
        QVector<int> changed;
        if (row.browserUrl.isValid()) { row.browserUrl = {}; changed << Model::BrowserUrlRole; }
        if (row.expoUrl.isValid()) { row.expoUrl = {}; changed << Model::ExpoUrlRole; }
        if (!changed.isEmpty()) {
            changed << Model::PortRole;
            emit model_->dataChanged(model_->index(i), model_->index(i), changed);
        }
    }
    busy_ = true;
    emit busyChanged();
    setError({});
    registry_.requestAction(id_, std::move(action), std::move(instanceId));
}
void ProjectViewModel::runAll() { perform(QStringLiteral("runAll")); }
void ProjectViewModel::stopAll() { perform(QStringLiteral("stopAll")); }
void ProjectViewModel::startInstance(const QString& id) { perform(QStringLiteral("start"), id); }
void ProjectViewModel::stopInstance(const QString& id) { perform(QStringLiteral("stop"), id); }
void ProjectViewModel::restartInstance(const QString& id) { perform(QStringLiteral("restart"), id); }
void ProjectViewModel::openLog(const QString& id) {
    registry_.requestLogPath(id_, id);
}
void ProjectViewModel::openPort(const QString& id) {
    if (busy_) return;
    const int index = model_->find(id.toUtf8().toStdString());
    if (index < 0) return;
    const auto& row = model_->rows[static_cast<std::size_t>(index)];
    if (row.state != "running" || !validPort(row.browserUrl).isValid()) return;
    emit portOpenRequested(QUrl(row.browserUrl.toString(), QUrl::StrictMode));
}
QObject* ProjectViewModel::createLogViewModel(const QString& instanceId) {
    const int index = model_->find(instanceId.toUtf8().toStdString());
    if (instanceId.isEmpty() || index < 0) {
        setError(QStringLiteral("Unknown instance."));
        return nullptr;
    }
    setError({});
    return new LogViewModel(id_, instanceId, registry_, this);
}

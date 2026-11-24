#pragma once

#include "stackpad/logstore.hpp"
#include "stackpad/session.hpp"

#include <QObject>
#include <QDateTime>
#include <QTimer>
#include <QVariant>
#include <condition_variable>
#include <deque>
#include <map>
#include <mutex>
#include <thread>
#include <chrono>
#include <set>
#include <vector>

struct ProjectSessionSnapshot {
    struct Instance {
        stackpad::InstanceId id;
        stackpad::InstanceState state = stackpad::InstanceState::Idle;
        stackpad::InstanceUrls urls;
        std::optional<stackpad::ProcessMetrics> metrics;
        std::optional<std::filesystem::path> logPath;
    };
    std::vector<Instance> instances;
};
Q_DECLARE_METATYPE(ProjectSessionSnapshot)
Q_DECLARE_METATYPE(stackpad::Project)
Q_DECLARE_METATYPE(stackpad::SessionEvent)

struct RetainedLogLine {
    quint64 sequence = 0;
    QDateTime timestamp;
    QString stream;
    QString text;
    bool errorLooking = false;
    qsizetype bytes = 0;
};
Q_DECLARE_METATYPE(RetainedLogLine)

struct RetainedLogSnapshot {
    std::vector<RetainedLogLine> lines;
    quint64 generation = 0;
};

class ProjectSessionRegistry final : public QObject {
    Q_OBJECT
public:
    ProjectSessionRegistry(stackpad::ProjectStore& store, std::mutex& storeMutex,
                           stackpad::ProcessBackend& backend, const stackpad::LogStore& logs);
    ~ProjectSessionRegistry() override;
    ProjectSessionRegistry(const ProjectSessionRegistry&) = delete;
    ProjectSessionRegistry& operator=(const ProjectSessionRegistry&) = delete;

    void requestProject(QString projectId);
    void requestSnapshot(QString projectId);
    void requestActiveSnapshots();
    void requestAction(QString projectId, QString action, QString instanceId = {});
    void requestRemoveProject(QString projectId);
    void requestLogPath(QString projectId, QString instanceId);
    void requestUptime(QString projectId);
    RetainedLogSnapshot logSnapshot(const QString& projectId, const QString& instanceId) const;
    void clearLog(QString projectId, QString instanceId);

signals:
    void projectReady(const QString& projectId, const stackpad::Project& project, const QString& error);
    void snapshotReady(const QString& projectId, const ProjectSessionSnapshot& snapshot);
    void sessionEvent(const QString& projectId, const stackpad::SessionEvent& event);
    void actionFinished(const QString& projectId, const QString& action, const QString& error);
    void projectRemovalFinished(const QString& projectId, bool removed, bool active,
                                const QString& error);
    void logPathReady(const QString& projectId, const QString& instanceId, const QString& path,
                      const QString& error);
    void uptimeReady(const QString& projectId, const QVariant& seconds);
    void logBufferChanged(const QString& projectId, const QString& instanceId,
                          const std::vector<RetainedLogLine>& lines, quint64 generation);

private:
    void enqueue(std::function<void()> task);
    void ensure(const stackpad::ProjectId& id);
    void postEvent(const stackpad::ProjectId& id, const stackpad::SessionEvent& event);
    void queueLogPublication();
    void publishDirtyLogs();
    void snapshot(const stackpad::ProjectId& id);
    void resetUrls(const stackpad::ProjectId& id, const stackpad::InstanceId& instanceId);
    stackpad::ProjectStore& store_;
    std::mutex& storeMutex_;
    stackpad::ProcessBackend& backend_;
    const stackpad::LogStore& logs_;
    std::mutex queueMutex_;
    std::condition_variable ready_;
    std::vector<std::function<void()>> queue_;
    bool stopping_ = false;
    bool activeSnapshotsQueued_ = false;
    std::thread owner_;
    std::map<stackpad::ProjectId, std::unique_ptr<stackpad::Session>> sessions_;
    std::map<stackpad::ProjectId, stackpad::Project> metadata_;
    std::map<stackpad::ProjectId, std::map<stackpad::InstanceId, stackpad::InstanceUrls>> urls_;
    struct Activity {
        std::set<stackpad::InstanceId> active;
        std::chrono::steady_clock::time_point started;
    };
    std::map<stackpad::ProjectId, Activity> activity_;
    struct LogBuffer {
        std::deque<RetainedLogLine> lines;
        qsizetype bytes = 0;
        quint64 nextSequence = 1;
        quint64 generation = 0;
    };
    mutable std::mutex logMutex_;
    std::map<std::pair<stackpad::ProjectId, stackpad::InstanceId>, LogBuffer> logBuffers_;
    std::set<std::pair<stackpad::ProjectId, stackpad::InstanceId>> dirtyLogKeys_;
    bool logPublicationScheduled_ = false;
    QTimer* logPublicationTimer_ = nullptr;
};

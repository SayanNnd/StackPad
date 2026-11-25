#pragma once

#include "stackpad/store.hpp"

#include <QAbstractListModel>
#include <QObject>
#include <QString>
#include <QVector>

#include <functional>
#include <memory>
#include <mutex>
#include <condition_variable>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

class ProjectSessionRegistry;
class ProjectViewModel;
class QTimer;
struct ProjectSessionSnapshot;

class ProjectListViewModel final : public QObject {
    Q_OBJECT
    Q_PROPERTY(QAbstractItemModel* projects READ projects CONSTANT)
    Q_PROPERTY(int totalCount READ totalCount NOTIFY projectsChanged)
    Q_PROPERTY(QString searchText READ searchText WRITE setSearchText NOTIFY searchTextChanged)
    Q_PROPERTY(QString errorText READ errorText NOTIFY errorTextChanged)
    Q_PROPERTY(bool busy READ busy NOTIFY busyChanged)
    Q_PROPERTY(QString selectedProjectId READ selectedProjectId NOTIFY selectedProjectIdChanged)
    Q_PROPERTY(QObject* projectDetail READ projectDetail NOTIFY projectDetailChanged)
    Q_PROPERTY(int runningCount READ runningCount NOTIFY runtimeChanged)
    Q_PROPERTY(double cpuPercent READ cpuPercent NOTIFY runtimeChanged)
    Q_PROPERTY(qulonglong memoryBytes READ memoryBytes NOTIFY runtimeChanged)
public:
    explicit ProjectListViewModel(stackpad::ProjectStore& store, QObject* parent = nullptr);
    ProjectListViewModel(stackpad::ProjectStore& store, std::mutex& storeMutex, QObject* parent = nullptr);
    ProjectListViewModel(stackpad::ProjectStore& store, std::mutex& storeMutex,
                         ProjectSessionRegistry& sessions, QObject* parent = nullptr);
    ~ProjectListViewModel() override;
    QAbstractItemModel* projects() noexcept;
    int totalCount() const noexcept;
    QString searchText() const;
    void setSearchText(const QString& text);
    QString errorText() const;
    bool busy() const noexcept;
    QString selectedProjectId() const;
    QObject* projectDetail() const;
    int runningCount() const noexcept;
    double cpuPercent() const noexcept;
    qulonglong memoryBytes() const noexcept;
    Q_INVOKABLE void refresh();
    Q_INVOKABLE void removeProject(const QString& id);
    Q_INVOKABLE void runProject(const QString& id);
    Q_INVOKABLE void stopProject(const QString& id);
    Q_INVOKABLE void selectProject(const QString& id);
    Q_INVOKABLE void closeProjectDetail();
signals:
    void projectsChanged();
    void searchTextChanged();
    void errorTextChanged();
    void busyChanged();
    void selectedProjectIdChanged();
    void projectDetailChanged();
    void runtimeChanged();
    void projectSelected(const QString& projectId);
    void refreshCompleted(bool succeeded);
    void removeProjectCompleted(const QString& projectId, bool succeeded);
private:
    class Model;
    ProjectListViewModel(stackpad::ProjectStore& store, std::mutex* storeMutex,
                         ProjectSessionRegistry* sessions, QObject* parent);
    void enqueue(std::function<void()> task);
    void setBusy(bool busy);
    void finishOperation();
    void applySnapshot(const QString& projectId, const ProjectSessionSnapshot& snapshot);
    void applyRegistryRemoval(const QString& projectId, bool removed, bool active, const QString& error);
    void publishRuntimeTotals();
    stackpad::ProjectStore& store_;
    std::mutex ownedStoreMutex_;
    std::mutex* storeMutex_ = &ownedStoreMutex_;
    std::unique_ptr<Model> model_;
    QString searchText_;
    QString errorText_;
    bool busy_ = false;
    int pendingOperations_ = 0;
    QString selectedProjectId_;
    ProjectSessionRegistry* sessions_ = nullptr;
    ProjectViewModel* projectDetail_ = nullptr;
    QTimer* runtimeTimer_ = nullptr;
    int runningCount_ = 0;
    double cpuPercent_ = 0;
    qulonglong memoryBytes_ = 0;
    std::unordered_map<std::string, QString> pendingActions_;
    std::mutex queueMutex_;
    std::condition_variable queueReady_;
    std::vector<std::function<void()>> queue_;
    bool stopping_ = false;
    std::thread worker_;
};

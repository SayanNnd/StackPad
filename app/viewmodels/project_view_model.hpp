#pragma once

#include "project_session_registry.hpp"
#include "log_view_model.hpp"

#include <QAbstractListModel>
#include <QObject>
#include <QString>
#include <QVariant>
#include <QUrl>
#include <memory>

class ProjectViewModel final : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString projectId READ projectId CONSTANT)
    Q_PROPERTY(QString name READ name NOTIFY projectChanged)
    Q_PROPERTY(QString status READ status NOTIFY projectChanged)
    Q_PROPERTY(QAbstractItemModel* instances READ instances CONSTANT)
    Q_PROPERTY(int instanceCount READ instanceCount NOTIFY projectChanged)
    Q_PROPERTY(int runningCount READ runningCount NOTIFY projectChanged)
    Q_PROPERTY(QVariant cpuPercent READ cpuPercent NOTIFY metricsChanged)
    Q_PROPERTY(QVariant memoryBytes READ memoryBytes NOTIFY metricsChanged)
    Q_PROPERTY(QVariant uptimeSeconds READ uptimeSeconds NOTIFY uptimeChanged)
    Q_PROPERTY(bool busy READ busy NOTIFY busyChanged)
    Q_PROPERTY(QString errorText READ errorText NOTIFY errorTextChanged)
public:
    ProjectViewModel(QString projectId, ProjectSessionRegistry& registry, QObject* parent = nullptr);
    ~ProjectViewModel() override;
    QString projectId() const;
    QString name() const;
    QString status() const;
    QAbstractItemModel* instances() const;
    int instanceCount() const;
    int runningCount() const;
    QVariant cpuPercent() const;
    QVariant memoryBytes() const;
    QVariant uptimeSeconds() const;
    bool busy() const;
    QString errorText() const;
    Q_INVOKABLE void runAll();
    Q_INVOKABLE void stopAll();
    Q_INVOKABLE void startInstance(const QString& id);
    Q_INVOKABLE void stopInstance(const QString& id);
    Q_INVOKABLE void restartInstance(const QString& id);
    Q_INVOKABLE void openLog(const QString& id);
    Q_INVOKABLE void openPort(const QString& id);
    Q_INVOKABLE QObject* createLogViewModel(const QString& instanceId);
    Q_INVOKABLE void reportLogOpenFailure();
signals:
    void projectChanged();
    void metricsChanged();
    void busyChanged();
    void errorTextChanged();
    void actionCompleted(bool succeeded);
    void logOpenRequested(const QString& path);
    void uptimeChanged();
    void portOpenRequested(const QUrl& url);
private:
    class Model;
    void perform(QString action, QString instanceId = {});
    void setError(QString error);
    void requestSnapshot();
    QString id_;
    ProjectSessionRegistry& registry_;
    std::unique_ptr<Model> model_;
    QString name_;
    QString error_;
    QVariant cpu_;
    QVariant memory_;
    QVariant uptime_;
    bool busy_ = false;
    bool loaded_ = false;
    bool snapshotPending_ = false;
};

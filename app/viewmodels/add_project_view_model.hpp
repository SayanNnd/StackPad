#pragma once

#include "stackpad/store.hpp"

#include <QAbstractListModel>
#include <QObject>
#include <QString>
#include <QStringList>
#include <QUrl>
#include <QVector>
#include <QVariantMap>

#include <condition_variable>
#include <memory>
#include <mutex>
#include <optional>
#include <thread>
#include <vector>

class AddProjectViewModel final : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString folder READ folder NOTIFY folderChanged)
    Q_PROPERTY(QAbstractItemModel* instances READ instances CONSTANT)
    Q_PROPERTY(bool dirty READ dirty NOTIFY dirtyChanged)
    Q_PROPERTY(QVariantMap validationErrors READ validationErrors NOTIFY validationErrorsChanged)
    Q_PROPERTY(bool busy READ busy NOTIFY busyChanged)
    Q_PROPERTY(QString errorText READ errorText NOTIFY errorTextChanged)
public:
    explicit AddProjectViewModel(QObject* parent = nullptr);
    AddProjectViewModel(stackpad::ProjectStore& store, std::mutex& storeMutex, QObject* parent = nullptr);
    ~AddProjectViewModel() override;
    QString folder() const;
    QAbstractItemModel* instances() noexcept;
    QVariantMap validationErrors() const;
    bool busy() const noexcept;
    QString errorText() const;
    bool dirty() const noexcept;
    Q_INVOKABLE bool prepareSave();
    Q_INVOKABLE void save();
    Q_INVOKABLE void setFolder(const QUrl& localUrl);
    Q_INVOKABLE void addCustomInstance();
    Q_INVOKABLE void cancel();
    Q_INVOKABLE void chooseFolder();
signals:
    void folderChanged();
    void instancesChanged();
    void validationErrorsChanged();
    void busyChanged();
    void errorTextChanged();
    void cancelled();
    void saved(const QString& projectId);
    void dirtyChanged();
    void chooseFolderRequested();
private:
    class Model;
    AddProjectViewModel(stackpad::ProjectStore* store, std::mutex* storeMutex, QObject* parent);
    void setBusy(bool value);
    void setErrorText(QString value);
    void setDirty(bool value);
    void requestDetection(std::filesystem::path path, quint64 generation);
    std::unique_ptr<Model> model_;
    stackpad::ProjectStore* store_ = nullptr;
    std::mutex* storeMutex_ = nullptr;
    QString folder_;
    QString errorText_;
    bool busy_ = false;
    quint64 generation_ = 0;
    std::mutex mutex_;
    std::condition_variable ready_;
    struct Request {
        std::filesystem::path path;
        quint64 generation = 0;
        std::optional<stackpad::Project> project;
    };
    std::optional<Request> request_;
    bool stopping_ = false;
    std::thread worker_;
    bool dirty_ = false;
    bool saving_ = false;
    QVariantMap validationErrors_;
    bool validationAttempted_ = false;
};

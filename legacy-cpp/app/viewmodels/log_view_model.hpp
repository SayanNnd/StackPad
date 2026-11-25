#pragma once

#include "project_session_registry.hpp"

#include <QAbstractListModel>
#include <QObject>
#include <QString>
#include <vector>

class LogViewModel final : public QObject {
    Q_OBJECT
    Q_PROPERTY(QAbstractItemModel* lines READ lines CONSTANT)
    Q_PROPERTY(QString searchText READ searchText NOTIFY searchTextChanged)
    Q_PROPERTY(bool errorsOnly READ errorsOnly NOTIFY errorsOnlyChanged)
    Q_PROPERTY(bool autoScroll READ autoScroll NOTIFY autoScrollChanged)
public:
    LogViewModel(QString projectId, QString instanceId, ProjectSessionRegistry& registry,
                 QObject* parent = nullptr);
    QAbstractItemModel* lines() const;
    QString searchText() const;
    bool errorsOnly() const;
    bool autoScroll() const;
    Q_INVOKABLE void clear();
    Q_INVOKABLE void setSearchText(const QString& text);
    Q_INVOKABLE void setErrorsOnly(bool enabled);
    Q_INVOKABLE void setAutoScroll(bool enabled);
signals:
    void searchTextChanged();
    void errorsOnlyChanged();
    void autoScrollChanged();
private:
    class Model;
    QString projectId_;
    QString instanceId_;
    ProjectSessionRegistry& registry_;
    Model* model_;
    QString searchText_;
    bool errorsOnly_ = false;
    bool autoScroll_ = true;
};

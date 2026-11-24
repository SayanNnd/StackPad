#include "log_view_model.hpp"

#include <QByteArray>
#include <algorithm>

class LogViewModel::Model final : public QAbstractListModel {
public:
    enum Role { TimestampRole = Qt::UserRole + 1, StreamRole, TextRole, ErrorLookingRole };
    explicit Model(QObject* parent) : QAbstractListModel(parent) {}

    int rowCount(const QModelIndex& parent = {}) const override {
        return parent.isValid() ? 0 : static_cast<int>(visible_.size());
    }
    QVariant data(const QModelIndex& index, int role) const override {
        if (!index.isValid() || index.row() < 0 ||
            static_cast<size_t>(index.row()) >= visible_.size()) return {};
        const auto& line = lines_[static_cast<size_t>(visible_[static_cast<size_t>(index.row())])];
        switch (role) {
        case TimestampRole: return line.timestamp;
        case StreamRole: return line.stream;
        case TextRole: return line.text;
        case ErrorLookingRole: return line.errorLooking;
        default: return {};
        }
    }
    QHash<int, QByteArray> roleNames() const override {
        return {{TimestampRole, "timestamp"}, {StreamRole, "stream"},
                {TextRole, "text"}, {ErrorLookingRole, "errorLooking"}};
    }
    void replace(std::vector<RetainedLogLine> lines, quint64 generation,
                 const QString& search, bool errorsOnly) {
        if (generation < generation_) return;
        beginResetModel();
        lines_ = std::move(lines);
        generation_ = generation;
        rebuild(search, errorsOnly);
        endResetModel();
    }
    void filter(const QString& search, bool errorsOnly) {
        beginResetModel();
        rebuild(search, errorsOnly);
        endResetModel();
    }
private:
    void rebuild(const QString& search, bool errorsOnly) {
        visible_.clear();
        for (int i = 0; i < static_cast<int>(lines_.size()); ++i) {
            const auto& line = lines_[static_cast<size_t>(i)];
            if ((!errorsOnly || line.errorLooking) &&
                (search.isEmpty() || line.text.contains(search, Qt::CaseInsensitive)))
                visible_.push_back(i);
        }
    }
    std::vector<RetainedLogLine> lines_;
    std::vector<int> visible_;
    quint64 generation_ = 0;
};

LogViewModel::LogViewModel(QString projectId, QString instanceId,
                           ProjectSessionRegistry& registry, QObject* parent)
    : QObject(parent), projectId_(std::move(projectId)), instanceId_(std::move(instanceId)),
      registry_(registry), model_(new Model(this)) {
    connect(&registry_, &ProjectSessionRegistry::logBufferChanged, this,
            [this](const QString& project, const QString& instance,
                   const std::vector<RetainedLogLine>& lines, quint64 generation) {
        if (project == projectId_ && instance == instanceId_)
            model_->replace(lines, generation, searchText_, errorsOnly_);
    }, Qt::DirectConnection);
    const auto snapshot = registry_.logSnapshot(projectId_, instanceId_);
    model_->replace(snapshot.lines, snapshot.generation, searchText_, errorsOnly_);
}

QAbstractItemModel* LogViewModel::lines() const { return model_; }
QString LogViewModel::searchText() const { return searchText_; }
bool LogViewModel::errorsOnly() const { return errorsOnly_; }
bool LogViewModel::autoScroll() const { return autoScroll_; }
void LogViewModel::clear() { registry_.clearLog(projectId_, instanceId_); }
void LogViewModel::setSearchText(const QString& text) {
    if (searchText_ == text) return;
    searchText_ = text;
    model_->filter(searchText_, errorsOnly_);
    emit searchTextChanged();
}
void LogViewModel::setErrorsOnly(bool enabled) {
    if (errorsOnly_ == enabled) return;
    errorsOnly_ = enabled;
    model_->filter(searchText_, errorsOnly_);
    emit errorsOnlyChanged();
}
void LogViewModel::setAutoScroll(bool enabled) {
    if (autoScroll_ == enabled) return;
    autoScroll_ = enabled;
    emit autoScrollChanged();
}

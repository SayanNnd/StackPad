#include <QGuiApplication>
#include <QDesktopServices>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QVariant>
#include <QStandardPaths>

#include <mutex>
#include <filesystem>

#include "project_list_view_model.hpp"
#include "project_view_model.hpp"
#include "add_project_view_model.hpp"
#include "stackpad/store.hpp"
#include "stackpad/process.hpp"
#include "stackpad/logstore.hpp"
#include "project_session_registry.hpp"

int main(int argc, char* argv[])
{
    QQuickStyle::setStyle("Basic");
    QGuiApplication app(argc, argv);
    stackpad::ProjectStore store;
    std::mutex storeMutex;
    auto backend = stackpad::makeProcessBackend();
    stackpad::LogStore logs(std::filesystem::path(QStandardPaths::writableLocation(
        QStandardPaths::GenericDataLocation).toStdWString()) / L"stackpad" / L"logs");
    ProjectSessionRegistry sessions(store, storeMutex, *backend, logs);
    ProjectListViewModel projectList(store, storeMutex, sessions);
    QObject::connect(&projectList, &ProjectListViewModel::projectDetailChanged,
                     &app, [&projectList] {
        if (auto* viewModel = qobject_cast<ProjectViewModel*>(projectList.projectDetail()))
        {
            QObject::connect(viewModel, &ProjectViewModel::logOpenRequested,
                             viewModel, [viewModel](const QString& path) {
                if (!QDesktopServices::openUrl(QUrl::fromLocalFile(path)))
                    viewModel->reportLogOpenFailure();
            });
            QObject::connect(viewModel, &ProjectViewModel::portOpenRequested,
                             viewModel, [](const QUrl& url) { QDesktopServices::openUrl(url); });
        }
    });
    AddProjectViewModel addProject(store, storeMutex);
    QQmlApplicationEngine engine;
    engine.loadFromModule("StackPad", "Main");
    if (engine.rootObjects().isEmpty())
        return 1;
    engine.rootObjects().first()->setProperty("projectList", QVariant::fromValue(static_cast<QObject*>(&projectList)));
    engine.rootObjects().first()->setProperty("addProject", QVariant::fromValue(static_cast<QObject*>(&addProject)));
    return app.exec();
}

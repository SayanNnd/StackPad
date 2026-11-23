#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QVariant>

#include <mutex>

#include "project_list_view_model.hpp"
#include "add_project_view_model.hpp"
#include "stackpad/store.hpp"

int main(int argc, char* argv[])
{
    QQuickStyle::setStyle("Basic");
    QGuiApplication app(argc, argv);
    stackpad::ProjectStore store;
    std::mutex storeMutex;
    ProjectListViewModel projectList(store, storeMutex);
    AddProjectViewModel addProject(store, storeMutex);
    QQmlApplicationEngine engine;
    engine.loadFromModule("StackPad", "Main");
    if (engine.rootObjects().isEmpty())
        return 1;
    engine.rootObjects().first()->setProperty("projectList", QVariant::fromValue(static_cast<QObject*>(&projectList)));
    engine.rootObjects().first()->setProperty("addProject", QVariant::fromValue(static_cast<QObject*>(&addProject)));
    return app.exec();
}

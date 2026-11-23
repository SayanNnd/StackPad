#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QVariant>

#include "project_list_view_model.hpp"
#include "stackpad/store.hpp"

int main(int argc, char* argv[])
{
    QQuickStyle::setStyle("Basic");
    QGuiApplication app(argc, argv);
    stackpad::ProjectStore store;
    ProjectListViewModel projectList(store);
    QQmlApplicationEngine engine;
    engine.loadFromModule("StackPad", "Main");
    if (engine.rootObjects().isEmpty())
        return 1;
    engine.rootObjects().first()->setProperty("projectList", QVariant::fromValue(static_cast<QObject*>(&projectList)));
    return app.exec();
}

#include "../viewmodels/log_view_model.hpp"
#include "../viewmodels/project_session_registry.hpp"

#include "stackpad/logstore.hpp"
#include "stackpad/process.hpp"
#include "stackpad/store.hpp"

#include <QAbstractItemModel>
#include <QGuiApplication>
#include <QQmlComponent>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickWindow>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QtTest>
#include <cmath>
#include <filesystem>
#include <map>
#include <memory>
#include <mutex>
#include <string>
#include <utility>

namespace {
class TestRun final : public stackpad::ProcessHandle {
public:
    TestRun(std::string idValue, stackpad::ProcessCallbacks callbacksValue)
        : id(std::move(idValue)), callbacks(std::move(callbacksValue)) {}
    std::string id;
    stackpad::ProcessCallbacks callbacks;
};

class TestBackend final : public stackpad::ProcessBackend {
public:
    std::expected<std::unique_ptr<stackpad::ProcessHandle>, std::error_code>
    start(const stackpad::Instance& instance, stackpad::ProcessCallbacks callbacks) override {
        auto run = std::make_unique<TestRun>(instance.id, std::move(callbacks));
        {
            std::lock_guard lock(mutex);
            callbacksById[instance.id] = run->callbacks;
        }
        return std::unique_ptr<stackpad::ProcessHandle>(std::move(run));
    }

    std::expected<void, std::error_code> stop(const stackpad::ProcessHandle&) override {
        return {};
    }
    std::expected<void, std::error_code> stopAll() override { return {}; }
    std::expected<stackpad::ProcessMetrics, std::error_code>
    sampleMetrics(const stackpad::ProcessHandle&) override {
        return stackpad::ProcessMetrics{0, 0};
    }

    void emitLine(const std::string& id, std::string text) {
        stackpad::ProcessCallbacks callbacks;
        {
            std::lock_guard lock(mutex);
            callbacks = callbacksById.at(id);
        }
        callbacks.onLine(id, {stackpad::OutputStream::Stdout, std::move(text)});
    }

    bool hasCallbacks(const std::string& id) {
        std::lock_guard lock(mutex);
        return callbacksById.contains(id);
    }

private:
    std::mutex mutex;
    std::map<std::string, stackpad::ProcessCallbacks> callbacksById;
};
}

class LogsPanelResetTest final : public QObject {
    Q_OBJECT

private slots:
    void pausedScrollPositionSurvivesProductionModelReset() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto rootPath = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(rootPath / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));

        stackpad::Project project;
        project.id = "reset-test";
        project.name = "Reset test";
        project.root = rootPath;
        stackpad::Instance instance;
        instance.id = "reset-test-instance";
        instance.name = "web";
        instance.workingDir = rootPath;
        instance.stack = stackpad::DetectedStack::Vite;
        instance.command.executable = L"node";
        instance.command.args = {"server.js"};
        project.instances.push_back(std::move(instance));
        QVERIFY(store.add(project));

        stackpad::LogStore logs(rootPath / L"logs");
        TestBackend backend;
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        registry.requestAction(QStringLiteral("reset-test"), QStringLiteral("start"),
                               QStringLiteral("reset-test-instance"));

        LogViewModel logViewModel(QStringLiteral("reset-test"),
                                  QStringLiteral("reset-test-instance"), registry);
        auto* lines = logViewModel.lines();
        QVERIFY(lines);
        QTRY_VERIFY_WITH_TIMEOUT(backend.hasCallbacks("reset-test-instance"), 5000);

        QQmlEngine engine;
        engine.addImportPath(QStringLiteral(STACKPAD_QML_IMPORT_DIR));
        QQuickWindow window;
        window.resize(900, 600);
        QQmlComponent component(&engine, QUrl::fromLocalFile(
            QStringLiteral(STACKPAD_QML_FILE)));
        QTRY_VERIFY_WITH_TIMEOUT(component.status() != QQmlComponent::Loading, 5000);
        QVERIFY2(component.status() == QQmlComponent::Ready,
                 qPrintable(component.errorString()));
        std::unique_ptr<QObject> panel(component.create());
        QVERIFY2(panel, qPrintable(component.errorString()));
        QVERIFY(panel->setProperty("logViewModel",
                                   QVariant::fromValue(static_cast<QObject*>(&logViewModel))));

        auto* panelItem = qobject_cast<QQuickItem*>(panel.get());
        QVERIFY(panelItem);
        panel->setParent(window.contentItem());
        panelItem->setParentItem(window.contentItem());
        panelItem->setSize(QSizeF(900, 600));
        window.show();
        QVERIFY(QTest::qWaitForWindowExposed(&window));

        auto* list = panel->findChild<QObject*>(QStringLiteral("logList"));
        QVERIFY(list);
        for (int i = 0; i < 80; ++i)
            backend.emitLine("reset-test-instance", "ERROR test line " + std::to_string(i));
        QTRY_COMPARE_WITH_TIMEOUT(lines->rowCount(), 80, 5000);
        QTRY_VERIFY_WITH_TIMEOUT(list->property("contentHeight").toReal() >
                                     list->property("height").toReal(),
                                 5000);

        logViewModel.setAutoScroll(false);
        const qreal maxOffset = list->property("contentHeight").toReal() -
                                list->property("height").toReal();
        QVERIFY(maxOffset > 0);
        const qreal targetOffset = maxOffset * 0.45;
        QVERIFY(list->setProperty("contentY", targetOffset));
        QTRY_VERIFY_WITH_TIMEOUT(
            std::abs(list->property("contentY").toReal() - targetOffset) <= 1.0, 3000);
        QVERIFY(list->property("contentY").toReal() < maxOffset - 2.0);
        const qreal savedOffset = list->property("contentY").toReal();

        QSignalSpy resetSpy(lines, &QAbstractItemModel::modelReset);
        QVERIFY(resetSpy.isValid());
        logViewModel.setErrorsOnly(true);
        QTRY_COMPARE_WITH_TIMEOUT(resetSpy.size(), 1, 3000);
        QCOMPARE(lines->rowCount(), 80);
        QTRY_VERIFY_WITH_TIMEOUT(
            std::abs(list->property("contentY").toReal() - savedOffset) <= 2.0, 3000);
        QVERIFY(list->property("contentY").toReal() <
                list->property("contentHeight").toReal() -
                    list->property("height").toReal() - 2.0);

        logViewModel.setErrorsOnly(false);
        QTRY_COMPARE_WITH_TIMEOUT(resetSpy.size(), 2, 3000);
        QCOMPARE(lines->rowCount(), 80);
        QTRY_VERIFY_WITH_TIMEOUT(
            std::abs(list->property("contentY").toReal() - savedOffset) <= 2.0, 3000);
        QVERIFY(list->property("contentY").toReal() <
                list->property("contentHeight").toReal() -
                    list->property("height").toReal() - 2.0);

        window.close();
    }
};

int main(int argc, char** argv) {
    QGuiApplication app(argc, argv);
    LogsPanelResetTest test;
    return QTest::qExec(&test, argc, argv);
}

#include "tst_logs_panel_reset.moc"

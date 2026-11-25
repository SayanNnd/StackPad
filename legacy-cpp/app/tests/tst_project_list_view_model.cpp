#include <QtTest>

#include "../viewmodels/project_list_view_model.hpp"
#if __has_include("../viewmodels/project_view_model.hpp") && \
    __has_include("../viewmodels/project_session_registry.hpp")
#include "../viewmodels/project_view_model.hpp"
#include "../viewmodels/project_session_registry.hpp"
#define STACKPAD_HAS_PROJECT_DETAIL 1
#else
#define STACKPAD_HAS_PROJECT_DETAIL 0
#endif
#if __has_include("../viewmodels/log_view_model.hpp")
#include "../viewmodels/log_view_model.hpp"
#define STACKPAD_HAS_LOG_VIEW_MODEL 1
#else
#define STACKPAD_HAS_LOG_VIEW_MODEL 0
#endif

#include "stackpad/store.hpp"
#include "stackpad/logstore.hpp"
#include "stackpad/process.hpp"

#include <QAbstractItemModel>
#include <QMetaProperty>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QUrl>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <set>
#include <utility>

#if STACKPAD_HAS_PROJECT_DETAIL
namespace {
class TestRun final : public stackpad::ProcessHandle {
public:
    TestRun(std::string value, stackpad::ProcessCallbacks callbacksValue)
        : instanceId(std::move(value)), callbacks(std::move(callbacksValue)) {}
    std::string instanceId;
    stackpad::ProcessCallbacks callbacks;
    bool active = true;
};

class TestBackend final : public stackpad::ProcessBackend {
public:
    explicit TestBackend(std::string logUrlValue = "http://localhost:43127",
                         std::map<std::string, std::string> instanceLinesValue = {},
                         std::set<std::string> firstLaunchUrlOnlyValue = {})
        : logUrl(std::move(logUrlValue)), instanceLines(std::move(instanceLinesValue)),
          firstLaunchUrlOnly(std::move(firstLaunchUrlOnlyValue)) {}

    std::expected<std::unique_ptr<stackpad::ProcessHandle>, std::error_code>
    start(const stackpad::Instance& instance, stackpad::ProcessCallbacks callbacks) override {
        auto run = std::make_unique<TestRun>(instance.id, std::move(callbacks));
        auto* token = run.get();
        std::string line;
        {
            std::lock_guard lock(mutex);
            const int launch = ++starts[instance.id];
            callbacksByInstance[instance.id] = token->callbacks;
            const auto customLine = instanceLines.find(instance.id);
            line = customLine == instanceLines.end() ? logUrl : customLine->second;
            if (firstLaunchUrlOnly.contains(instance.id) && launch > 1)
                line = "ready";
        }
        if (!line.empty())
            token->callbacks.onLine(instance.id, {stackpad::OutputStream::Stdout, line});
        return std::unique_ptr<stackpad::ProcessHandle>(std::move(run));
    }

    std::expected<void, std::error_code> stop(const stackpad::ProcessHandle& handle) override {
        auto& run = const_cast<TestRun&>(static_cast<const TestRun&>(handle));
        if (run.active) {
            run.active = false;
            run.callbacks.onExit(run.instanceId, {0, false, stackpad::ProcessExitCause::RequestedStop});
        }
        return {};
    }

    std::expected<void, std::error_code> stopAll() override {
        return {};
    }

    std::expected<stackpad::ProcessMetrics, std::error_code>
    sampleMetrics(const stackpad::ProcessHandle&) override {
        return stackpad::ProcessMetrics{12.5, 4096};
    }

    int startCount(const std::string& id) {
        std::lock_guard lock(mutex);
        const auto it = starts.find(id);
        return it == starts.end() ? 0 : it->second;
    }

    void emitLine(const std::string& id, std::string text,
                  stackpad::OutputStream stream = stackpad::OutputStream::Stdout) {
        stackpad::ProcessCallbacks callbacks;
        {
            std::lock_guard lock(mutex);
            callbacks = callbacksByInstance.at(id);
        }
        callbacks.onLine(id, {stream, std::move(text)});
    }

    const std::string logUrl;
    const std::map<std::string, std::string> instanceLines;
    const std::set<std::string> firstLaunchUrlOnly;
    std::mutex mutex;
    std::map<std::string, int> starts;
    std::map<std::string, stackpad::ProcessCallbacks> callbacksByInstance;
};
}
#endif

class ProjectListViewModelTest : public QObject {
    Q_OBJECT

private:
    static stackpad::Project makeProject(const QString& id, const QString& name,
                                         const std::filesystem::path& root, const QString& instanceName) {
        stackpad::Project project;
        project.id = id.toStdString();
        project.name = name.toStdString();
        project.root = root;
        if (!instanceName.isEmpty()) {
            stackpad::Instance instance;
            instance.id = (id + "-instance").toStdString();
            instance.name = instanceName.toStdString();
            instance.workingDir = project.root;
            instance.stack = stackpad::DetectedStack::Vite;
            instance.command.executable = L"node";
            instance.command.args = {"server.js"};
            project.instances.push_back(std::move(instance));
        }
        return project;
    }

    static QVariant value(QAbstractItemModel* model, int row, const char* role) {
        const int roleId = model->roleNames().key(role);
        return model->data(model->index(row, 0), roleId);
    }

private slots:
#if STACKPAD_HAS_PROJECT_DETAIL
    void reportLogOpenFailureUsesGenericErrorText() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        QVERIFY(store.add(makeProject("open-failure", "Open failure", root, "web")));
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend;
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        ProjectViewModel vm(QStringLiteral("open-failure"), registry);

        QVERIFY(QMetaObject::invokeMethod(&vm, "reportLogOpenFailure"));
        const auto errorText = vm.property("errorText").toString();
        QCOMPARE(errorText, QStringLiteral("Could not open the instance log."));
    }

    void logViewModelRetainsScopedTailFiltersAndClearsOnlyMemory() {
#if STACKPAD_HAS_LOG_VIEW_MODEL
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        auto first = makeProject("log-first", "First", root, "one");
        auto sibling = first.instances.front();
        sibling.id = "log-first-sibling";
        sibling.name = "sibling";
        first.instances.push_back(sibling);
        auto second = makeProject("log-second", "Second", root, "two");
        QVERIFY(store.add(first));
        QVERIFY(store.add(second));
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend("ready");
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        QString savedLog;
        connect(&registry, &ProjectSessionRegistry::logPathReady, &registry,
                [&](const QString& projectId, const QString& instanceId, const QString& path,
                    const QString& error) {
                    if (projectId == QStringLiteral("log-first") &&
                        instanceId == QStringLiteral("log-first-instance") && error.isEmpty())
                        savedLog = path;
                });

        const auto start = [&](const char* projectId, const char* instanceId) {
            registry.requestAction(QString::fromUtf8(projectId), QStringLiteral("start"),
                                   QString::fromUtf8(instanceId));
        };
        start("log-first", "log-first-instance");
        start("log-first", "log-first-sibling");
        start("log-second", "log-second-instance");
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("log-first-instance"), 1, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("log-first-sibling"), 1, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("log-second-instance"), 1, 5000);
        registry.requestLogPath(QStringLiteral("log-first"), QStringLiteral("log-first-instance"));
        QTRY_VERIFY_WITH_TIMEOUT(!savedLog.isEmpty(), 5000);

        {
            LogViewModel navigatedAway(QStringLiteral("log-first"),
                                       QStringLiteral("log-first-instance"), registry);
            auto* navigatedLines = navigatedAway.property("lines").value<QAbstractItemModel*>();
            QVERIFY(navigatedLines);
            QTRY_VERIFY_WITH_TIMEOUT(navigatedLines->rowCount() > 0, 5000);
        }
        LogViewModel firstView(QStringLiteral("log-first"), QStringLiteral("log-first-instance"),
                               registry);
        LogViewModel secondView(QStringLiteral("log-first"), QStringLiteral("log-first-instance"),
                                registry);
        LogViewModel siblingView(QStringLiteral("log-first"), QStringLiteral("log-first-sibling"),
                                  registry);
        LogViewModel otherView(QStringLiteral("log-second"), QStringLiteral("log-second-instance"),
                               registry);
        auto* firstLines = firstView.property("lines").value<QAbstractItemModel*>();
        auto* secondLines = secondView.property("lines").value<QAbstractItemModel*>();
        auto* siblingLines = siblingView.property("lines").value<QAbstractItemModel*>();
        auto* otherLines = otherView.property("lines").value<QAbstractItemModel*>();
        QVERIFY(firstLines);
        QVERIFY(secondLines);
        QVERIFY(siblingLines);
        QVERIFY(otherLines);
        QTRY_VERIFY_WITH_TIMEOUT(firstLines->rowCount() > 0, 5000);

        backend.emitLine("log-first-instance", "ordinary output");
        backend.emitLine("log-first-instance", "ERROR: broken");
        backend.emitLine("log-first-sibling", "sibling only");
        backend.emitLine("log-second-instance", "other project only");
        QTRY_COMPARE_WITH_TIMEOUT(firstLines->rowCount(), 3, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(siblingLines->rowCount(), 2, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(otherLines->rowCount(), 2, 5000);
        QCOMPARE(secondLines->rowCount(), 3);
        const int textRole = firstLines->roleNames().key("text");
        QCOMPARE(firstLines->data(firstLines->index(0, 0), textRole).toString(),
                 QStringLiteral("ready"));
        QCOMPARE(firstLines->data(firstLines->index(1, 0), textRole).toString(),
                 QStringLiteral("ordinary output"));
        QCOMPARE(firstLines->data(firstLines->index(2, 0), textRole).toString(),
                 QStringLiteral("ERROR: broken"));
        firstView.setSearchText(QStringLiteral("eRrOr"));
        QCOMPARE(firstLines->rowCount(), 1);
        firstView.setErrorsOnly(true);
        QCOMPARE(firstLines->rowCount(), 1);
        QCOMPARE(firstLines->data(firstLines->index(0, 0),
                                  firstLines->roleNames().key("errorLooking")).toBool(), true);
        secondView.setSearchText(QStringLiteral("ordinary"));
        QCOMPARE(secondLines->rowCount(), 1);
        QCOMPARE(otherLines->rowCount(), 2);
        QVERIFY(firstView.property("autoScroll").toBool());
        firstView.setAutoScroll(false);
        QVERIFY(!firstView.property("autoScroll").toBool());
        QVERIFY(secondView.property("autoScroll").toBool());

        // More than the line bound; retain the newest tail on a newly opened observer.
        firstView.setSearchText({});
        firstView.setErrorsOnly(false);
        for (int i = 0; i < 2050; ++i)
            backend.emitLine("log-first-instance", "tail-" + std::to_string(i));
        QTRY_VERIFY_WITH_TIMEOUT(
            firstLines->rowCount() > 0 &&
                firstLines->data(firstLines->index(firstLines->rowCount() - 1, 0), textRole)
                        .toString() == QStringLiteral("tail-2049"),
            10000);
        LogViewModel reopened(QStringLiteral("log-first"), QStringLiteral("log-first-instance"),
                              registry);
        auto* reopenedLines = reopened.property("lines").value<QAbstractItemModel*>();
        QVERIFY(reopenedLines);
        const int reopenedTextRole = reopenedLines->roleNames().key("text");
        QTRY_VERIFY_WITH_TIMEOUT(
            reopenedLines->rowCount() > 0 &&
                reopenedLines->data(reopenedLines->index(reopenedLines->rowCount() - 1, 0),
                                    reopenedTextRole).toString() == QStringLiteral("tail-2049"),
            5000);
        QCOMPARE(reopenedLines->rowCount(), 2000);
        QCOMPARE(reopenedLines->data(reopenedLines->index(0, 0),
                                     reopenedTextRole).toString(),
                 QStringLiteral("tail-50"));
        QCOMPARE(reopenedLines->data(reopenedLines->index(1999, 0),
                                     reopenedTextRole).toString(),
                 QStringLiteral("tail-2049"));

        // Byte cap is independent of row cap; oldest oversized data must not grow memory unbounded.
        backend.emitLine("log-first-instance", std::string(2 * 1024 * 1024, 'x'));
        backend.emitLine("log-first-instance", "survives-cap");
        QTRY_VERIFY_WITH_TIMEOUT(
            reopenedLines->rowCount() > 0 &&
                reopenedLines->data(reopenedLines->index(reopenedLines->rowCount() - 1, 0),
                                    reopenedTextRole).toString() == QStringLiteral("survives-cap"),
            10000);
        QVERIFY(reopenedLines->rowCount() <= 2000);
        qsizetype retainedBytes = 0;
        for (int row = 0; row < reopenedLines->rowCount(); ++row)
            retainedBytes += reopenedLines->data(reopenedLines->index(row, 0), reopenedTextRole)
                                 .toString().toUtf8().size();
        QVERIFY(retainedBytes <= 2 * 1024 * 1024);

        std::ifstream savedFile(savedLog.toStdWString(), std::ios::binary);
        QVERIFY(savedFile.good());
        const std::string savedBytes((std::istreambuf_iterator<char>(savedFile)),
                                     std::istreambuf_iterator<char>());
        savedFile.close();
        QVERIFY(!savedBytes.empty());
        firstView.clear();
        QTRY_COMPARE_WITH_TIMEOUT(firstLines->rowCount(), 0, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(secondLines->rowCount(), 0, 5000);
        QCOMPARE(siblingLines->rowCount(), 2);
        QCOMPARE(otherLines->rowCount(), 2);
        std::ifstream savedFileAfterClear(savedLog.toStdWString(), std::ios::binary);
        const std::string savedBytesAfterClear((std::istreambuf_iterator<char>(savedFileAfterClear)),
                                               std::istreambuf_iterator<char>());
        QCOMPARE(savedBytesAfterClear, savedBytes);
        backend.emitLine("log-first-instance", "after clear");
        firstView.setSearchText({});
        firstView.setErrorsOnly(false);
        secondView.setSearchText({});
        QTRY_VERIFY_WITH_TIMEOUT(
            firstLines->rowCount() == 1 && secondLines->rowCount() == 1 &&
                firstLines->data(firstLines->index(0, 0), textRole).toString() ==
                    QStringLiteral("after clear") &&
                secondLines->data(secondLines->index(0, 0), textRole).toString() ==
                    QStringLiteral("after clear"),
            5000);
        QCOMPARE(firstLines->data(firstLines->index(0, 0),
                                  firstLines->roleNames().key("text")).toString(),
                 QStringLiteral("after clear"));
#else
        QFAIL("LogViewModel is missing: Phase 12.3 behavior is not implemented");
#endif
    }

    void logViewModelCoalescesGuiUpdatesDuringSynchronousBurst() {
#if STACKPAD_HAS_LOG_VIEW_MODEL
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        QVERIFY(store.add(makeProject("log-burst", "Burst", root, "web")));
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend("ready");
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        registry.requestAction(QStringLiteral("log-burst"), QStringLiteral("start"),
                               QStringLiteral("log-burst-instance"));
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("log-burst-instance"), 1, 5000);

        LogViewModel vm(QStringLiteral("log-burst"), QStringLiteral("log-burst-instance"),
                        registry);
        auto* model = vm.property("lines").value<QAbstractItemModel*>();
        QVERIFY(model);
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 1, 5000);

        QSignalSpy resetSpy(model, &QAbstractItemModel::modelReset);
        QSignalSpy insertedSpy(model, &QAbstractItemModel::rowsInserted);
        QSignalSpy removedSpy(model, &QAbstractItemModel::rowsRemoved);
        QSignalSpy changedSpy(model, &QAbstractItemModel::dataChanged);
        constexpr int burstSize = 7000;
        for (int i = 0; i < burstSize; ++i)
            backend.emitLine("log-burst-instance", "stress-" + std::to_string(i));

        const int textRole = model->roleNames().key("text");
        QTRY_VERIFY_WITH_TIMEOUT(
            model->rowCount() > 0 &&
                model->data(model->index(model->rowCount() - 1, 0), textRole).toString() ==
                    QStringLiteral("stress-6999"),
            15000);
        QCOMPARE(model->rowCount(), 2000);
        QCOMPARE(model->data(model->index(0, 0), textRole).toString(),
                 QStringLiteral("stress-5000"));
        QCOMPARE(model->data(model->index(1999, 0), textRole).toString(),
                 QStringLiteral("stress-6999"));

        const int guiUpdates = resetSpy.size() + insertedSpy.size() + removedSpy.size() +
                               changedSpy.size();
        QVERIFY2(guiUpdates <= 875,
                 qPrintable(QStringLiteral("7000 log lines caused %1 GUI model updates")
                                .arg(guiUpdates)));
#else
        QFAIL("LogViewModel is missing: Phase 12.3 behavior is not implemented");
#endif
    }

    void projectQuickActionsAggregateAllRunsAndGuardActiveRemoval() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        QVERIFY(store.add(makeProject("quick-a", "Quick A", root, "a")));
        QVERIFY(store.add(makeProject("quick-b", "Quick B", root, "b")));
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend;
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        ProjectListViewModel vm(store, storeMutex, registry);
        auto* model = vm.projects();
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 2, 5000);

        QVERIFY2(QMetaObject::invokeMethod(&vm, "runProject",
                    Q_ARG(QString, QStringLiteral("quick-a"))),
                 "runProject(QString) invokable is missing");
        QVERIFY2(QMetaObject::invokeMethod(&vm, "runProject",
                    Q_ARG(QString, QStringLiteral("quick-b"))),
                 "runProject(QString) invokable is missing");
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("quick-a-instance"), 1, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("quick-b-instance"), 1, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "status").toString(),
                                  QStringLiteral("running"), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 1, "status").toString(),
                                  QStringLiteral("running"), 5000);

        vm.setSearchText(QStringLiteral("Quick A"));
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 1, 5000);
        QCOMPARE(value(model, 0, "projectId").toString(), QStringLiteral("quick-a"));
        QTRY_COMPARE_WITH_TIMEOUT(vm.property("runningCount").toInt(), 2, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(vm.property("cpuPercent").toDouble(), 25.0, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(vm.property("memoryBytes").toULongLong(),
                                  qulonglong{8192}, 5000);

        QVERIFY(QMetaObject::invokeMethod(&vm, "removeProject",
                    Q_ARG(QString, QStringLiteral("quick-a"))));
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 1, 5000);
        QCOMPARE(value(model, 0, "status").toString(), QStringLiteral("running"));
        auto saved = store.list();
        QVERIFY(saved);
        QCOMPARE(saved->size(), size_t{2});

        QVERIFY(QMetaObject::invokeMethod(&vm, "stopProject",
                    Q_ARG(QString, QStringLiteral("quick-a"))));
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "status").toString(),
                                  QStringLiteral("stopped"), 5000);
        vm.setSearchText({});
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 2, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 1, "status").toString(),
                                  QStringLiteral("running"), 5000);
        QVERIFY(QMetaObject::invokeMethod(&vm, "removeProject",
                    Q_ARG(QString, QStringLiteral("quick-a"))));
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 1, 5000);
        saved = store.list();
        QVERIFY(saved);
        QCOMPARE(saved->size(), size_t{1});
        QVERIFY(QMetaObject::invokeMethod(&vm, "stopProject",
                    Q_ARG(QString, QStringLiteral("quick-b"))));
    }

    void projectDetailActionsAndRowsReflectItsSession() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        auto project = makeProject("detail", "Detail", root, "web");
        QVERIFY(store.add(project));
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend;
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        ProjectViewModel vm(QStringLiteral("detail"), registry);
        auto* model = vm.property("instances").value<QAbstractItemModel*>();
        QVERIFY(model);
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 1, 5000);
        QCOMPARE(value(model, 0, "instanceId").toString(), QStringLiteral("detail-instance"));
        QCOMPARE(value(model, 0, "state").toString(), QStringLiteral("idle"));
        QVERIFY(!value(model, 0, "browserUrl").isValid());
        QVERIFY(!vm.property("cpuPercent").isValid());
        QVERIFY(!vm.property("memoryBytes").isValid());

        QVERIFY(QMetaObject::invokeMethod(&vm, "startInstance",
                                          Q_ARG(QString, QStringLiteral("detail-instance"))));
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "state").toString(), QStringLiteral("running"), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "browserUrl").toString(),
                                  QStringLiteral("http://localhost:43127"), 5000);
        QTRY_VERIFY_WITH_TIMEOUT(value(model, 0, "cpuPercent").isValid(), 5000);
        QCOMPARE(value(model, 0, "cpuPercent").toDouble(), 12.5);
        QCOMPARE(value(model, 0, "memoryBytes").toULongLong(), qulonglong{4096});
        QCOMPARE(vm.property("cpuPercent").toDouble(), 12.5);
        QCOMPARE(vm.property("memoryBytes").toULongLong(), qulonglong{4096});

        QVERIFY(QMetaObject::invokeMethod(&vm, "restartInstance",
                                          Q_ARG(QString, QStringLiteral("detail-instance"))));
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("detail-instance"), 2, 5000);
        QTRY_VERIFY_WITH_TIMEOUT(!vm.property("busy").toBool(), 5000);
        QVERIFY(QMetaObject::invokeMethod(&vm, "stopInstance",
                                          Q_ARG(QString, QStringLiteral("detail-instance"))));
        QTRY_VERIFY_WITH_TIMEOUT(!vm.property("busy").toBool(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "state").toString(), QStringLiteral("stopped"), 5000);
        QVERIFY(!value(model, 0, "cpuPercent").isValid());
        QVERIFY(!value(model, 0, "memoryBytes").isValid());
        QVERIFY(!vm.property("cpuPercent").isValid());
        QVERIFY(!vm.property("memoryBytes").isValid());
    }

    void projectCreatesIndependentLogViewersWithoutOwningRuns() {
#if STACKPAD_HAS_LOG_VIEW_MODEL
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        QVERIFY(store.add(makeProject("factory", "Factory", root, "web")));
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend("");
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        ProjectViewModel project(QStringLiteral("factory"), registry);
        QVERIFY(QMetaObject::invokeMethod(&project, "startInstance",
            Q_ARG(QString, QStringLiteral("factory-instance"))));
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("factory-instance"), 1, 5000);

        QObject* firstObject = nullptr;
        QObject* secondObject = nullptr;
        QVERIFY(QMetaObject::invokeMethod(&project, "createLogViewModel",
            Q_RETURN_ARG(QObject*, firstObject),
            Q_ARG(QString, QStringLiteral("factory-instance"))));
        QVERIFY(QMetaObject::invokeMethod(&project, "createLogViewModel",
            Q_RETURN_ARG(QObject*, secondObject),
            Q_ARG(QString, QStringLiteral("factory-instance"))));
        QVERIFY(firstObject);
        QVERIFY(secondObject);
        QVERIFY(firstObject != secondObject);
        QCOMPARE(firstObject->parent(), &project);
        QCOMPARE(secondObject->parent(), &project);
        auto* first = qobject_cast<LogViewModel*>(firstObject);
        auto* second = qobject_cast<LogViewModel*>(secondObject);
        QVERIFY(first);
        QVERIFY(second);
        backend.emitLine("factory-instance", "ordinary output");
        backend.emitLine("factory-instance", "ERROR: broken");
        auto* firstLines = first->property("lines").value<QAbstractItemModel*>();
        auto* secondLines = second->property("lines").value<QAbstractItemModel*>();
        QVERIFY(firstLines);
        QVERIFY(secondLines);
        QTRY_COMPARE_WITH_TIMEOUT(firstLines->rowCount(), 2, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(secondLines->rowCount(), 2, 5000);

        first->setSearchText(QStringLiteral("ERROR"));
        first->setErrorsOnly(true);
        first->setAutoScroll(false);
        second->setSearchText(QStringLiteral("ordinary"));
        QCOMPARE(firstLines->rowCount(), 1);
        QCOMPARE(secondLines->rowCount(), 1);
        QCOMPARE(first->property("searchText").toString(), QStringLiteral("ERROR"));
        QCOMPARE(second->property("searchText").toString(), QStringLiteral("ordinary"));
        QCOMPARE(value(firstLines, 0, "text").toString(), QStringLiteral("ERROR: broken"));
        QCOMPARE(value(secondLines, 0, "text").toString(), QStringLiteral("ordinary output"));
        QCOMPARE(first->property("autoScroll").toBool(), false);
        QCOMPARE(second->property("autoScroll").toBool(), true);

        QObject* invalidObject = reinterpret_cast<QObject*>(quintptr{1});
        QVERIFY(QMetaObject::invokeMethod(&project, "createLogViewModel",
            Q_RETURN_ARG(QObject*, invalidObject), Q_ARG(QString, QStringLiteral("unknown"))));
        QVERIFY(!invalidObject);
        QVERIFY(!project.property("errorText").toString().isEmpty());
        project.setProperty("errorText", QString{});
        invalidObject = reinterpret_cast<QObject*>(quintptr{1});
        QVERIFY(QMetaObject::invokeMethod(&project, "createLogViewModel",
            Q_RETURN_ARG(QObject*, invalidObject), Q_ARG(QString, QString{})));
        QVERIFY(!invalidObject);
        QVERIFY(!project.property("errorText").toString().isEmpty());

        delete firstObject;
        delete secondObject;
        QCOMPARE(backend.startCount("factory-instance"), 1);
        auto* instances = project.property("instances").value<QAbstractItemModel*>();
        QVERIFY(instances);
        QTRY_COMPARE_WITH_TIMEOUT(value(instances, 0, "state").toString(),
                                  QStringLiteral("running"), 5000);
#else
        QFAIL("LogViewModel is missing: Phase 12.3 behavior is not implemented");
#endif
    }

    void projectUptimePersistsAcrossDetailObserversAndEndsWhenAllRunsStop() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        auto project = makeProject("uptime", "Uptime", root, "web");
        auto sibling = project.instances.front();
        sibling.id = "uptime-sibling";
        sibling.name = "sibling";
        project.instances.push_back(sibling);
        QVERIFY(store.add(project));
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend;
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);

        qint64 elapsed = 0;
        {
            ProjectViewModel first(QStringLiteral("uptime"), registry);
            QVERIFY(!first.property("uptimeSeconds").isValid());
            QVERIFY(QMetaObject::invokeMethod(&first, "startInstance",
                Q_ARG(QString, QStringLiteral("uptime-instance"))));
            QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("uptime-instance"), 1, 5000);
            QTRY_VERIFY_WITH_TIMEOUT(!first.property("busy").toBool(), 5000);
            QTRY_VERIFY_WITH_TIMEOUT(first.property("uptimeSeconds").isValid(), 5000);
            QTRY_VERIFY_WITH_TIMEOUT(first.property("uptimeSeconds").toLongLong() > 0, 10000);
            elapsed = first.property("uptimeSeconds").toLongLong();
        }

        ProjectViewModel reopened(QStringLiteral("uptime"), registry);
        QTRY_VERIFY_WITH_TIMEOUT(reopened.property("uptimeSeconds").isValid(), 5000);
        QVERIFY(reopened.property("uptimeSeconds").toLongLong() >= elapsed);
        QVERIFY(QMetaObject::invokeMethod(&reopened, "startInstance",
            Q_ARG(QString, QStringLiteral("uptime-sibling"))));
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("uptime-sibling"), 1, 5000);
        QTRY_VERIFY_WITH_TIMEOUT(!reopened.property("busy").toBool(), 5000);
        const auto beforeFirstStop = reopened.property("uptimeSeconds").toLongLong();
        QVERIFY(QMetaObject::invokeMethod(&reopened, "stopInstance",
            Q_ARG(QString, QStringLiteral("uptime-instance"))));
        QTRY_VERIFY_WITH_TIMEOUT(!reopened.property("busy").toBool(), 5000);
        QVERIFY(reopened.property("uptimeSeconds").isValid());
        QVERIFY(reopened.property("uptimeSeconds").toLongLong() >= beforeFirstStop);
        QVERIFY(QMetaObject::invokeMethod(&reopened, "stopInstance",
            Q_ARG(QString, QStringLiteral("uptime-sibling"))));
        QTRY_VERIFY_WITH_TIMEOUT(!reopened.property("busy").toBool(), 5000);
        QTRY_VERIFY_WITH_TIMEOUT(!reopened.property("uptimeSeconds").isValid(), 5000);
    }

    void openPortPublishesValidManualHttpUrl() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        auto project = makeProject("ports", "Ports", root, "web");
        project.instances.front().manualUrl = "https://localhost:43127";
        QVERIFY(store.add(project));
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend("ready");
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        ProjectViewModel vm(QStringLiteral("ports"), registry);
        const int portSignalIndex = vm.metaObject()->indexOfSignal("portOpenRequested(QUrl)");
        QVERIFY2(portSignalIndex >= 0, "portOpenRequested(QUrl) signal is missing");
        QSignalSpy requested(&vm, vm.metaObject()->method(portSignalIndex));
        QVERIFY(requested.isValid());
        auto* model = vm.property("instances").value<QAbstractItemModel*>();
        QVERIFY(model);
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 1, 5000);
        QVERIFY(QMetaObject::invokeMethod(&vm, "startInstance",
            Q_ARG(QString, QStringLiteral("ports-instance"))));
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("ports-instance"), 1, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "state").toString(),
                                  QStringLiteral("running"), 5000);
        QTRY_VERIFY_WITH_TIMEOUT(!vm.property("busy").toBool(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "browserUrl").toString(),
                                  QStringLiteral("https://localhost:43127"), 5000);
        QCOMPARE(value(model, 0, "port").toInt(), 43127);
        QVERIFY(QMetaObject::invokeMethod(&vm, "openPort",
            Q_ARG(QString, QStringLiteral("ports-instance"))));
        QCOMPARE(requested.size(), 1);
        QCOMPARE(requested.takeFirst().at(0).toUrl(),
                 QUrl(QStringLiteral("https://localhost:43127")));
    }

    void openPortRejectsInvalidUrlsAndExpoOnlySlot() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        auto project = makeProject("ports-invalid", "Invalid ports", root, "first");
        const QStringList invalidUrls{
            QStringLiteral("http://example.com:43127"),
            QStringLiteral("http://localhost"),
            QStringLiteral("http://localhost:0"),
            QStringLiteral("http://user@localhost:43127")
        };
        for (qsizetype i = 0; i < invalidUrls.size(); ++i) {
            auto instance = project.instances.front();
            instance.id = "ports-invalid-" + std::to_string(i);
            instance.name = "invalid-" + std::to_string(i);
            instance.manualUrl = invalidUrls[i].toStdString();
            if (i == 0)
                project.instances.front() = std::move(instance);
            else
                project.instances.push_back(std::move(instance));
        }
        auto expoOnly = project.instances.front();
        expoOnly.id = "ports-expo-only";
        expoOnly.name = "expo-only";
        expoOnly.manualUrl = "exp://localhost:45678";
        project.instances.push_back(std::move(expoOnly));
        QVERIFY(store.add(project));
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend("ready");
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        ProjectViewModel vm(QStringLiteral("ports-invalid"), registry);
        const int portSignalIndex = vm.metaObject()->indexOfSignal("portOpenRequested(QUrl)");
        QVERIFY2(portSignalIndex >= 0, "portOpenRequested(QUrl) signal is missing");
        QSignalSpy requested(&vm, vm.metaObject()->method(portSignalIndex));
        QVERIFY(requested.isValid());
        auto* model = vm.property("instances").value<QAbstractItemModel*>();
        QVERIFY(model);
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(),
                                  static_cast<int>(invalidUrls.size()) + 1, 5000);
        for (qsizetype i = 0; i < invalidUrls.size(); ++i) {
            const QString id = QStringLiteral("ports-invalid-%1").arg(i);
            const int row = static_cast<int>(i);
            QVERIFY(QMetaObject::invokeMethod(&vm, "startInstance",
                Q_ARG(QString, id)));
            QTRY_COMPARE_WITH_TIMEOUT(backend.startCount(id.toStdString()), 1, 5000);
            QTRY_COMPARE_WITH_TIMEOUT(value(model, row, "state").toString(),
                                      QStringLiteral("running"), 5000);
            QTRY_VERIFY_WITH_TIMEOUT(!vm.property("busy").toBool(), 5000);
            QCOMPARE(value(model, row, "instanceId").toString(), id);
            QVERIFY(!value(model, row, "port").isValid());
            QVERIFY(QMetaObject::invokeMethod(&vm, "openPort", Q_ARG(QString, id)));
            QCOMPARE(requested.size(), 0);
            QTRY_VERIFY_WITH_TIMEOUT(!vm.property("busy").toBool(), 5000);
        }

        const QString expoId = QStringLiteral("ports-expo-only");
        const int expoRow = static_cast<int>(invalidUrls.size());
        QVERIFY(QMetaObject::invokeMethod(&vm, "startInstance", Q_ARG(QString, expoId)));
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount(expoId.toStdString()), 1, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, expoRow, "state").toString(),
                                  QStringLiteral("running"), 5000);
        QTRY_VERIFY_WITH_TIMEOUT(!vm.property("busy").toBool(), 5000);
        QVERIFY(!value(model, expoRow, "browserUrl").isValid());
        QVERIFY(!value(model, expoRow, "port").isValid());
        QVERIFY(QMetaObject::invokeMethod(&vm, "openPort", Q_ARG(QString, expoId)));
        QCOMPARE(requested.size(), 0);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, expoRow, "expoUrl").toString(),
                                  QStringLiteral("exp://localhost:45678"), 5000);
    }

    void restartClearsPreviousPortForReopenedDetailObserver() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        QVERIFY(store.add(makeProject("stale-port", "Stale port", root, "web")));
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend("http://localhost:43127", {}, {"stale-port-instance"});
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        {
            ProjectViewModel vm(QStringLiteral("stale-port"), registry);
            auto* model = vm.property("instances").value<QAbstractItemModel*>();
            QVERIFY(model);
            QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 1, 5000);
            QVERIFY(QMetaObject::invokeMethod(&vm, "startInstance",
                Q_ARG(QString, QStringLiteral("stale-port-instance"))));
            QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("stale-port-instance"), 1, 5000);
            QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "port").toInt(), 43127, 5000);
            QVERIFY(QMetaObject::invokeMethod(&vm, "restartInstance",
                Q_ARG(QString, QStringLiteral("stale-port-instance"))));
            QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("stale-port-instance"), 2, 5000);
            QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "state").toString(),
                                      QStringLiteral("running"), 5000);
            QTRY_VERIFY_WITH_TIMEOUT(!vm.property("busy").toBool(), 5000);
        }

        ProjectViewModel reopened(QStringLiteral("stale-port"), registry);
        auto* model = reopened.property("instances").value<QAbstractItemModel*>();
        QVERIFY(model);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "state").toString(),
                                  QStringLiteral("running"), 5000);
        QTRY_VERIFY_WITH_TIMEOUT(!reopened.property("busy").toBool(), 5000);
        QVERIFY(!value(model, 0, "port").isValid());
        QVERIFY(!value(model, 0, "browserUrl").isValid());
        const int portSignalIndex = reopened.metaObject()->indexOfSignal("portOpenRequested(QUrl)");
        QVERIFY(portSignalIndex >= 0);
        QSignalSpy requested(&reopened, reopened.metaObject()->method(portSignalIndex));
        QVERIFY(requested.isValid());
        QVERIFY(QMetaObject::invokeMethod(&reopened, "openPort",
            Q_ARG(QString, QStringLiteral("stale-port-instance"))));
        QCOMPARE(requested.size(), 0);
        QVERIFY(QMetaObject::invokeMethod(&reopened, "stopInstance",
            Q_ARG(QString, QStringLiteral("stale-port-instance"))));
        QTRY_VERIFY_WITH_TIMEOUT(!reopened.property("busy").toBool(), 5000);
    }

    void detailObserversDoNotOwnRunsAndProjectsRemainIndependent() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        auto first = makeProject("first", "First", root, "one");
        auto firstSecond = first.instances.front();
        firstSecond.id = "first-second-instance";
        firstSecond.name = "one-more";
        first.instances.push_back(firstSecond);
        QVERIFY(store.add(first));
        QVERIFY(store.add(makeProject("second", "Second", root, "two")));
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend;
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        {
            ProjectViewModel detail(QStringLiteral("first"), registry);
            QVERIFY(QMetaObject::invokeMethod(&detail, "runAll"));
            QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("first-instance"), 1, 5000);
            QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("first-second-instance"), 1, 5000);
        }
        {
            ProjectViewModel reopened(QStringLiteral("first"), registry);
            auto* model = reopened.property("instances").value<QAbstractItemModel*>();
            QVERIFY(model);
            QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 2, 5000);
            QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "state").toString(), QStringLiteral("running"), 5000);
            QTRY_COMPARE_WITH_TIMEOUT(value(model, 1, "state").toString(), QStringLiteral("running"), 5000);
            ProjectViewModel other(QStringLiteral("second"), registry);
            QVERIFY(QMetaObject::invokeMethod(&other, "startInstance",
                Q_ARG(QString, QStringLiteral("second-instance"))));
            QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("second-instance"), 1, 5000);
            QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "state").toString(), QStringLiteral("running"), 5000);
            QVERIFY(QMetaObject::invokeMethod(&reopened, "stopAll"));
            QTRY_VERIFY_WITH_TIMEOUT(!reopened.property("busy").toBool(), 5000);
            QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "state").toString(), QStringLiteral("stopped"), 5000);
            QTRY_COMPARE_WITH_TIMEOUT(value(model, 1, "state").toString(), QStringLiteral("stopped"), 5000);
            auto* otherModel = other.property("instances").value<QAbstractItemModel*>();
            QTRY_COMPARE_WITH_TIMEOUT(value(otherModel, 0, "state").toString(), QStringLiteral("running"), 5000);
        }
        ProjectViewModel finalView(QStringLiteral("first"), registry);
        auto* model = finalView.property("instances").value<QAbstractItemModel*>();
        QVERIFY(model);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 0, "state").toString(), QStringLiteral("stopped"), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(value(model, 1, "state").toString(), QStringLiteral("stopped"), 5000);
        ProjectViewModel secondView(QStringLiteral("second"), registry);
        auto* secondModel = secondView.property("instances").value<QAbstractItemModel*>();
        QVERIFY(secondModel);
        QTRY_COMPARE_WITH_TIMEOUT(secondModel->rowCount(), 1, 5000);
        QTRY_COMPARE_WITH_TIMEOUT(value(secondModel, 0, "state").toString(), QStringLiteral("running"), 5000);
        QCOMPARE(backend.startCount("first-instance"), 1);
        QCOMPARE(backend.startCount("first-second-instance"), 1);
        QCOMPARE(backend.startCount("second-instance"), 1);
    }

    void lockedVaultBlocksOnlyInstancesWithSavedOverrides() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        auto project = makeProject("locked", "Locked", root, "plain");
        QVERIFY(store.add(project));
        auto withOverride = makeProject("override-project", "Override", root, "override");
        withOverride.instances.front().environment["TEST_ONLY"] = "never-output";
        QVERIFY(store.add(withOverride));
        store.lock();
        stackpad::LogStore logs(root / L"logs");
        TestBackend backend;
        std::mutex storeMutex;
        ProjectSessionRegistry registry(store, storeMutex, backend, logs);
        ProjectViewModel plain(QStringLiteral("locked"), registry);
        QVERIFY(QMetaObject::invokeMethod(&plain, "startInstance",
            Q_ARG(QString, QStringLiteral("locked-instance"))));
        QTRY_COMPARE_WITH_TIMEOUT(backend.startCount("locked-instance"), 1, 5000);
        ProjectViewModel blocked(QStringLiteral("override-project"), registry);
        QVERIFY(QMetaObject::invokeMethod(&blocked, "startInstance",
            Q_ARG(QString, QStringLiteral("override-project-instance"))));
        QTRY_VERIFY_WITH_TIMEOUT(!blocked.property("errorText").toString().isEmpty(), 5000);
        QCOMPARE(backend.startCount("override-project-instance"), 0);
        QVERIFY(blocked.property("errorText").toString().contains(QStringLiteral("unlock"),
                                                                  Qt::CaseInsensitive));
        QVERIFY(!blocked.property("errorText").toString().contains("never-output"));
    }
#else
    void projectDetailBehaviorIsNotImplemented() {
        QFAIL("ProjectViewModel and ProjectSessionRegistry are missing: Phase 12.1 behavior is not implemented");
    }
#endif

    void lockedMetadataAndLastRun() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto storePath = std::filesystem::path(dir.path().toStdWString()) / L"projects.json";
        stackpad::ProjectStore store(storePath);
        QVERIFY(store.unlock("test-only passphrase"));
        const auto root = std::filesystem::path(dir.path().toStdWString());
        auto project = makeProject("p1", "Dashboard", root, "frontend");
        project.lastRun = std::chrono::sys_seconds{std::chrono::seconds{1234}};
        QVERIFY(store.add(project));
        auto withoutRun = makeProject("p2", "Worker", root, {});
        QVERIFY(store.add(withoutRun));
        store.lock();

        ProjectListViewModel vm(store);
        QAbstractItemModel* model = vm.projects();
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 2, 5000);
        QCOMPARE(value(model, 0, "projectId").toString(), QStringLiteral("p1"));
        QCOMPARE(value(model, 0, "stackBadges").toStringList(), QStringList{QStringLiteral("Vite")});
        QCOMPARE(value(model, 0, "instanceCount").toInt(), 1);
        QCOMPARE(value(model, 0, "status").toString(), QStringLiteral("stopped"));
        QCOMPARE(value(model, 0, "lastRun").toDateTime().toSecsSinceEpoch(), qint64{1234});
        QVERIFY(!value(model, 1, "lastRun").isValid());
        QCOMPARE(value(model, 0, "runningCount").toInt(), 0);
        QCOMPARE(value(model, 0, "cpuPercent").toDouble(), 0.0);
        QCOMPARE(value(model, 0, "memoryBytes").toLongLong(), 0);
    }

    void searchesNamePathAndInstanceName() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        QVERIFY(store.add(makeProject("p1", "Alpha Console", root / L"alpha", "web-client")));
        QVERIFY(store.add(makeProject("p2", "Beta Worker", root / L"special-path", "queue")));
        ProjectListViewModel vm(store);
        QAbstractItemModel* model = vm.projects();
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 2, 5000);
        vm.setSearchText("alpha console");
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 1, 5000);
        QCOMPARE(value(model, 0, "projectId").toString(), QStringLiteral("p1"));
        vm.setSearchText("special-path");
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 1, 5000);
        QCOMPARE(value(model, 0, "projectId").toString(), QStringLiteral("p2"));
        vm.setSearchText("web-client");
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 1, 5000);
        QCOMPARE(value(model, 0, "projectId").toString(), QStringLiteral("p1"));
    }

    void distinguishesNoProjectsFromNoMatches() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore emptyStore(root / L"empty.json");
        QVERIFY(emptyStore.unlock("test-only passphrase"));
        ProjectListViewModel emptyVm(emptyStore);
        QTRY_VERIFY_WITH_TIMEOUT(!emptyVm.busy(), 5000);
        QTRY_VERIFY_WITH_TIMEOUT(emptyVm.errorText().isEmpty(), 5000);
        QCOMPARE(emptyVm.totalCount(), 0);
        QAbstractItemModel* emptyModel = emptyVm.projects();
        QTRY_COMPARE_WITH_TIMEOUT(emptyModel->rowCount(), 0, 5000);

        QVERIFY(emptyStore.add(makeProject("p1", "Saved", root, {})));
        emptyVm.refresh();
        QTRY_VERIFY_WITH_TIMEOUT(!emptyVm.busy(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(emptyVm.totalCount(), 1, 5000);
        emptyVm.setSearchText("no match");
        QTRY_COMPARE_WITH_TIMEOUT(emptyModel->rowCount(), 0, 5000);
        QCOMPARE(emptyVm.totalCount(), 1);
        emptyVm.setSearchText({});
        QTRY_COMPARE_WITH_TIMEOUT(emptyModel->rowCount(), 1, 5000);

        ProjectListViewModel populatedVm(emptyStore);
        QTRY_VERIFY_WITH_TIMEOUT(!populatedVm.busy(), 5000);
        populatedVm.setSearchText("no match");
        QCOMPARE(populatedVm.totalCount(), 1);
        QTRY_COMPARE_WITH_TIMEOUT(populatedVm.projects()->rowCount(), 0, 5000);
    }

    void reportsStoreErrorsInsteadOfEmpty() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto storePath = std::filesystem::path(dir.path().toStdWString()) / L"broken.json";
        {
            std::ofstream file(storePath);
            file << "not a project store";
        }
        stackpad::ProjectStore store(storePath);
        ProjectListViewModel vm(store);
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QTRY_VERIFY_WITH_TIMEOUT(!vm.errorText().isEmpty(), 5000);
        QAbstractItemModel* model = vm.projects();
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 0, 5000);
    }

    void removalOnlyDeletesSavedEntry() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto projectPath = std::filesystem::path(dir.path().toStdWString()) / L"project-files";
        QVERIFY(std::filesystem::create_directories(projectPath));
        std::ofstream(projectPath / L"keep.txt") << "keep";
        stackpad::ProjectStore store(std::filesystem::path(dir.path().toStdWString()) / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        QVERIFY(store.add(makeProject("p1", "Saved", projectPath, {})));
        store.lock();
        ProjectListViewModel vm(store);
        QAbstractItemModel* model = vm.projects();
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 1, 5000);
        vm.removeProject("p1");
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(model->rowCount(), 0, 5000);
        QVERIFY(std::filesystem::exists(projectPath / L"keep.txt"));
        const auto remaining = store.list();
        QVERIFY(remaining);
        QVERIFY(remaining->empty());
    }

    void selectionIsPublishedAndClearedOnRemoval() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        QVERIFY(store.add(makeProject("p1", "Selected", root, {})));
        store.lock();
        ProjectListViewModel vm(store);
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(vm.projects()->rowCount(), 1, 5000);

        const int propertyIndex = vm.metaObject()->indexOfProperty("selectedProjectId");
        QVERIFY2(propertyIndex >= 0, "selectedProjectId Q_PROPERTY is missing");
        const QMetaProperty selectedProperty = vm.metaObject()->property(propertyIndex);
        QVERIFY(selectedProperty.isReadable());
        QSignalSpy selectedSpy(&vm, &ProjectListViewModel::projectSelected);
        QSignalSpy selectedChangedSpy(&vm, &ProjectListViewModel::selectedProjectIdChanged);

        QVERIFY(QMetaObject::invokeMethod(&vm, "selectProject", Q_ARG(QString, QStringLiteral("p1"))));
        QCOMPARE(selectedProperty.read(&vm).toString(), QStringLiteral("p1"));
        QCOMPARE(selectedSpy.size(), 1);
        QCOMPARE(selectedSpy.takeFirst().at(0).toString(), QStringLiteral("p1"));
        QCOMPARE(selectedChangedSpy.size(), 1);
        selectedChangedSpy.clear();

        vm.setSearchText("not visible");
        QCOMPARE(vm.projects()->rowCount(), 0);
        QCOMPARE(selectedProperty.read(&vm).toString(), QStringLiteral("p1"));
        vm.setSearchText({});

        QVERIFY(QMetaObject::invokeMethod(&vm, "selectProject", Q_ARG(QString, QStringLiteral("missing"))));
        QCOMPARE(selectedProperty.read(&vm).toString(), QStringLiteral("p1"));
        QCOMPARE(selectedSpy.size(), 0);
        QCOMPARE(selectedChangedSpy.size(), 0);

        vm.removeProject("p1");
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(vm.projects()->rowCount(), 0, 5000);
        QCOMPARE(selectedProperty.read(&vm).toString(), QString{});
        QCOMPARE(selectedChangedSpy.size(), 1);
    }

    void busyCoversQueuedRefreshAndRemovalResults() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto root = std::filesystem::path(dir.path().toStdWString());
        stackpad::ProjectStore store(root / L"projects.json");
        QVERIFY(store.unlock("test-only passphrase"));
        QVERIFY(store.add(makeProject("p1", "First", root, {})));
        QVERIFY(store.add(makeProject("p2", "Second", root, {})));
        store.lock();
        ProjectListViewModel vm(store);
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(vm.projects()->rowCount(), 2, 5000);

        QSignalSpy busySpy(&vm, &ProjectListViewModel::busyChanged);
        QVector<int> rowCountsAtIdle;
        connect(&vm, &ProjectListViewModel::busyChanged, &vm, [&] {
            if (!vm.busy()) rowCountsAtIdle.push_back(vm.projects()->rowCount());
        });
        vm.refresh();
        vm.removeProject("p1");
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(vm.projects()->rowCount(), 1, 5000);

        QCOMPARE(rowCountsAtIdle, QVector<int>{1});
        QCOMPARE(busySpy.size(), 2);
    }
};

QTEST_GUILESS_MAIN(ProjectListViewModelTest)
#include "tst_project_list_view_model.moc"

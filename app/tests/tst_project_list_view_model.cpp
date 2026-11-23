#include <QtTest>

#include "../viewmodels/project_list_view_model.hpp"

#include "stackpad/store.hpp"

#include <QAbstractItemModel>
#include <QMetaProperty>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <filesystem>
#include <fstream>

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

#include <QtTest>

#include "../viewmodels/add_project_view_model.hpp"

#include <QAbstractItemModel>
#include <QFileInfo>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QUrl>
#include "stackpad/store.hpp"
#include <algorithm>
#include <filesystem>
#include <mutex>
#include <vector>

class AddProjectViewModelTest : public QObject {
    Q_OBJECT

    static QVariant value(QAbstractItemModel* model, int row, const char* role) {
        const int roleId = model->roleNames().key(role);
        return model->data(model->index(row, 0), roleId);
    }

private slots:
    void lockedSavePersistsSelectedDraft() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto storePath =
            std::filesystem::path(dir.path().toStdWString()) / L"projects.json";
        stackpad::ProjectStore store(storePath);
        std::mutex storeMutex;
        AddProjectViewModel vm{store, storeMutex};
        QSignalSpy saved(&vm, SIGNAL(saved(QString)));
        QVERIFY(saved.isValid());

        const auto fixture = std::filesystem::path(QStringLiteral(TEST_FIXTURE_DIR).toStdWString())
            / L"monorepo-front-back";
        vm.setFolder(QUrl::fromLocalFile(QString::fromStdWString(fixture.wstring())));
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        auto* model = vm.instances();
        QCOMPARE(model->rowCount(), 2);
        const auto deselectedName = value(model, 0, "name").toString().toStdString();
        QVERIFY(model->setData(model->index(0, 0), false,
                               model->roleNames().key("selected")));
        QVERIFY(model->setData(model->index(1, 0), QStringLiteral("node \"scripts/dev server.js\" --watch"),
                               model->roleNames().key("command")));
        vm.addCustomInstance();
        QCOMPARE(model->rowCount(), 3);
        QVERIFY(model->setData(model->index(2, 0), QStringLiteral("  custom server  "),
                               model->roleNames().key("name")));
        QVERIFY(model->setData(model->index(2, 0), QStringLiteral("node \"scripts/dev server.js\" --watch"),
                               model->roleNames().key("command")));

        vm.save();
        QTRY_COMPARE_WITH_TIMEOUT(saved.count(), 1, 5000);
        const auto savedId = saved.takeFirst().at(0).toString().toStdString();
        QVERIFY(!savedId.empty());
        QVERIFY(!store.isUnlocked());

        std::lock_guard lock(storeMutex);
        const auto listed = store.list();
        QVERIFY(listed.has_value());
        QCOMPARE(listed->size(), size_t(1));
        const auto& project = listed->front().project;
        QCOMPARE(project.id, savedId);
        QCOMPARE(project.instances.size(), size_t(2));
        QVERIFY(std::none_of(project.instances.begin(), project.instances.end(),
                             [&deselectedName](const auto& instance) {
                                 return instance.name == deselectedName;
                             }));
        const auto custom = std::find_if(project.instances.begin(), project.instances.end(),
                                         [](const auto& instance) {
                                          return instance.name == "custom server";
                                         });
        QVERIFY(custom != project.instances.end());
        QCOMPARE(custom->command.executable.filename().string(), std::string("node"));
        QCOMPARE(custom->command.args,
                 (std::vector<std::string>{"scripts/dev server.js", "--watch"}));
        for (const auto& instance : project.instances)
            QVERIFY(instance.environment.empty());
        QCOMPARE(listed->front().hasSavedOverrides.size(), size_t(2));
        for (const auto& [instanceId, hasOverrides] : listed->front().hasSavedOverrides) {
            Q_UNUSED(instanceId);
            QVERIFY(!hasOverrides);
        }
    }

    void prepareSaveReportsMissingFolderAndNoSelection() {
        AddProjectViewModel vm;
        QVERIFY(!vm.prepareSave());
        auto errors = vm.property("validationErrors").toMap();
        QVERIFY(errors.contains(QStringLiteral("folder")));

        const auto root = std::filesystem::path(QStringLiteral(TEST_FIXTURE_DIR).toStdWString())
            / L"monorepo-front-back";
        vm.setFolder(QUrl::fromLocalFile(QString::fromStdWString(root.wstring())));
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        auto* model = vm.instances();
        const int selectedRole = model->roleNames().key("selected");
        for (int row = 0; row < model->rowCount(); ++row)
            QVERIFY(model->setData(model->index(row, 0), false, selectedRole));

        QVERIFY(!vm.prepareSave());
        errors = vm.property("validationErrors").toMap();
        QVERIFY(errors.contains(QStringLiteral("instances")));
    }

    void duplicateNamesAreKeyedToBothRowsAndCanBeCorrectedOrDeselected() {
        AddProjectViewModel vm;
        const auto root = std::filesystem::path(QStringLiteral(TEST_FIXTURE_DIR).toStdWString())
            / L"monorepo-front-back";
        vm.setFolder(QUrl::fromLocalFile(QString::fromStdWString(root.wstring())));
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        auto* model = vm.instances();
        QVERIFY(model->rowCount() >= 2);
        const auto id0 = value(model, 0, "instanceId").toString();
        const auto id1 = value(model, 1, "instanceId").toString();
        const int nameRole = model->roleNames().key("name");
        QVERIFY(model->setData(model->index(0, 0), QStringLiteral("  Web "), nameRole));
        QVERIFY(model->setData(model->index(1, 0), QStringLiteral("web  "), nameRole));

        QVERIFY(!vm.prepareSave());
        auto errors = vm.property("validationErrors").toMap();
        QVERIFY(errors.contains(id0 + QStringLiteral(".name")));
        QVERIFY(errors.contains(id1 + QStringLiteral(".name")));

        QVERIFY(model->setData(model->index(1, 0), QStringLiteral("api"), nameRole));
        QVERIFY(vm.prepareSave());

        QVERIFY(model->setData(model->index(1, 0), QStringLiteral(" WEB "), nameRole));
        QVERIFY(!vm.prepareSave());
        QVERIFY(model->setData(model->index(1, 0), false, model->roleNames().key("selected")));
        QVERIFY(vm.prepareSave());
    }

    void invalidSaveDoesNotSignalOrWriteProject() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        const auto storePath =
            std::filesystem::path(dir.path().toStdWString()) / L"projects.json";
        stackpad::ProjectStore store(storePath);
        std::mutex storeMutex;
        AddProjectViewModel vm{store, storeMutex};
        QSignalSpy saved(&vm, SIGNAL(saved(QString)));
        QVERIFY(saved.isValid());
        vm.save();
        QCOMPARE(saved.count(), 0);
        QVERIFY(!std::filesystem::exists(storePath));
    }

    void distinctNamesAllowInstancesWithSameWorkingFolder() {
        AddProjectViewModel vm;
        const auto root = std::filesystem::path(QStringLiteral(TEST_FIXTURE_DIR).toStdWString())
            / L"monorepo-front-back";
        vm.setFolder(QUrl::fromLocalFile(QString::fromStdWString(root.wstring())));
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        auto* model = vm.instances();
        QVERIFY(model->rowCount() >= 2);
        const int folderRole = model->roleNames().key("workingDir");
        QVERIFY(model->setData(model->index(1, 0), value(model, 0, "workingDir"), folderRole));
        QVERIFY(model->setData(model->index(0, 0), QStringLiteral("frontend"), model->roleNames().key("name")));
        QVERIFY(model->setData(model->index(1, 0), QStringLiteral("backend"), model->roleNames().key("name")));
        QVERIFY(vm.prepareSave());
    }

    void detectsEditableMonorepoInstances() {
        AddProjectViewModel vm;
        const auto root = std::filesystem::path(QStringLiteral(TEST_FIXTURE_DIR).toStdWString())
            / L"monorepo-front-back";

        vm.setFolder(QUrl::fromLocalFile(QString::fromStdWString(root.wstring())));
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QCOMPARE(vm.folder(), QUrl::fromLocalFile(QString::fromStdWString(root.wstring())).toLocalFile());

        auto* model = vm.instances();
        QCOMPARE(model->rowCount(), 2);
        const auto ids = QStringList{value(model, 0, "instanceId").toString(),
                                     value(model, 1, "instanceId").toString()};
        QVERIFY(!ids[0].isEmpty());
        QVERIFY(!ids[1].isEmpty());
        QVERIFY(ids[0] != ids[1]);
        for (int row = 0; row < model->rowCount(); ++row)
            QVERIFY(value(model, row, "selected").toBool());

        const auto index = model->index(0, 0);
        QVERIFY(model->setData(index, QStringLiteral("Renamed"), model->roleNames().key("name")));
        QVERIFY(model->setData(index, QStringLiteral("custom command"), model->roleNames().key("command")));
        QVERIFY(model->setData(index, false, model->roleNames().key("selected")));
        QCOMPARE(value(model, 0, "name").toString(), QStringLiteral("Renamed"));
        QCOMPARE(value(model, 0, "command").toString(), QStringLiteral("custom command"));
        QVERIFY(!value(model, 0, "selected").toBool());
        QVERIFY(model->setData(index, value(model, 1, "workingDir"), model->roleNames().key("workingDir")));
    }

    void emptyFolderOffersCustomDraftAndCancelClearsIt() {
        QTemporaryDir dir;
        QVERIFY(dir.isValid());
        AddProjectViewModel vm;
        vm.setFolder(QUrl::fromLocalFile(dir.path()));
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        QCOMPARE(vm.instances()->rowCount(), 0);
        QVERIFY(!vm.errorText().isEmpty());

        vm.addCustomInstance();
        QCOMPARE(vm.instances()->rowCount(), 1);
        QVERIFY(!value(vm.instances(), 0, "instanceId").toString().isEmpty());
        vm.cancel();
        QCOMPARE(vm.instances()->rowCount(), 0);
    }

    void failedDetectionPreservesEditedDraft() {
        AddProjectViewModel vm;
        const auto root = std::filesystem::path(QStringLiteral(TEST_FIXTURE_DIR).toStdWString())
            / L"monorepo-front-back";
        const auto folderUrl = QUrl::fromLocalFile(QString::fromStdWString(root.wstring()));
        vm.setFolder(folderUrl);
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);

        auto* model = vm.instances();
        const auto originalIds = QStringList{value(model, 0, "instanceId").toString(),
                                             value(model, 1, "instanceId").toString()};
        const auto index = model->index(0, 0);
        QVERIFY(model->setData(index, QStringLiteral("Preserved name"), model->roleNames().key("name")));
        QVERIFY(model->setData(index, QStringLiteral("preserved command"), model->roleNames().key("command")));
        QVERIFY(model->setData(index, false, model->roleNames().key("selected")));

        vm.setFolder(QUrl::fromLocalFile(QString::fromStdWString((root / L"missing").wstring())));
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);

        QVERIFY(!vm.errorText().isEmpty());
        QCOMPARE(vm.folder(), folderUrl.toLocalFile());
        QCOMPARE(model->rowCount(), 2);
        QCOMPARE(value(model, 0, "instanceId").toString(), originalIds[0]);
        QCOMPARE(value(model, 1, "instanceId").toString(), originalIds[1]);
        QCOMPARE(value(model, 0, "name").toString(), QStringLiteral("Preserved name"));
        QCOMPARE(value(model, 0, "command").toString(), QStringLiteral("preserved command"));
        QVERIFY(!value(model, 0, "selected").toBool());
    }

    void replacementDetectionDoesNotPublishStaleResults() {
        AddProjectViewModel vm;
        const auto fixtures = std::filesystem::path(QStringLiteral(TEST_FIXTURE_DIR).toStdWString());
        const auto first = fixtures / L"monorepo-front-back";
        const auto second = fixtures / L"vite-react";

        vm.setFolder(QUrl::fromLocalFile(QString::fromStdWString(first.wstring())));
        vm.setFolder(QUrl::fromLocalFile(QString::fromStdWString(second.wstring())));
        QVERIFY(vm.busy());
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);

        QCOMPARE(vm.folder(), QUrl::fromLocalFile(QString::fromStdWString(second.wstring())).toLocalFile());
        QCOMPARE(vm.instances()->rowCount(), 1);
        QCOMPARE(QFileInfo(value(vm.instances(), 0, "workingDir").toString()).canonicalFilePath(),
                 QFileInfo(QString::fromStdWString(second.wstring())).canonicalFilePath());
        QVERIFY(vm.errorText().isEmpty());
    }
};

QTEST_GUILESS_MAIN(AddProjectViewModelTest)
#include "tst_add_project_view_model.moc"

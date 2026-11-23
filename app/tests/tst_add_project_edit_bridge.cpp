#include "../viewmodels/add_project_view_model.hpp"

#include <QAbstractItemModel>
#include <QMetaObject>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickWindow>
#include <QTest>

#include <filesystem>

class AddProjectEditBridgeTest final : public QObject {
    Q_OBJECT

    static QVariant value(QAbstractItemModel* model, int row, const char* role) {
        const auto roleId = model->roleNames().key(role);
        return model->data(model->index(row, 0), roleId);
    }

    static QObject* findVisual(QQuickItem* item, const QString& objectName) {
        if (item->objectName() == objectName)
            return item;
        for (auto* child : item->childItems()) {
            if (auto* found = findVisual(child, objectName))
                return found;
        }
        return nullptr;
    }

    void editControlAndVerifyRole(const char* controlSuffix, const char* role,
                                  const QString& editedValue, bool checkbox = false) {
        AddProjectViewModel vm;
        const auto folder = std::filesystem::path(QStringLiteral(TEST_FIXTURE_DIR).toStdWString())
            / L"monorepo-front-back";
        vm.setFolder(QUrl::fromLocalFile(QString::fromStdWString(folder.wstring())));
        QTRY_VERIFY_WITH_TIMEOUT(!vm.busy(), 5000);
        auto* model = vm.instances();
        QCOMPARE(model->rowCount(), 2);

        QQmlEngine engine;
        engine.addImportPath(QStringLiteral(STACKPAD_QML_IMPORT_DIR));
        QQmlComponent component(&engine);
        const QUrl qmlFile = QUrl::fromLocalFile(QStringLiteral(STACKPAD_QML_FILE));
        component.loadUrl(qmlFile);
        QVERIFY2(component.isReady(), qPrintable(component.errorString()));
        QVariantMap initialProperties;
        initialProperties.insert(QStringLiteral("addProject"),
                                 QVariant::fromValue(static_cast<QObject*>(&vm)));
        QQuickWindow window;
        auto* root = qobject_cast<QQuickItem*>(component.createWithInitialProperties(initialProperties));
        QVERIFY2(root, qPrintable(component.errorString()));
        root->setParent(&window);
        root->setParentItem(window.contentItem());
        window.resize(1100, 720);
        root->setWidth(window.width());
        root->setHeight(window.height());
        window.show();
        QVERIFY(QTest::qWaitForWindowExposed(&window));

        const auto instanceId = value(model, 0, "instanceId").toString();
        const auto objectName = QString::fromLatin1(controlSuffix) + instanceId;
        auto* control = findVisual(root, objectName);
        QVERIFY2(control, qPrintable("Missing QML control: " + objectName));
        const auto index = model->index(0, 0);
        const auto roleId = model->roleNames().key(role);
        QVERIFY(roleId != 0);

        if (checkbox) {
            control->setProperty("checked", false);
            QVERIFY(QMetaObject::invokeMethod(control, "toggled", Qt::DirectConnection));
            QVERIFY(!value(model, 0, role).toBool());
        } else {
            control->setProperty("text", editedValue);
            QVERIFY(QMetaObject::invokeMethod(control, "editingFinished", Qt::DirectConnection));
            QCOMPARE(model->data(index, roleId).toString(), editedValue);
        }
    }

private slots:
    void nameEditUpdatesRealModelRole() {
        editControlAndVerifyRole("instanceNameField_", "name", QStringLiteral("Renamed instance"));
    }

    void folderEditUpdatesRealModelRole() {
        editControlAndVerifyRole("instanceFolderField_", "workingDir",
                                 QStringLiteral("C:/work/edited-folder"));
    }

    void commandEditUpdatesRealModelRole() {
        editControlAndVerifyRole("instanceCommandField_", "command",
                                 QStringLiteral("node \"scripts/dev server.js\" --watch"));
    }

    void checkboxUpdatesRealModelRole() {
        editControlAndVerifyRole("instanceSelectedCheckBox_", "selected", {}, true);
    }
};

QTEST_MAIN(AddProjectEditBridgeTest)
#include "tst_add_project_edit_bridge.moc"

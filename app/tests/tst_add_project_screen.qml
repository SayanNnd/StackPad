import QtQuick
import QtQuick.Controls
import QtTest
import StackPad

Item {
    width: 800
    height: 600

    Component {
        id: fakeProjectListComponent
        QtObject {
            property string searchText: ""
            property string errorText: ""
            property bool busy: false
            property int totalCount: 0
            property var projects: []
            function removeProject(id) {}
            function refresh() { refreshCalls++ }
            property int refreshCalls: 0
        }
    }

    Component {
        id: fakeAddProjectComponent
        Item {
            id: draft
            property string folder: "C:/work/demo"
            property var instances: instanceRows
            property bool busy: false
            property string errorText: ""
            property var validationErrors: ({})
            property bool dirty: false
            property int saveCalls: 0
            property int cancelCalls: 0
            property bool rejectSave: false
            signal saved(string id)
            signal cancelled()

            ListModel {
                id: instanceRows
                ListElement {
                    instanceId: "detected-web"
                    name: "web"
                    workingDir: "C:/work/demo/web"
                    stack: "Vite"
                    command: "npm run dev"
                    selected: true
                }
            }

            function setFolder(url) {
                folder = String(url).replace("file:///", "")
                dirty = true
            }
            function addCustomInstance() {
                instanceRows.append({
                    instanceId: "custom-instance",
                    name: "Custom",
                    workingDir: folder,
                    stack: "Custom",
                    command: "",
                    selected: true
                })
                dirty = true
            }
            function prepareSave() {
                if (rejectSave) {
                    validationErrors = ({
                        folder: "Choose an existing folder.",
                        instances: "Select at least one instance.",
                        "detected-web.name": "Names must be unique."
                    })
                    return false
                }
                validationErrors = ({})
                return true
            }
            function save() {
                saveCalls++
                dirty = false
                saved("saved-project")
            }
            function cancel() {
                cancelCalls++
                dirty = false
                cancelled()
            }
        }
    }

    TestCase {
        name: "AddProjectScreen"
        when: windowShown

        function createShell() {
            const component = Qt.createComponent("qrc:/qt/qml/StackPad/app/qml/Main.qml")
            tryCompare(component, "status", Component.Ready, 3000,
                       "Main.qml did not load: " + component.errorString())
            const shell = component.createObject(null)
            verify(shell !== null, "Main.qml failed to create")
            tryCompare(shell, "visible", true, 3000)
            const list = fakeProjectListComponent.createObject(this)
            const draft = fakeAddProjectComponent.createObject(this)
            verify(list !== null && draft !== null, "Fake view-models failed to create")
            verify(shell.projectList !== undefined, "Main must expose projectList injection")
            verify(shell.addProject !== undefined, "Main must expose addProject injection")
            shell.projectList = list
            shell.addProject = draft
            return { shell: shell, list: list, draft: draft }
        }

        function cleanupSetup(setup) {
            if (!setup)
                return
            setup.shell.destroy()
            setup.list.destroy()
            setup.draft.destroy()
        }

        function visual(shell, name) {
            return findChild(shell.contentItem, name)
        }

        function test_addButtonOpensDraftAndEditableDetectedCard() {
            let setup
            try {
                setup = createShell()
                const add = visual(setup.shell, "addProjectButton")
                verify(add !== null && add.visible && add.enabled,
                       "Injected add-project view-model must enable Add project")
                mouseClick(add)
                const screen = visual(setup.shell, "addProjectScreen")
                tryVerify(function() { return screen !== null && screen.visible },
                          1000, "Add project button did not open the draft")
                const card = visual(setup.shell, "instanceCard_detected-web")
                verify(card !== null && card.visible, "Detected instance card is missing")
                const selected = findChild(card, "instanceSelectedCheckBox_detected-web")
                verify(selected !== null && selected.checked,
                       "Detected instance must begin selected and editable")
                const name = findChild(card, "instanceNameField_detected-web")
                const folder = findChild(card, "instanceFolderField_detected-web")
                const command = findChild(card, "instanceCommandField_detected-web")
                verify(name !== null && folder !== null && command !== null,
                       "Detected card must expose editable name, folder, and command")
                name.text = "renamed"
                folder.text = "C:/work/demo/client"
                command.text = "npm run start"
                selected.checked = false
                compare(name.text, "renamed")
                compare(folder.text, "C:/work/demo/client")
                compare(command.text, "npm run start")
                verify(!selected.checked)
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_customInstanceActionAddsEditableCard() {
            let setup
            try {
                setup = createShell()
                mouseClick(visual(setup.shell, "addProjectButton"))
                mouseClick(visual(setup.shell, "addCustomInstanceButton"))
                tryVerify(function() {
                    return visual(setup.shell, "instanceCard_custom-instance") !== null
                }, 1000, "Custom action did not add an instance card")
                verify(setup.draft.dirty, "Adding a custom instance must dirty the draft")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_saveRequiresConfirmationAndCancelDoesNotPersist() {
            let setup
            try {
                setup = createShell()
                mouseClick(visual(setup.shell, "addProjectButton"))
                mouseClick(visual(setup.shell, "saveProjectButton"))
                const confirmation = visual(setup.shell, "saveProjectConfirmation")
                tryVerify(function() {
                    return confirmation !== null && confirmation.visible
                }, 1000, "Save must open explicit confirmation")
                compare(setup.draft.saveCalls, 0, "Opening confirmation must not save")
                mouseClick(visual(setup.shell, "cancelSaveProjectButton"))
                tryVerify(function() {
                    return !confirmation.visible
                }, 1000, "Cancel must close save confirmation")
                compare(setup.draft.saveCalls, 0, "Cancelled confirmation must not persist")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_confirmedSavePersistsAndRefreshesProjects() {
            let setup
            try {
                setup = createShell()
                mouseClick(visual(setup.shell, "addProjectButton"))
                mouseClick(visual(setup.shell, "saveProjectButton"))
                mouseClick(visual(setup.shell, "confirmSaveProjectButton"))
                tryCompare(setup.draft, "saveCalls", 1)
                tryCompare(setup.list, "refreshCalls", 1)
                compare(setup.draft.dirty, false)
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_invalidSaveShowsInlineErrorsWithoutConfirmationOrPersistence() {
            let setup
            try {
                setup = createShell()
                setup.draft.rejectSave = true
                mouseClick(visual(setup.shell, "addProjectButton"))
                mouseClick(visual(setup.shell, "saveProjectButton"))
                compare(setup.draft.saveCalls, 0, "Invalid draft must not persist")
                const confirmation = visual(setup.shell, "saveProjectConfirmation")
                verify(confirmation === null || !confirmation.visible,
                       "Invalid draft must not open save confirmation")
                const folderError = visual(setup.shell, "projectFolderError")
                const selectionError = visual(setup.shell, "instanceSelectionError")
                const nameError = visual(setup.shell, "instanceNameError_detected-web")
                verify(folderError !== null && folderError.visible && folderError.text.length > 0,
                       "Folder error must be visible inline")
                verify(selectionError !== null && selectionError.visible && selectionError.text.length > 0,
                       "Form error must be visible inline")
                verify(nameError !== null && nameError.visible && nameError.text.length > 0,
                       "Instance name error must be visible on its card")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_cancelDraftAndDirtySidebarChoices() {
            let setup
            try {
                setup = createShell()
                mouseClick(visual(setup.shell, "addProjectButton"))
                setup.draft.dirty = true
                mouseClick(visual(setup.shell, "projectsNavButton"))
                const leave = visual(setup.shell, "unsavedDraftConfirmation")
                tryVerify(function() {
                    return leave !== null && leave.visible
                }, 1000, "Leaving dirty draft must ask Save, Discard, or Keep editing")
                verify(visual(setup.shell, "saveDraftAndLeaveButton") !== null)
                verify(visual(setup.shell, "discardDraftButton") !== null)
                verify(visual(setup.shell, "keepEditingButton") !== null)
                mouseClick(visual(setup.shell, "keepEditingButton"))
                tryVerify(function() { return !leave.visible }, 1000)
                verify(visual(setup.shell, "addProjectScreen").visible,
                       "Keep editing must retain the draft screen")

                mouseClick(visual(setup.shell, "projectsNavButton"))
                mouseClick(visual(setup.shell, "discardDraftButton"))
                tryCompare(setup.draft, "cancelCalls", 1)
                verify(visual(setup.shell, "addProjectScreen") === null ||
                       !visual(setup.shell, "addProjectScreen").visible,
                       "Discard must leave the draft")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_nativeCloseUsesDirtyDraftPrompt() {
            let setup
            try {
                setup = createShell()
                mouseClick(visual(setup.shell, "addProjectButton"))
                setup.draft.dirty = true
                setup.shell.close()
                const leave = visual(setup.shell, "unsavedDraftConfirmation")
                tryVerify(function() {
                    return setup.shell.visible && leave !== null && leave.visible
                }, 1000, "Native close must route through the dirty-draft prompt")
                mouseClick(visual(setup.shell, "keepEditingButton"))
                tryVerify(function() { return leave === null || !leave.visible }, 1000)
                verify(setup.shell.visible, "Keep editing must cancel native close")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_explicitCancelLeavesDraftWithoutSaving() {
            let setup
            try {
                setup = createShell()
                mouseClick(visual(setup.shell, "addProjectButton"))
                mouseClick(visual(setup.shell, "cancelAddProjectButton"))
                tryCompare(setup.draft, "cancelCalls", 1)
                compare(setup.draft.saveCalls, 0)
            } finally {
                cleanupSetup(setup)
            }
        }
    }
}

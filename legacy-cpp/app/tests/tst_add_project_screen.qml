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

        function findTextItem(root, text) {
            const pending = [root]
            while (pending.length) {
                const item = pending.pop()
                if (item.text === text)
                    return item
                const children = item.children || []
                for (let i = 0; i < children.length; ++i)
                    pending.push(children[i])
            }
            return null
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
                const visualGaps = []
                function checkTextSize(text, minimum, label) {
                    const item = findTextItem(screen, text)
                    if (item === null || item.font.pixelSize < minimum)
                        visualGaps.push(label + " is missing or below " + minimum + "px")
                }
                checkTextSize("Projects   /   Add project", 14, "breadcrumb")
                checkTextSize("Choose a folder. Bring your whole stack along.", 14,
                              "header subtitle")
                const folderValue = visual(setup.shell, "projectFolderValue")
                let folderCard = folderValue
                while (folderCard && !(folderCard.radius !== undefined &&
                                       folderCard.border !== undefined))
                    folderCard = folderCard.parent
                if (folderCard === null || folderCard.width < screen.width * 0.8)
                    visualGaps.push("folder card does not fill workspace width")
                const folderInstruction = findTextItem(
                    screen, "Drop a different project folder here, or browse to change it.")
                if (folderInstruction === null || !folderInstruction.visible)
                    visualGaps.push("reference folder instruction is missing")
                else if (folderInstruction.font.pixelSize < 14)
                    visualGaps.push("folder instruction is below 14px")
                const pending = [folderCard]
                let folderIcon = null
                while (pending.length) {
                    const item = pending.pop()
                    if (item.source !== undefined &&
                            String(item.source).toLowerCase().includes("folder")) {
                        folderIcon = item
                        break
                    }
                    const children = item.children || []
                    for (let i = 0; i < children.length; ++i)
                        pending.push(children[i])
                }
                if (folderIcon === null || !folderIcon.visible)
                    visualGaps.push("real folder icon is missing")
                else if (folderIcon.status !== Image.Ready)
                    visualGaps.push("folder icon image did not load: status=" +
                                    folderIcon.status)
                if (findTextItem(screen,
                                 "Select the instances to add to this project.") === null)
                    visualGaps.push("detected-setup subtitle is missing")
                checkTextSize("1 of 1 selected", 14, "selected count")
                const card = visual(setup.shell, "instanceCard_detected-web")
                verify(card !== null && card.visible, "Detected instance card is missing")
                if (card.height > 100)
                    visualGaps.push("detected-instance card is not compact")
                const selected = findChild(card, "instanceSelectedCheckBox_detected-web")
                verify(selected !== null && selected.checked,
                       "Detected instance must begin selected and editable")
                const name = findChild(card, "instanceNameField_detected-web")
                const folder = findChild(card, "instanceFolderField_detected-web")
                const command = findChild(card, "instanceCommandField_detected-web")
                verify(name !== null && folder !== null && command !== null,
                       "Detected card must expose editable name, folder, and command")
                const commandLabel = findTextItem(card, "COMMAND")
                if (commandLabel === null || commandLabel.font.pixelSize < 12)
                    visualGaps.push("command column label is below 12px")
                if (folder.font.pixelSize < 14)
                    visualGaps.push("instance folder field is below 14px")
                const folderX = folder.mapToItem(card, 0, 0).x
                const commandX = command.mapToItem(card, 0, 0).x
                const stack = findTextItem(card, "Vite")
                if (stack === null || folderX + folder.width > commandX ||
                        commandX >= stack.mapToItem(card, 0, 0).x)
                    visualGaps.push("detected-instance columns overlap or are out of order")
                name.text = "renamed"
                folder.text = "C:/work/demo/client"
                command.text = "npm run start"
                selected.checked = false
                compare(name.text, "renamed")
                compare(folder.text, "C:/work/demo/client")
                compare(command.text, "npm run start")
                verify(!selected.checked)

                const cancel = visual(setup.shell, "cancelAddProjectButton")
                const save = visual(setup.shell, "saveProjectButton")
                verify(cancel !== null && cancel.visible && cancel.text === "Cancel",
                       "Existing Cancel control must remain visible and labeled")
                verify(save !== null && save.visible && save.text === "Save project",
                       "Existing Save control must remain visible and labeled")
                const saveWidth = save.width
                setup.draft.busy = true
                compare(save.text, "Saving…")
                compare(save.width, saveWidth,
                        "Save action width must remain fixed while its label changes")
                setup.draft.busy = false
                const helper = findTextItem(screen,
                    "You can change commands and environment variables later.")
                if (helper === null || helper.font.pixelSize < 14)
                    visualGaps.push("footer helper text is below 14px")
                const runningCount = visual(setup.shell, "runningCountValue")
                if (runningCount === null || runningCount.font.pixelSize < 11)
                    visualGaps.push("status footer text is below 11px")
                verify(visualGaps.length === 0,
                       "Reference visual gaps: " + visualGaps.join("; "))
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_layoutFitsMinimumNormalAndReferenceWindowSizes() {
            let setup
            try {
                setup = createShell()
                mouseClick(visual(setup.shell, "addProjectButton"))
                const screen = visual(setup.shell, "addProjectScreen")
                tryVerify(function() { return screen !== null && screen.visible },
                          1000, "Add project button did not open the draft")

                function rect(item, root) {
                    const point = item.mapToItem(root, 0, 0)
                    return { x: point.x, y: point.y, right: point.x + item.width,
                             bottom: point.y + item.height }
                }
                function within(itemRect, width, height, label) {
                    verify(itemRect.x >= 0 && itemRect.y >= 0 &&
                           itemRect.right <= width && itemRect.bottom <= height,
                           label + " must remain within " + width + "x" + height +
                           ": " + JSON.stringify(itemRect))
                }
                function noOverlap(a, b, label) {
                    verify(a.right <= b.x || b.right <= a.x ||
                           a.bottom <= b.y || b.bottom <= a.y,
                           label + " controls must not overlap")
                }
                function checkMinimumTextSize(item, label) {
                    verify(item !== null, label + " must be present")
                    verify(item.font.pixelSize >= 12,
                           label + " must be at least 12px, got " +
                           item.font.pixelSize + "px")
                }

                const sizes = [
                    { width: 760, height: 520 },
                    { width: 1100, height: 720 },
                    { width: 1440, height: 900 }
                ]
                for (let i = 0; i < sizes.length; ++i) {
                    const size = sizes[i]
                    setup.shell.width = size.width
                    setup.shell.height = size.height
                    wait(0)

                    const root = setup.shell.contentItem
                    const folderValue = visual(setup.shell, "projectFolderValue")
                    let folderCard = folderValue
                    while (folderCard && !(folderCard.radius !== undefined &&
                                           folderCard.border !== undefined))
                        folderCard = folderCard.parent
                    const instanceCard = visual(setup.shell, "instanceCard_detected-web")
                    const browse = visual(setup.shell, "browseFolderButton")
                    const save = visual(setup.shell, "saveProjectButton")
                    const cancel = visual(setup.shell, "cancelAddProjectButton")
                    const helper = findTextItem(screen,
                        "You can change commands and environment variables later.")
                    const name = visual(setup.shell, "instanceNameField_detected-web")
                    const folder = visual(setup.shell, "instanceFolderField_detected-web")
                    const command = visual(setup.shell, "instanceCommandField_detected-web")
                    verify(folderCard && instanceCard && browse && save && cancel &&
                           helper && name && folder && command,
                           "Add project layout controls must exist")

                    const folderRect = rect(folderCard, root)
                    const instanceRect = rect(instanceCard, root)
                    within(folderRect, size.width, size.height, "Folder card")
                    within(instanceRect, size.width, size.height, "Detected instance card")
                    verify(folderRect.right <= size.width &&
                           instanceRect.right <= size.width,
                           "Cards must stay within screen width")

                    const browseRect = rect(browse, root)
                    const saveRect = rect(save, root)
                    within(browseRect, size.width, size.height, "Browse action")
                    within(saveRect, size.width, size.height, "Save action")
                    within(rect(cancel, root), size.width, size.height, "Cancel action")
                    within(rect(helper, root), size.width, size.height, "Footer helper")
                    noOverlap(browseRect, rect(folderValue, root), "Browse and folder value")
                    noOverlap(saveRect, rect(cancel, root), "Save and Cancel")
                    noOverlap(saveRect, rect(helper, root), "Save and footer helper")

                    const nameRect = rect(name, root)
                    const folderFieldRect = rect(folder, root)
                    const commandRect = rect(command, root)
                    verify(nameRect.x < commandRect.x &&
                           folderFieldRect.x < commandRect.x,
                           "Detected fields must remain ordered")
                    verify(nameRect.right <= commandRect.x &&
                           folderFieldRect.right <= commandRect.x,
                           "Detected field columns must not overlap")
                    verify(rect(save, root).bottom <= size.height,
                           "Footer must remain within screen height")
                }

                checkMinimumTextSize(findTextItem(setup.shell.contentItem, "Projects"),
                                     "Sidebar Projects")
                checkMinimumTextSize(findTextItem(setup.shell.contentItem, "Ctrl+K"),
                                     "Top-bar Ctrl+K")
                checkMinimumTextSize(findTextItem(setup.shell.contentItem, "Running"),
                                     "Status-bar Running")
                checkMinimumTextSize(findTextItem(setup.shell.contentItem, "CPU"),
                                     "Status-bar CPU")
                checkMinimumTextSize(findTextItem(setup.shell.contentItem, "Memory"),
                                     "Status-bar Memory")
                checkMinimumTextSize(findTextItem(setup.shell.contentItem, "MB"),
                                     "Status-bar MB")
                checkMinimumTextSize(findTextItem(setup.shell.contentItem, "StackPad"),
                                     "Status-bar StackPad")
                checkMinimumTextSize(visual(setup.shell, "runningCountValue"),
                                     "Running value")
                checkMinimumTextSize(visual(setup.shell, "cpuValue"), "CPU value")
                checkMinimumTextSize(visual(setup.shell, "memoryValue"),
                                     "Memory value")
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

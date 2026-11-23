import QtQuick
import QtQuick.Controls
import QtTest
import StackPad

Item {
    width: 640
    height: 480

    Component {
        id: fakeProjectListComponent
        QtObject {
            property string searchText: ""
            property string errorText: ""
            property bool busy: false
            property var allRows: []
            property int totalCount: allRows.length
            property var projects: []
            property string removedId: ""
            function removeProject(id) { removedId = id }
            function refresh() {}
            function setRows(rows) {
                allRows = rows
                rebuildProjects()
            }
            function rebuildProjects() {
                const filtered = []
                const query = searchText.toLowerCase()
                for (let i = 0; i < allRows.length; ++i) {
                    const row = allRows[i]
                    if (!query || row.name.toLowerCase().includes(query) ||
                            row.path.toLowerCase().includes(query) ||
                            row.instanceName.toLowerCase().includes(query))
                        filtered.push(row)
                }
                projects = filtered
            }
            onSearchTextChanged: {
                rebuildProjects()
            }
        }
    }

    TestCase {
        name: "ProjectsScreen"
        when: windowShown

        function makeRow(id, name, path, lastRun, stacks) {
            return {
                projectId: id, name: name, path: path,
                stackBadges: stacks || ["Vite"], instanceCount: 2, status: "stopped",
                lastRun: lastRun, runningCount: 0, cpuPercent: 0, memoryBytes: 0,
                instanceName: "web api"
            }
        }

        function createShell(rows) {
            let shell = null
            let model = null
            try {
                const component = Qt.createComponent("qrc:/qt/qml/StackPad/app/qml/Main.qml")
                tryCompare(component, "status", Component.Ready, 3000,
                           "Main.qml did not load: " + component.errorString())
                shell = component.createObject(null)
                verify(shell !== null, "Main.qml failed to create")
                tryCompare(shell, "visible", true, 3000)
                verify(shell.projectList !== undefined,
                       "Main must expose the projectList injection property")
                model = fakeProjectListComponent.createObject(this)
                verify(model !== null, "Fake project-list model failed to create")
                model.setRows(rows)
                shell.projectList = model
                return { shell: shell, model: model }
            } catch (error) {
                if (shell !== null)
                    shell.destroy()
                if (model !== null)
                    model.destroy()
                throw error
            }
        }

        function cleanupSetup(setup) {
            if (setup) {
                setup.shell.destroy()
                setup.model.destroy()
            }
        }

        function findVisual(shell, objectName) {
            return findChild(shell.contentItem, objectName)
        }

        function descendantTexts(item) {
            let result = []
            const children = item.children || []
            for (let i = 0; i < children.length; ++i) {
                if (children[i].text !== undefined)
                    result.push(String(children[i].text))
                result = result.concat(descendantTexts(children[i]))
            }
            return result
        }

        function test_emptySavedListAndStoreErrorAreDistinct() {
            let setup
            try {
                setup = createShell([])
                const empty = findVisual(setup.shell, "emptyProjectsState")
                verify(empty !== null && empty.visible,
                       "Empty saved list needs a visible empty state")
                const noMatches = findVisual(setup.shell, "noProjectsMatchState")
                verify(noMatches === null || !noMatches.visible,
                       "Empty store must not be described as no search matches")
                setup.model.errorText = "Store unavailable"
                tryCompare(findVisual(setup.shell, "projectStoreError"), "visible", true)
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_populatedRowShowsStoredFactsAndSearchFindsInstance() {
            let setup
            try {
                setup = createShell([makeRow("stable-id", "Alpha", "C:/work/alpha", "")])
                tryVerify(function() {
                    return findVisual(setup.shell, "projectRow_stable-id") !== null
                }, 1000, "Project row delegate did not appear")
                const row = findVisual(setup.shell, "projectRow_stable-id")
                verify(row !== null && row.visible, "Stored project row must be visible")
                verify(findChild(row, "projectName_stable-id").text.includes("Alpha"))
                verify(findChild(row, "projectPath_stable-id").text.includes("C:/work/alpha"))
                compare(findChild(row, "projectStatus_stable-id").text.toLowerCase(), "stopped")
                verify(descendantTexts(row).some(function(text) {
                    return text.includes("Vite")
                }), "Visible stack badge must show Vite")
                compare(findChild(row, "projectInstanceCount_stable-id").text, "2")
                verify(findChild(row, "projectLastRun_stable-id").text.length > 0,
                       "Missing lastRun must show an honest unavailable value")
                const field = findVisual(setup.shell, "searchField")
                field.text = "api"
                tryCompare(setup.model, "searchText", "api")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_searchNoMatchAndControlsDisabled() {
            let setup
            try {
                setup = createShell([makeRow("stable-id", "Alpha", "C:/work/alpha", "")])
                const row = findVisual(setup.shell, "projectRow_stable-id")
                verify(row !== null, "Project row delegate did not appear")
                verify(!findVisual(setup.shell, "addProjectButton").enabled)
                verify(!findChild(row, "runProjectButton").enabled)
                verify(!findChild(row, "stopProjectButton").enabled)
                findVisual(setup.shell, "searchField").text = "not present"
                tryCompare(setup.model, "searchText", "not present")
                const noMatches = findVisual(setup.shell, "noProjectsMatchState")
                verify(noMatches !== null && noMatches.visible,
                       "Nonempty store with no filtered rows needs a visible no-match state")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_cancelAndConfirmedRemovalUseStableId() {
            let setup
            try {
                setup = createShell([makeRow("stable-id", "Alpha", "C:/work/alpha", "")])
                const row = findVisual(setup.shell, "projectRow_stable-id")
                verify(row !== null, "Project row delegate did not appear")
                const remove = findChild(row, "removeProjectButton")
                mouseClick(remove)
                const dialog = findChild(setup.shell, "removeProjectConfirmation")
                tryVerify(function() {
                    const cancel = findVisual(setup.shell, "cancelRemoveProjectButton")
                    const confirm = findVisual(setup.shell, "confirmRemoveProjectButton")
                    return dialog !== null && dialog.visible &&
                        cancel !== null && cancel.visible && confirm !== null && confirm.visible
                }, 1000, "Remove confirmation and its visible buttons did not open")
                mouseClick(findVisual(setup.shell, "cancelRemoveProjectButton"))
                tryVerify(function() {
                    return dialog === null || !dialog.visible
                }, 1000, "Cancel did not close remove confirmation")
                compare(setup.model.removedId, "", "Cancel must not mutate saved projects")
                mouseClick(remove)
                tryVerify(function() {
                    const cancel = findVisual(setup.shell, "cancelRemoveProjectButton")
                    const confirm = findVisual(setup.shell, "confirmRemoveProjectButton")
                    return dialog !== null && dialog.visible &&
                        cancel !== null && cancel.visible && confirm !== null && confirm.visible
                }, 1000, "Remove confirmation did not reopen")
                mouseClick(findVisual(setup.shell, "confirmRemoveProjectButton"))
                tryVerify(function() {
                    return dialog === null || !dialog.visible
                }, 1000, "Confirm did not close remove confirmation")
                tryCompare(setup.model, "removedId", "stable-id")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_removeActionFitsProjectsViewportAtMinimumWidth() {
            let setup
            try {
                setup = createShell([
                    makeRow("stable-id", "Alpha", "C:/work/alpha", new Date(), ["Vite", "Node"]),
                    makeRow("expo-id", "Expo", "C:/work/expo", new Date(), ["Expo"])
                ])
                setup.shell.width = setup.shell.minimumWidth
                tryCompare(setup.shell, "width", setup.shell.minimumWidth, 1000,
                           "Window did not reach its minimum width")
                tryVerify(function() {
                    const row = findVisual(setup.shell, "projectRow_stable-id")
                    return row !== null && row.width > 0
                }, 1000, "Project row did not lay out at minimum window width")
                wait(0)
                const row = findVisual(setup.shell, "projectRow_stable-id")
                const remove = findChild(row, "removeProjectButton")
                const viewport = findVisual(setup.shell, "projectsList")
                verify(remove !== null, "Row remove action is missing")
                verify(viewport !== null && viewport.width > 0,
                       "Projects list viewport is missing or has zero width")
                let card = viewport.parent
                while (card && !(card.radius !== undefined && card.border !== undefined))
                    card = card.parent
                verify(card !== null, "Could not locate table Card around projects viewport")
                const cardPoint = remove.mapToItem(card, 0, 0)
                const workspacePoint = remove.mapToItem(setup.shell.contentItem, 0, 0)
                const tolerance = 1
                verify(cardPoint.x >= -tolerance && cardPoint.x + remove.width <= card.width + tolerance,
                       "Remove action spills outside table Card: x=" + cardPoint.x +
                       ", right=" + (cardPoint.x + remove.width) + ", card=" + card.width)
                verify(workspacePoint.x >= -tolerance &&
                       workspacePoint.x + remove.width <= setup.shell.contentItem.width + tolerance,
                       "Remove action spills outside window workspace: x=" + workspacePoint.x +
                       ", right=" + (workspacePoint.x + remove.width) +
                       ", workspace=" + setup.shell.contentItem.width)
            } finally {
                cleanupSetup(setup)
            }
        }
    }
}

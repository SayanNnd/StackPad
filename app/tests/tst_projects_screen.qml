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

        function test_wideTableKeepsProjectColumnAndRowsReadable() {
            let setup
            try {
                setup = createShell([
                    makeRow("wide-id", "Readable project", "C:/work/readable", "", ["Vite"])
                ])
                setup.shell.width = 1600
                tryCompare(setup.shell, "width", 1600, 1000,
                           "Window did not reach wide viewport width")
                wait(0)
                tryVerify(function() {
                    const row = findVisual(setup.shell, "projectRow_wide-id")
                    return row !== null && row.width > 1000
                }, 1000, "Wide project row did not appear")
                const row = findVisual(setup.shell, "projectRow_wide-id")
                const name = findChild(row, "projectName_wide-id")
                const path = findChild(row, "projectPath_wide-id")
                verify(name.font.pixelSize >= 14,
                       "Project name is not readable at wide viewport width")
                verify(path.font.pixelSize >= 12,
                       "Project path is not readable at wide viewport width")
                verify(name.width < row.width * 0.5,
                       "Project column consumes excessive width instead of leaving room for Stacks")
                verify(row.height <= 56,
                       "Project row is unnecessarily tall")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_normalWidthStackBadgesAreEqualAndAdjacent() {
            let setup
            try {
                setup = createShell([
                    makeRow("badge-id", "Alpha", "C:/work/alpha", "", ["Vite", "Node"])
                ])
                const row = findVisual(setup.shell, "projectRow_badge-id")
                tryVerify(function() { return row !== null && row.width > 0 },
                          1000, "Project row did not lay out")
                const badges = []
                const descendants = [row]
                while (descendants.length) {
                    const item = descendants.pop()
                    if ((item.text === "Vite" || item.text === "Node") &&
                            item.background !== undefined)
                        badges.push(item)
                    const children = item.children || []
                    for (let i = 0; i < children.length; ++i)
                        descendants.push(children[i])
                }
                compare(badges.length, 2, "Expected both stack badges")
                compare(badges[0].width, badges[1].width,
                        "Stack badges must have equal widths")
                const first = badges[0].mapToItem(row, 0, 0)
                const second = badges[1].mapToItem(row, 0, 0)
                verify(Math.abs(first.x - second.x) <= badges[0].width + 8,
                       "Stack badges must be adjacent")
                verify(badges[0].background.color.toString() !==
                       badges[1].background.color.toString(),
                       "Different stack labels need different badge fills")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_statusPillHugsStoppedLabelAndUsesLiveDots() {
            let setup
            try {
                setup = createShell([
                    makeRow("status-id", "Alpha", "C:/work/alpha", "", ["Vite"])
                ])
                const row = findVisual(setup.shell, "projectRow_status-id")
                tryVerify(function() { return row !== null && row.width > 0 },
                          1000, "Project row did not lay out")
                const pill = findChild(row, "projectStatus_status-id")
                const reservedWidth = pill.width
                const dot = findChild(pill, "statusDot")
                verify(pill.background.width <= pill.contentWidth +
                       pill.leftPadding + pill.rightPadding + 24 &&
                       pill.background.width < reservedWidth,
                       "Stopped pill background must hug its label, not fill reserved status column")
                verify(dot !== null && dot.color.r > dot.color.g * 1.5 &&
                       dot.color.r > dot.color.b * 1.5,
                       "Stopped status dot must be red")
                setup.model.projects = [{
                    projectId: "status-id", name: "Alpha", path: "C:/work/alpha",
                    stackBadges: ["Vite"], instanceCount: 2, status: "running",
                    lastRun: null, instanceName: "web api"
                }]
                let previousOpacity = dot.opacity
                tryVerify(function() {
                    const runningPill = findChild(
                        findVisual(setup.shell, "projectRow_status-id"),
                        "projectStatus_status-id")
                    const runningDot = runningPill && findChild(runningPill, "statusDot")
                    return runningDot !== null && runningDot !== undefined &&
                           runningDot.color.g > runningDot.color.r * 1.3 &&
                           runningDot.color.g > runningDot.color.b &&
                           Math.abs(runningDot.opacity - previousOpacity) > 0.05
                }, 1500, "Running status dot must be green and change opacity while pulsing")
                const runningPill = findChild(
                    findVisual(setup.shell, "projectRow_status-id"),
                    "projectStatus_status-id")
                compare(runningPill.text.toLowerCase(), "running",
                        "Running status label must preserve its meaning")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_stackBadgesStayWithinStacksColumnAcrossWidths() {
            let setup
            try {
                setup = createShell([
                    makeRow("stack-bounds-id", "Alpha", "C:/work/alpha", "",
                            ["Vite", "Node", "Expo", "Unknown"])
                ])
                const widths = [760, 1100, 1600]
                const row = findVisual(setup.shell, "projectRow_stack-bounds-id")
                tryVerify(function() { return row !== null && row.width > 0 },
                          1000, "Project row did not initially lay out")
                for (let widthIndex = 0; widthIndex < widths.length; ++widthIndex) {
                    const width = widths[widthIndex]
                    const previousRowWidth = row.width
                    const growing = width > setup.shell.width
                    setup.shell.width = width
                    tryCompare(setup.shell, "width", width, 1000,
                               "Window did not reach " + width + "px")
                    tryVerify(function() {
                        return growing ? row.width > previousRowWidth
                                        : row.width < previousRowWidth
                    }, 1000, "Project row width did not follow window resize to " + width + "px")
                    const instances = findChild(row, "projectInstanceCount_stack-bounds-id")
                    const stackBadges = []
                    const pending = [row]
                    while (pending.length) {
                        const item = pending.pop()
                        if (["Vite", "Node", "Expo", "Unknown", "+3"].includes(item.text) &&
                                item.background !== undefined)
                            stackBadges.push(item)
                        const children = item.children || []
                        for (let i = 0; i < children.length; ++i)
                            pending.push(children[i])
                    }
                    verify(stackBadges.length > 0,
                           "No stack badges shown at " + width + "px")
                    let rightmostBadge = 0
                    for (let i = 0; i < stackBadges.length; ++i) {
                        const point = stackBadges[i].mapToItem(row, 0, 0)
                        rightmostBadge = Math.max(rightmostBadge,
                                                  point.x + stackBadges[i].width)
                    }
                    const instancesPoint = instances.mapToItem(row, 0, 0)
                    verify(rightmostBadge <= instancesPoint.x - 6,
                           "Stack badge overlaps Instances column at " + width +
                           "px: badge right=" + rightmostBadge +
                           ", Instances x=" + instancesPoint.x)
                    if (width === 760) {
                        verify(stackBadges.some(function(badge) { return badge.text === "+3" }),
                               "Compact overflow badge must identify the three hidden stacks")
                    } else {
                        const shown = stackBadges.map(function(badge) { return badge.text })
                        for (const label of ["Vite", "Node", "Expo", "Unknown"])
                            verify(shown.includes(label),
                                   "Wide table omitted stack badge " + label)
                    }
                }
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_wideHeadersAlignWithTheirRowColumns() {
            let setup
            try {
                setup = createShell([
                    makeRow("header-align-id", "Alpha", "C:/work/alpha", "",
                            ["Vite", "Node"])
                ])
                const row = findVisual(setup.shell, "projectRow_header-align-id")
                tryVerify(function() { return row !== null && row.width > 0 },
                          1000, "Wide project row did not initially lay out")
                const previousRowWidth = row.width
                setup.shell.width = 1600
                tryCompare(setup.shell, "width", 1600, 1000,
                           "Window did not reach wide viewport width")
                tryVerify(function() { return row.width > previousRowWidth },
                          1000, "Wide project row width did not follow window resize")

                function findTextItem(root, text, hasBackground) {
                    const pending = [root]
                    while (pending.length) {
                        const item = pending.pop()
                        if (item.text === text &&
                                (!hasBackground || item.background !== undefined))
                            return item
                        const children = item.children || []
                        for (let i = 0; i < children.length; ++i)
                            pending.push(children[i])
                    }
                    return null
                }

                const headers = {}
                for (const label of ["Stacks", "Instances", "Last run", "Actions"]) {
                    headers[label] = findTextItem(setup.shell.contentItem, label)
                    verify(headers[label] !== null, "Missing " + label + " table header")
                }
                const firstBadge = findTextItem(row, "Vite", true)
                const rowColumns = {
                    "Stacks": firstBadge,
                    "Instances": findChild(row, "projectInstanceCount_header-align-id"),
                    "Last run": findChild(row, "projectLastRun_header-align-id"),
                    "Actions": findChild(row, "runProjectButton")
                }
                for (const label of Object.keys(rowColumns)) {
                    const headerX = headers[label].mapToItem(setup.shell.contentItem, 0, 0).x
                    const rowX = rowColumns[label].mapToItem(setup.shell.contentItem, 0, 0).x
                    verify(Math.abs(headerX - rowX) <= 6,
                           label + " header and row column starts differ by more than 6px: " +
                           headerX + " vs " + rowX)
                }
            } finally {
                cleanupSetup(setup)
            }
        }
    }
}

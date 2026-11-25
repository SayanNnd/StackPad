import QtQuick
import QtQuick.Controls
import QtQuick.Templates as T
import QtTest
import StackPad as SP

Item {
    id: testRoot
    width: 640
    height: 480
    visible: true

    Component {
        id: detailProjectComponent
        QtObject {
            property string name: ""
            property string status: "stopped"
            property var instances: []
            property var cpuPercent: 0
            property var memoryBytes: 0
        }
    }

    Component {
        id: fakeProjectListComponent
        Item {
            property var projects: [
                { projectId: "alpha-id", name: "Alpha project", path: "C:/work/alpha",
                  stackBadges: ["Vite"], instanceCount: 1, status: "stopped",
                  lastRun: "", runningCount: 0, cpuPercent: 0, memoryBytes: 0 },
                { projectId: "beta-id", name: "Beta project", path: "C:/work/beta",
                  stackBadges: ["Node"], instanceCount: 1, status: "stopped",
                  lastRun: "", runningCount: 0, cpuPercent: 0, memoryBytes: 0 }
            ]
            property string searchText: ""
            property string selectedProjectId: ""
            property var projectDetail: null
            property int totalCount: projects.length
            property bool busy: false
            property string errorText: ""
            property int runningCount: 0
            property real cpuPercent: 0
            property double memoryBytes: 0
            property string runCalledId: ""
            property string stopCalledId: ""
            function runProject(id) { runCalledId = id }
            function stopProject(id) { stopCalledId = id }
            function selectProject(id) {
                selectedProjectId = id
                const row = projects.find(function(project) {
                    return project.projectId === id
                })
                projectDetail = detailProjectComponent.createObject(testRoot, {
                    name: row ? row.name : ""
                })
            }
            function closeProjectDetail() { projectDetail = null }
        }
    }

    TestCase {
        name: "MainShell"
        when: windowShown

        function createMain() {
            const component = Qt.createComponent(
                        "qrc:/qt/qml/StackPad/app/qml/Main.qml")
            tryCompare(component, "status", Component.Ready, 3000,
                       "Main.qml did not load: " + component.errorString())
            const shell = component.createObject(null)
            verify(shell !== null, "Main.qml failed to create")
            tryCompare(shell, "visible", true, 3000,
                       "Main window did not become visible")
            return shell
        }

        function descendants(item) {
            let result = []
            const children = item.children || []
            for (let i = 0; i < children.length; ++i) {
                result.push(children[i])
                result = result.concat(descendants(children[i]))
            }
            return result
        }

        function test_nativeWindowAndProjectsOnlySidebar() {
            const shell = createMain()
            try {
                verify(shell instanceof Window, "Main.qml root must be a native Window")
                verify((shell.flags & Qt.FramelessWindowHint) === 0,
                       "Main window must retain native Windows controls")

                const projects = findChild(shell, "projectsNavButton")
                verify(projects !== null, "Projects sidebar destination is missing")
                compare(projects.Accessible.name, "Projects",
                        "Projects destination must have accessible name Projects")
                verify(projects.enabled, "Projects destination must be enabled")
                const destinations = descendants(shell.contentItem).filter(function(item) {
                    return item.objectName.endsWith("NavButton") && item.enabled
                })
                compare(destinations.length, 1,
                        "Projects must be the only enabled sidebar destination")
                verify(findChild(shell, "logsNavButton") === null,
                       "Logs must not be a sidebar destination")
                verify(findChild(shell, "settingsNavButton") === null,
                       "Settings must not be a sidebar destination")
            } finally {
                shell.destroy()
            }
        }

        function test_oneSearchFieldAndCtrlKFocus() {
            const shell = createMain()
            try {
                const fields = descendants(shell.contentItem).filter(function(item) {
                    return item instanceof T.TextField
                })
                compare(fields.length, 1,
                        "Shell must expose exactly one actual search TextField")
                const search = fields[0]
                compare(search.objectName, "searchField",
                        "Search field must have stable objectName searchField")
                verify(search.visible && search.enabled,
                       "Project search field must be available")

                shell.requestActivate()
                tryCompare(shell, "active", true, 1000,
                           "Main window did not activate")
                search.focus = false
                keyClick(Qt.Key_K, Qt.ControlModifier, 0)
                tryCompare(search, "activeFocus", true, 1000,
                           "Ctrl+K did not focus the project search field")
                search.text = "instance name"
                compare(shell.searchText, "instance name",
                        "Shell searchText must mirror field edits")
            } finally {
                shell.destroy()
            }
        }

        function test_footerStartsWithHonestZeroAggregates() {
            const shell = createMain()
            try {
                const running = findChild(shell, "runningCountValue")
                const cpu = findChild(shell, "cpuValue")
                const memory = findChild(shell, "memoryValue")
                verify(running !== null, "Running-count footer value is missing")
                verify(cpu !== null, "CPU footer value is missing")
                verify(memory !== null, "Memory footer value is missing")
                compare(Number(running.text), 0, "Running count must start at zero")
                compare(Number(cpu.text), 0, "Total CPU must start at zero")
                compare(Number(memory.text), 0, "Memory must start at zero")
            } finally {
                shell.destroy()
            }
        }

        function test_projectQuickActionsAndFooterUsePublicValues() {
            const model = fakeProjectListComponent.createObject(testRoot)
            verify(model !== null, "Fake project-list model failed to create")
            const shell = createMain()
            try {
                shell.width = 1100
                shell.height = 720
                model.projects = [
                    { projectId: "alpha-id", name: "Alpha project", path: "C:/work/alpha",
                      stackBadges: ["Vite"], instanceCount: 1, status: "stopped",
                      lastRun: "", runningCount: 0, cpuPercent: 0, memoryBytes: 0 },
                    { projectId: "beta-id", name: "Beta project", path: "C:/work/beta",
                      stackBadges: ["Node"], instanceCount: 1, status: "running",
                      lastRun: "", runningCount: 1, cpuPercent: 12.5, memoryBytes: 1048576 }
                ]
                model.runningCount = 1
                model.cpuPercent = 12.5
                model.memoryBytes = 1048576
                shell.projectList = model

                let alphaRow = null
                let betaRow = null
                tryVerify(function() {
                    alphaRow = descendants(shell.contentItem).find(function(item) {
                        return item.objectName === "projectRow_alpha-id"
                    }) || null
                    betaRow = descendants(shell.contentItem).find(function(item) {
                        return item.objectName === "projectRow_beta-id"
                    }) || null
                    return alphaRow !== null && betaRow !== null
                }, 1000, "Project rows did not appear")
                const run = findChild(alphaRow, "runProjectButton")
                const stop = findChild(betaRow, "stopProjectButton")
                verify(run !== null && run.enabled, "Stopped project Run action must be enabled")
                verify(stop !== null && stop.enabled, "Running project Stop action must be enabled")
                mouseClick(run)
                mouseClick(stop)
                compare(model.runCalledId, "alpha-id",
                        "Run action must target its row's stable project ID")
                compare(model.stopCalledId, "beta-id",
                        "Stop action must target its row's stable project ID")

                const running = findChild(shell, "runningCountValue")
                const cpu = findChild(shell, "cpuValue")
                const memory = findChild(shell, "memoryValue")
                tryCompare(running, "text", "1")
                compare(Number(cpu.text), 12.5)
                compare(Number(memory.text), 1)
                model.runningCount = 2
                model.cpuPercent = 37.5
                model.memoryBytes = 2 * 1048576
                tryCompare(running, "text", "2")
                tryVerify(function() { return Number(cpu.text) === 37.5 })
                tryVerify(function() { return Number(memory.text) === 2 })
            } finally {
                shell.destroy()
                model.destroy()
            }
        }

        function test_projectRowsNavigateToCorrectDetailAndBack() {
            const model = fakeProjectListComponent.createObject(testRoot)
            verify(model !== null, "Fake project-list model failed to create")
            const shell = createMain()
            try {
                shell.width = 1100
                shell.height = 720
                shell.projectList = model

                function openAndCheck(id, expectedName) {
                    let openButton = null
                    tryVerify(function() {
                        openButton = descendants(shell.contentItem).find(function(item) {
                            return item.objectName === "openProjectButton_" + id
                        }) || null
                        return openButton !== null && openButton.visible
                    }, 1000, "Missing accessible project open control for " + id)
                    mouseClick(openButton)
                    tryVerify(function() {
                        const name = findChild(shell, "projectName")
                        return name !== null && name.visible &&
                               String(name.text).includes(expectedName)
                    }, 1000, "Project detail did not show " + expectedName)
                    compare(model.selectedProjectId, id,
                            "Opening a row must select its project ID")
                }

                openAndCheck("alpha-id", "Alpha project")
                mouseClick(findChild(shell, "projectsNavButton"))
                tryCompare(model, "projectDetail", null, 1000,
                           "Projects navigation must close the current detail")
                openAndCheck("alpha-id", "Alpha project")
                mouseClick(findChild(shell, "projectsNavButton"))
                tryCompare(model, "projectDetail", null, 1000,
                           "Projects navigation must close the reopened detail")
                openAndCheck("beta-id", "Beta project")
            } finally {
                shell.destroy()
                model.destroy()
            }
        }
    }
}

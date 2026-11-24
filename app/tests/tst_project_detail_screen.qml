import QtQuick
import QtQuick.Controls
import QtTest
import StackPad

Item {
    id: testRoot
    width: 1000
    height: 720
    visible: true

    Component {
        id: fakeProjectComponent
        Item {
            property string name: "Alpha"
            property string status: "stopped"
            property var instances: instanceRows
            property var cpuPercent: 12.5
            property var memoryBytes: 1048576
            property var uptimeSeconds: 65
            property bool busy: false
            property string errorText: ""
            property int runAllCalls: 0
            property int stopAllCalls: 0
            property var instanceActions: []
            property var portActions: []
            property var logActions: []
            property var createdLogViewModels: []
            property string openedLogId: ""

            ListModel {
                id: instanceRows
                ListElement {
                    instanceId: "web-id"
                    name: "web"
                    stack: "Vite"
                    command: "npm run dev"
                    state: "running"
                    port: 43127
                    logPath: "saved.log"
                    cpuPercent: 12.5
                    memoryBytes: 1048576
                }
                ListElement {
                    instanceId: "api-id"
                    name: "api"
                    stack: "Node"
                    command: "node server.js"
                    state: "stopped"
                    logPath: ""
                    cpuPercent: 0
                    memoryBytes: 0
                }
            }

            ListModel {
                id: webLogLines
                ListElement {
                    timestamp: "12:00:00"
                    stream: "stdout"
                    text: "server ready"
                    errorLooking: false
                }
            }
            ListModel {
                id: apiLogLines
                ListElement {
                    timestamp: "12:00:01"
                    stream: "stderr"
                    text: "database unavailable"
                    errorLooking: true
                }
            }

            function runAll() { runAllCalls++ }
            function stopAll() { stopAllCalls++ }
            function startInstance(id) { instanceActions.push({ action: "start", id: id }) }
            function stopInstance(id) { instanceActions.push({ action: "stop", id: id }) }
            function restartInstance(id) { instanceActions.push({ action: "restart", id: id }) }
            function openPort(id) { portActions.push(id) }
            function createLogViewModel(id) {
                createdLogViewModels.push(id)
                return fakeLogViewModelComponent.createObject(testRoot, {
                    instanceId: id,
                    lines: id === "api-id" ? apiLogLines : webLogLines
                })
            }
            function openLog(id) { logActions.push(id); openedLogId = id }
        }
    }

    Component {
        id: fakeLogViewModelComponent
         QtObject {
            property string instanceId: ""
            property string searchText: ""
            property bool errorsOnly: false
             property bool autoScroll: true
             property int autoScrollCalls: 0
             property var lines: null
            property int deleteLaterCalls: 0
            function setSearchText(text) { searchText = text }
            function setErrorsOnly(value) { errorsOnly = value }
             function setAutoScroll(value) { autoScrollCalls++; autoScroll = value }
            function clear() {}
            function deleteLater() { deleteLaterCalls++ }
        }
    }

    TestCase {
        name: "ProjectDetailScreen"
        when: windowShown

        function createScreen() {
            const component = Qt.createComponent(
                        "qrc:/qt/qml/StackPad/app/qml/ProjectDetail.qml")
            tryVerify(function() {
                return component.status !== Component.Loading
            }, 3000, "ProjectDetail.qml component did not settle")
            if (component.status !== Component.Ready) {
                fail("Standalone ProjectDetail.qml unavailable: " +
                     component.errorString())
                return null
            }
            const project = fakeProjectComponent.createObject(testRoot)
            verify(project !== null, "Fake project view-model failed to create")
            const screen = createTemporaryObject(component, testRoot, {
                width: 1000, height: 720, project: project
            })
            verify(screen !== null, "ProjectDetail.qml failed to create")
            verify(screen.project !== undefined,
                   "ProjectDetail must expose the project injection property")
            return { screen: screen, project: project }
        }

        function cleanupSetup(setup) {
            if (setup) {
                setup.screen.destroy()
                setup.project.destroy()
            }
        }

        function visual(screen, name) {
            return findChild(screen, name)
        }

        function test_headerStatusAndAggregateStatsReflectProject() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                verify(visual(setup.screen, "projectName").text.includes("Alpha"),
                       "Header must show project name")
                compare(visual(setup.screen, "projectStatus").text.toLowerCase(), "stopped",
                        "Header must show project status")
                verify(visual(setup.screen, "projectCpuStat").text.includes("12.5"),
                       "CPU stat card must show the aggregate CPU value")
                verify(visual(setup.screen, "projectMemoryStat").text.includes("1 MB") ||
                       visual(setup.screen, "projectMemoryStat").text.includes("1 MiB"),
                       "Memory stat card must format 1048576 bytes as 1 MB or 1 MiB")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_aggregateMetricsDistinguishUnavailableFromZero() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                setup.project.cpuPercent = undefined
                setup.project.memoryBytes = undefined
                tryCompare(visual(setup.screen, "projectCpuStat"), "text", "—")
                tryCompare(visual(setup.screen, "projectMemoryStat"), "text", "—")

                setup.project.cpuPercent = 0
                setup.project.memoryBytes = 0
                tryCompare(visual(setup.screen, "projectCpuStat"), "text", "0%")
                const memory = visual(setup.screen, "projectMemoryStat")
                tryVerify(function() {
                    return memory.text === "0 MB" || memory.text === "0 MiB"
                }, 1000, "A sampled zero memory value must render as zero, not unavailable")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_uptimeStatFormatsDurationAndUnavailableState() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                const uptime = visual(setup.screen, "projectUptimeStat")
                verify(uptime !== null, "Project uptime stat must be visible")
                tryCompare(uptime, "text", "1m 5s")
                setup.project.uptimeSeconds = undefined
                tryCompare(uptime, "text", "—")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_portLinkUsesStableIdAndOnlyExistsForPortRows() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                const web = visual(setup.screen, "instanceRow_web-id")
                const portLink = findChild(web, "instancePortLink_web-id")
                verify(portLink !== null && portLink.visible,
                       "Explicit valid port must show an accessible port link")
                verify(portLink.text.includes("43127"), "Port link must display the port")
                mouseClick(portLink)
                compare(setup.project.portActions.length, 1)
                compare(setup.project.portActions[0], "web-id",
                        "Port link must invoke openPort with stable instance ID")

                const api = visual(setup.screen, "instanceRow_api-id")
                verify(findChild(api, "instancePortLink_api-id") === null,
                       "Instance without explicit port must not show a port link")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_runAllAndStopAllCallProjectActions() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                mouseClick(visual(setup.screen, "runAllButton"))
                compare(setup.project.runAllCalls, 1)
                setup.project.status = "running"
                mouseClick(visual(setup.screen, "stopAllButton"))
                compare(setup.project.stopAllCalls, 1)
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_startingProjectAndInstanceCannotBeStartedAgain() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                setup.project.status = "starting"
                const runAll = visual(setup.screen, "runAllButton")
                verify(runAll === null || !runAll.enabled,
                       "Run all must be unavailable while project is starting")
                if (runAll !== null && runAll.enabled)
                    mouseClick(runAll)
                compare(setup.project.runAllCalls, 0,
                        "Starting project must not receive another runAll action")

                setup.project.status = "running"
                setup.project.instances.setProperty(1, "state", "starting")
                const api = visual(setup.screen, "instanceRow_api-id")
                const start = api === null ? null :
                    findChild(api, "startInstanceButton_api-id")
                verify(start !== null && !start.enabled,
                       "Start must be unavailable while that instance is starting")
                if (start !== null && start.enabled)
                    mouseClick(start)
                compare(setup.project.instanceActions.length, 0,
                        "Starting instance must not receive another start action")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_instanceRowsAndActionsUseTheirOwnStableIds() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                const web = visual(setup.screen, "instanceRow_web-id")
                const api = visual(setup.screen, "instanceRow_api-id")
                verify(web !== null && web.visible, "First instance row must be visible")
                verify(api !== null && api.visible, "Second instance row must be visible")
                verify(findChild(web, "instanceName_web-id").text.includes("web"))
                verify(findChild(api, "instanceName_api-id").text.includes("api"))

                mouseClick(findChild(web, "restartInstanceButton_web-id"))
                compare(setup.project.instanceActions.length, 1)
                compare(setup.project.instanceActions[0].action, "restart")
                compare(setup.project.instanceActions[0].id, "web-id")
                mouseClick(findChild(web, "stopInstanceButton_web-id"))
                compare(setup.project.instanceActions.length, 2)
                compare(setup.project.instanceActions[1].action, "stop")
                compare(setup.project.instanceActions[1].id, "web-id")
                mouseClick(findChild(api, "startInstanceButton_api-id"))
                compare(setup.project.instanceActions.length, 3)
                compare(setup.project.instanceActions[2].action, "start")
                compare(setup.project.instanceActions[2].id, "api-id")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_failedInstanceStatusAndLogTintStayScopedToInstance() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                setup.project.instances.setProperty(1, "state", "failed")

                const apiStatus = visual(setup.screen, "instanceStatus_api-id")
                const webStatus = visual(setup.screen, "instanceStatus_web-id")
                verify(apiStatus !== null, "API status pill must have a stable discoverable objectName")
                verify(webStatus !== null, "Web status pill must have a stable discoverable objectName")
                compare(apiStatus.text.toLowerCase(), "failed")
                compare(apiStatus.color, Theme.failedText)
                compare(apiStatus.background.color, Theme.failed)
                compare(webStatus.text.toLowerCase(), "running")
                compare(webStatus.color, Theme.runningText)
                compare(webStatus.background.color, Theme.running)

                mouseClick(visual(setup.screen, "instanceLogsButton_api-id"))
                const panel = visual(setup.screen, "logsPanel")
                verify(panel !== null, "Selecting API Logs must show the LogsPanel")
                const apiLine = visual(panel, "logLine_0")
                verify(apiLine !== null && apiLine.text.includes("database unavailable"),
                       "API Logs must show its failure output")
                compare(apiLine.color, Theme.failedText)

                mouseClick(visual(setup.screen, "instanceLogsButton_web-id"))
                const webLine = visual(panel, "logLine_0")
                verify(webLine !== null && webLine.text.includes("server ready"),
                       "Web Logs must show its healthy output")
                compare(webLine.color, Theme.text,
                        "Healthy web output must not inherit API error tint")
                compare(setup.project.instanceActions.length, 0,
                        "Showing failure status and logs must not invoke instance run actions")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_instanceLogsViewUsesStableIdAndOpensItsSavedLog() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                const webButton = visual(setup.screen, "instanceLogsButton_web-id")
                const apiButton = visual(setup.screen, "instanceLogsButton_api-id")
                verify(webButton !== null && apiButton !== null,
                       "Each instance must expose its own Logs view")
                mouseClick(apiButton)
                compare(setup.project.createdLogViewModels, ["api-id"])
                mouseClick(webButton)
                compare(setup.project.createdLogViewModels, ["api-id", "web-id"])

                const panel = visual(setup.screen, "logsPanel")
                verify(panel !== null, "Selecting Logs must show the LogsPanel")
                compare(panel.logViewModel.instanceId, "web-id")
                compare(panel.logAvailable, true,
                        "A saved log path must enable the panel's Open log action")
                mouseClick(visual(panel, "openLogButton"))
                compare(setup.project.logActions, ["web-id"])

                mouseClick(apiButton)
                compare(panel.logViewModel.instanceId, "api-id")
                compare(panel.logAvailable, false,
                        "Missing saved log path must disable the Open log action")
                setup.project.instances.setProperty(1, "logPath", "saved-api.log")
                tryCompare(panel, "logAvailable", true,
                           1000, "A live saved log path update must enable the Open log action")
                verify(visual(panel, "openLogButton").enabled)
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_splitLogsKeepViewersIndependentAndDoNotChangeRunOwnership() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                const apiButton = visual(setup.screen, "instanceLogsButton_api-id")
                const webButton = visual(setup.screen, "instanceLogsButton_web-id")
                mouseClick(apiButton)
                const primary = visual(setup.screen, "logsPanel")
                verify(primary !== null, "Selecting Logs must open the primary viewer")
                const primaryViewModel = primary.logViewModel
                compare(primaryViewModel.instanceId, "api-id")

                const splitButton = visual(setup.screen, "splitLogsButton")
                verify(splitButton !== null,
                       "Project detail must expose a split-view toggle")
                if (splitButton === null)
                    return
                mouseClick(splitButton)
                mouseClick(webButton)

                const secondary = visual(setup.screen, "secondaryLogsPanel")
                verify(secondary !== null && secondary.visible,
                       "Split view must show a second log panel")
                if (secondary === null)
                    return
                compare(primary.logViewModel.instanceId, "api-id",
                        "Selecting the second instance must retain the primary viewer")
                compare(secondary.logViewModel.instanceId, "web-id")
                verify(primary.x + primary.width <= secondary.x ||
                       secondary.x + secondary.width <= primary.x,
                       "Split log panels must be side by side without overlap")
                verify(Math.abs(primary.y - secondary.y) < 2,
                        "Side-by-side panels must share a row")
                verify(primary.x >= 0 && secondary.x >= 0 &&
                       primary.x + primary.width <= setup.screen.width + 1 &&
                       secondary.x + secondary.width <= setup.screen.width + 1,
                       "Side-by-side panels must fit within the detail screen")
                mouseClick(visual(secondary, "openLogButton"))
                compare(setup.project.logActions, ["web-id"],
                        "Secondary Open log action must target its own instance")

                testRoot.width = 1440
                testRoot.height = 900
                setup.screen.width = 1440
                setup.screen.height = 900
                tryVerify(function() {
                    return primary.visible && secondary.visible &&
                           (primary.x + primary.width <= secondary.x ||
                            secondary.x + secondary.width <= primary.x) &&
                           primary.x >= 0 && secondary.x >= 0 &&
                           primary.y >= 0 && secondary.y >= 0 &&
                           primary.x + primary.width <= setup.screen.width + 1 &&
                           secondary.x + secondary.width <= setup.screen.width + 1 &&
                           primary.y + primary.height <= setup.screen.height + 1 &&
                           secondary.y + secondary.height <= setup.screen.height + 1 &&
                           Math.abs(primary.y - secondary.y) < 2
                }, 3000,
                   "Both log panels must remain side by side, in bounds, and on the same row at 1440x900")

                const primarySearch = visual(primary, "logSearchField")
                const secondarySearch = visual(secondary, "logSearchField")
                primarySearch.text = "api only"
                secondarySearch.text = "web only"
                compare(primaryViewModel.searchText, "api only")
                compare(secondary.logViewModel.searchText, "web only")
                mouseClick(visual(secondary, "errorsOnlyButton"))
                compare(secondary.logViewModel.errorsOnly, true)
                compare(primaryViewModel.errorsOnly, false)
                const primaryAutoScroll = visual(primary, "autoScrollButton")
                verify(primaryAutoScroll !== null,
                       "Primary viewer must expose its auto-scroll control")
                if (primaryAutoScroll === null)
                    return
                verify(primaryAutoScroll.visible && primaryAutoScroll.enabled &&
                       primaryAutoScroll.width > 0 && primaryAutoScroll.height > 0,
                       "Primary auto-scroll control must be visible, enabled, and sized")
                tryVerify(function() {
                    if (primary.width <= 0)
                        return false
                    const position = primaryAutoScroll.mapToItem(primary, 0, 0)
                    return position.x >= 0 &&
                           position.x + primaryAutoScroll.width <= primary.width + 1
                }, 3000,
                   "Primary auto-scroll control must fit within the primary panel")
                compare(primary.logViewModel, primaryViewModel,
                        "Primary control must belong to the primary viewer model")
                mouseClick(primaryAutoScroll,
                           primaryAutoScroll.width / 2,
                           primaryAutoScroll.height / 2)
                compare(primaryViewModel.autoScrollCalls, 1,
                        "Clicking auto-scroll must deliver one model setter call")
                tryCompare(primaryViewModel, "autoScroll", false)
                compare(secondary.logViewModel.autoScroll, true)

                const secondaryViewModel = secondary.logViewModel
                mouseClick(splitButton)
                verify(!secondary.visible,
                       "Turning split view off must release/hide the secondary viewer")
                compare(secondaryViewModel.deleteLaterCalls, 1,
                        "Exiting split view must release the secondary viewer model")
                compare(primaryViewModel.deleteLaterCalls, 0,
                        "Exiting split view must retain the primary viewer model")
                compare(primary.logViewModel, primaryViewModel,
                        "Exiting split view must retain the primary viewer")
                compare(primary.logViewModel.instanceId, "api-id")
                compare(setup.project.runAllCalls, 0)
                compare(setup.project.stopAllCalls, 0)
                compare(setup.project.instanceActions.length, 0,
                        "Log viewer controls must not change instance run/session ownership")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_errorTextIsVisible() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                setup.project.errorText = "Could not stop instance"
                const error = visual(setup.screen, "projectError")
                tryVerify(function() {
                    return error !== null && error.visible &&
                        error.text.includes("Could not stop instance")
                }, 1000, "Project action error must be visible")
            } finally {
                cleanupSetup(setup)
            }
        }
    }
}

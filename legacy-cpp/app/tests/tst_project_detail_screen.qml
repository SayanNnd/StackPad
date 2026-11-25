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

        function descendantsWithText(root, wanted, found) {
            if (!root)
                return
            if (root.text === wanted)
                found.push(root)
            for (const child of root.children || [])
                descendantsWithText(child, wanted, found)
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

        function test_projectActionTracksStatusAndKeepsFixedWidth() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                const action = visual(setup.screen, "projectActionButton")
                verify(action !== null, "Project must expose one dynamic action")
                if (action === null)
                    return
                const width = action.width
                compare(action.text, "Run all")
                mouseClick(action)
                compare(setup.project.runAllCalls, 1)
                setup.project.status = "running"
                tryCompare(action, "text", "Stop all")
                compare(action.width, width, "Project action width must not change with label")
                mouseClick(action)
                compare(setup.project.stopAllCalls, 1)
                setup.project.status = "stopped"
                tryCompare(action, "text", "Run all")
                compare(action.width, width)
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_startAndStopDispatchStableInstanceIds() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                mouseClick(visual(setup.screen, "startInstanceButton_api-id"))
                compare(setup.project.instanceActions[0].action, "start")
                compare(setup.project.instanceActions[0].id, "api-id")
                mouseClick(visual(setup.screen, "stopInstanceButton_web-id"))
                compare(setup.project.instanceActions[1].action, "stop")
                compare(setup.project.instanceActions[1].id, "web-id")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_fractionalInstanceMetricsUseOneDecimalPlace() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                setup.project.instances.setProperty(0, "cpuPercent", 12.56)
                setup.project.instances.setProperty(0, "memoryBytes", 1572864)
                setup.project.cpuPercent = 12.56
                setup.project.memoryBytes = 1572864
                const row = visual(setup.screen, "instanceRow_web-id")
                const instanceCpu = []
                descendantsWithText(row, "12.6%", instanceCpu)
                verify(instanceCpu.length > 0,
                       "Instance CPU must use one decimal place")
                const instanceMemory = []
                descendantsWithText(row, "1.5 MB", instanceMemory)
                verify(instanceMemory.length > 0,
                       "Instance memory must use one decimal place")
                compare(visual(setup.screen, "projectCpuStat").text, "12.6%")
                compare(visual(setup.screen, "projectMemoryStat").text, "1.5 MB")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_instanceColumnsStayInBoundsWithoutOverlapAtWidths() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                for (const width of [760, 1000, 1440]) {
                    setup.screen.width = width
                    tryVerify(function() {
                        const row = visual(setup.screen, "instanceRow_web-id")
                        if (!row || row.width <= 0)
                            return false
                        const layout = row.children[0]
                        let previousRight = 0
                        for (let i = 0; i < layout.children.length; ++i) {
                            const child = layout.children[i]
                            if (!child.visible || child.width <= 0)
                                continue
                            if (child.x + 1 < previousRight ||
                                    child.x < -1 || child.x + child.width > row.width + 1)
                                return false
                            previousRight = child.x + child.width
                        }
                        return true
                    }, 3000, "Instance columns must remain ordered and within row at " + width)
                }
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_tableHeadingsMeetMinimumReadableSize() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                for (const heading of ["INSTANCE", "STACK", "STATUS", "COMMAND",
                                       "CPU", "MEMORY", "ACTIONS"]) {
                    const matches = []
                    descendantsWithText(setup.screen, heading, matches)
                    verify(matches.length > 0, "Missing table heading: " + heading)
                    verify(matches[0].font.pixelSize >= 12,
                           heading + " heading must use at least 12px type")
                }
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_instanceActionLabelsFitTheirSlotsAtMinimumWidth() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                setup.screen.width = 760
                let diagnostic = "layout condition not evaluated"
                tryVerify(function() {
                    const buttons = [
                        visual(setup.screen, "instancePortLink_web-id"),
                        visual(setup.screen, "restartInstanceButton_web-id"),
                        visual(setup.screen, "stopInstanceButton_web-id"),
                        visual(setup.screen, "instanceLogsButton_web-id"),
                        visual(setup.screen, "startInstanceButton_api-id"),
                        visual(setup.screen, "stopInstanceButton_api-id"),
                        visual(setup.screen, "instanceLogsButton_api-id")
                    ]
                    const names = [
                        "instancePortLink_web-id",
                        "restartInstanceButton_web-id",
                        "stopInstanceButton_web-id",
                        "instanceLogsButton_web-id",
                        "startInstanceButton_api-id",
                        "stopInstanceButton_api-id",
                        "instanceLogsButton_api-id"
                    ]
                    const metrics = buttons.map((button, index) => {
                        const content = button && button.contentItem
                        return names[index] + "{width=" + (button ? button.width : "missing") +
                            ",height=" + (button ? button.height : "missing") +
                            ",contentWidth=" + (content ? content.width : "missing") +
                            ",contentHeight=" + (content ? content.height : "missing") +
                            ",implicitWidth=" + (button ? button.implicitWidth : "missing") +
                            ",implicitHeight=" + (button ? button.implicitHeight : "missing") + "}"
                    }).join("; ")
                    const fail = condition => {
                        diagnostic = condition + "; buttons: " + metrics
                        console.warn(diagnostic)
                        return false
                    }
                    for (let i = 0; i < buttons.length; ++i) {
                        const button = buttons[i]
                        if (!button)
                            return fail(names[i] + " missing")
                        if (!button.visible)
                            return fail(names[i] + " hidden")
                    }
                    const webGroup = buttons[2].parent
                    const apiGroup = buttons[5].parent
                    if (!webGroup || !apiGroup)
                        return fail("group containment: action group missing")
                    if (webGroup.x + webGroup.width > webGroup.parent.width + 1)
                        return fail("group containment: web action group exceeds parent")
                    if (apiGroup.x + apiGroup.width > apiGroup.parent.width + 1)
                        return fail("group containment: api action group exceeds parent")
                    const contained = (button, group) => {
                        const point = button.mapToItem(group, 0, 0)
                        return point.x >= -1 &&
                            point.y >= -1 && point.x + button.width <= group.width + 1 &&
                            point.y + button.height <= group.height + 1
                    }
                    for (let i = 0; i < buttons.length; ++i) {
                        const group = i < 4 ? webGroup : apiGroup
                        if (!contained(buttons[i], group))
                            return fail("group containment: " + names[i] + " outside " +
                                        (i < 4 ? "web" : "api") + " action group")
                    }
                    for (let i = 0; i < buttons.length; ++i) {
                        const button = buttons[i]
                        const content = button.contentItem
                        if (button.width <= 0 || !content || content.width <= 0 ||
                                content.implicitWidth > content.width + 1)
                            return fail("width: " + names[i] + " content exceeds slot")
                        if (button.height <= 0 || content.height > button.height + 1)
                            return fail("height: " + names[i] + " content exceeds slot")
                    }
                    diagnostic = ""
                    return true
                }, 3000,
                   "Start/Stop/Logs/Open labels must fit without clipping at 760px; " +
                   "latest layout diagnostic is logged above")
            } finally {
                cleanupSetup(setup)
            }
        }

        function test_projectAndLogsStayWithinMinimumNormalAndReferenceWorkspaces() {
            const setup = createScreen()
            if (!setup)
                return
            const originalWidth = testRoot.width
            const originalHeight = testRoot.height
            try {
                const sizes = [
                    { width: 672, height: 414, label: "minimum (760x520 window)" },
                    { width: 1012, height: 614, label: "normal (1100x720 window)" },
                    { width: 1352, height: 794, label: "reference (1440x900 window)" }
                ]
                const panelButton = visual(setup.screen, "instanceLogsButton_web-id")
                verify(panelButton !== null, "Web instance Logs action must exist")
                mouseClick(panelButton)

                for (const size of sizes) {
                    const previousTableWidth =
                        visual(setup.screen, "instancesList").width
                    testRoot.width = size.width
                    testRoot.height = size.height
                    setup.screen.width = size.width
                    setup.screen.height = size.height
                    wait(0)
                    tryVerify(function() {
                        const table = visual(setup.screen, "instancesList")
                        return testRoot.width === size.width &&
                            testRoot.height === size.height &&
                            setup.screen.width === size.width &&
                            setup.screen.height === size.height &&
                            table && table.width > 0 &&
                            table.width !== previousTableWidth
                    }, 1000, "Workspace and table geometry must update at " + size.label +
                       ": root=" + testRoot.width + "x" + testRoot.height +
                       ", screen=" + setup.screen.width + "x" + setup.screen.height +
                       ", table=" + visual(setup.screen, "instancesList").width)
                    tryVerify(function() {
                        const panel = visual(setup.screen, "logsPanel")
                        const list = visual(panel, "logList")
                        return panel && panel.visible && list && list.visible
                    }, 1000, "Logs panel and list must be visible at " + size.label)

                    const items = [
                        ["project action", visual(setup.screen, "projectActionButton")],
                        ["uptime stat", visual(setup.screen, "projectUptimeStat")],
                        ["instance table", visual(setup.screen, "instancesList")],
                        ["instance row", visual(setup.screen, "instanceRow_web-id")],
                        ["row Logs action", visual(setup.screen, "instanceLogsButton_web-id")],
                        ["Logs panel", visual(setup.screen, "logsPanel")],
                        ["search field", visual(setup.screen, "logSearchField")],
                        ["log list", visual(setup.screen, "logList")]
                    ]
                    for (const [name, item] of items) {
                        verify(item !== null && item.visible,
                               name + " must be visible at " + size.label)
                        if (!item || !item.visible)
                            continue
                        const point = item.mapToItem(testRoot, 0, 0)
                        const right = point.x + item.width
                        const bottom = point.y + item.height
                        verify(item.width > 0 && item.height > 0 &&
                               point.x >= -1 && point.y >= -1 &&
                               right <= size.width + 1 && bottom <= size.height + 1,
                               name + " bounds at " + size.label + ": " +
                               "x=" + point.x + ", y=" + point.y +
                               ", width=" + item.width + ", height=" + item.height +
                               ", workspace=" + size.width + "x" + size.height +
                               ", root=" + testRoot.width + "x" + testRoot.height +
                               ", screen=" + setup.screen.width + "x" +
                               setup.screen.height)
                    }
                }
            } finally {
                testRoot.width = originalWidth
                testRoot.height = originalHeight
                cleanupSetup(setup)
            }
        }

        function test_browserOpenOnlyForRunningInstanceWithPort() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                const web = visual(setup.screen, "instancePortLink_web-id")
                verify(web !== null && web.visible && web.enabled,
                       "Running instance with valid port must expose enabled Open action")
                mouseClick(web)
                compare(setup.project.portActions, ["web-id"])
                const apiRow = visual(setup.screen, "instanceRow_api-id")
                verify(findChild(apiRow, "instancePortLink_api-id") === null,
                       "Stopped instance without port must not expose Open action")
                setup.project.instances.setProperty(1, "port", 43128)
                const stoppedOpen = visual(setup.screen, "instancePortLink_api-id")
                verify(stoppedOpen !== null && !stoppedOpen.enabled,
                       "Stopped instance must not enable browser Open action")
                mouseClick(stoppedOpen)
                compare(setup.project.portActions, ["web-id"],
                       "Stopped instance must not dispatch browser Open action")
                setup.project.instances.setProperty(1, "state", "running")
                setup.project.instances.setProperty(1, "port", 0)
                verify(visual(setup.screen, "instancePortLink_api-id") === null,
                       "Invalid port must not expose browser Open action")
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
                const projectAction = visual(setup.screen, "projectActionButton")
                verify(projectAction !== null && projectAction.visible,
                       "Project action must remain visible while project is starting")
                compare(projectAction.text, "Stop all",
                        "Starting project must not expose Run all")
                mouseClick(projectAction)
                compare(setup.project.stopAllCalls, 1,
                        "Starting project action must dispatch stopAll")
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

        function test_singleLogViewerReplacesAndRetiresPreviousModel() {
            const setup = createScreen()
            if (!setup)
                return
            try {
                const apiButton = visual(setup.screen, "instanceLogsButton_api-id")
                const webButton = visual(setup.screen, "instanceLogsButton_web-id")
                mouseClick(apiButton)
                const panel = visual(setup.screen, "logsPanel")
                verify(panel !== null, "Selecting Logs must open one viewer")
                const previous = panel.logViewModel
                compare(previous.instanceId, "api-id")
                mouseClick(webButton)
                compare(panel.logViewModel.instanceId, "web-id")
                compare(previous.deleteLaterCalls, 1,
                        "Replacing selected instance must retire previous log model")
                compare(findChild(setup.screen, "secondaryLogsPanel"), null)
                compare(findChild(setup.screen, "splitLogsButton"), null)
                compare(setup.screen.splitLogs, undefined)
                compare(setup.screen.secondaryLogViewModel, undefined)

                const selected = panel.logViewModel
                const search = visual(panel, "logSearchField")
                search.text = "web only"
                compare(selected.searchText, "web only")
                mouseClick(visual(panel, "errorsOnlyButton"))
                compare(selected.errorsOnly, true)
                compare(setup.project.instanceActions.length, 0,
                        "Log controls must not change instance run ownership")
                compare(setup.project.runAllCalls, 0)
                compare(setup.project.stopAllCalls, 0)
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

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
        id: fakeLogViewModelComponent
        Item {
            property var lines: logLines
            property string searchText: ""
            property bool errorsOnly: false
            property bool autoScroll: true
            property int clearCalls: 0
            property int searchCalls: 0
            property int errorsOnlyCalls: 0
            property int autoScrollCalls: 0

            ListModel {
                id: logLines
                ListElement {
                    timestamp: "09:37:52"
                    stream: "stdout"
                    text: "server ready"
                    errorLooking: false
                }
                ListElement {
                    timestamp: "09:37:53"
                    stream: "stderr"
                    text: "<script>plain text</script>"
                    errorLooking: true
                }
            }

            function clear() {
                clearCalls++
                logLines.clear()
            }
            function setSearchText(value) {
                searchCalls++
                searchText = value
            }
            function setErrorsOnly(value) {
                errorsOnlyCalls++
                errorsOnly = value
            }
            function setAutoScroll(value) {
                autoScrollCalls++
                autoScroll = value
            }
        }
    }

    TestCase {
        name: "LogsPanel"
        when: windowShown

        function test_controlsShareOneAccessibleToolbarRowAtSupportedWidths() {
            const component = Qt.createComponent(
                        "qrc:/qt/qml/StackPad/app/qml/LogsPanel.qml")
            tryVerify(function() { return component.status !== Component.Loading }, 3000)
            verify(component.status === Component.Ready, component.errorString())
            const logViewModel = fakeLogViewModelComponent.createObject(testRoot)
            const panel = createTemporaryObject(component, testRoot, {
                width: 760, height: 500, logViewModel: logViewModel,
                logAvailable: true
            })
            verify(panel && logViewModel)
            const controls = [
                findChild(panel, "logSearchField"),
                findChild(panel, "errorsOnlyButton"),
                findChild(panel, "clearLogsButton"),
                findChild(panel, "autoScrollButton"),
                findChild(panel, "openLogButton")
            ]
            for (let width of [760, 1000, 1440]) {
                panel.width = width
                tryVerify(function() {
                    if (controls.some(control => !control || !control.visible ||
                            !control.enabled || control.width <= 0))
                        return false
                    const positions = controls.map(control =>
                        control.mapToItem(panel, 0, 0))
                    const rowY = positions[0].y
                    return positions.every((position, index) =>
                        Math.abs(position.y - rowY) < 2 &&
                        position.x >= -1 &&
                        position.x + controls[index].width <= panel.width + 1)
                }, 2000, "Log controls must share an in-bounds row at " + width)
            }
            let openRequests = 0
            panel.openLogRequested.connect(function() { openRequests++ })
            controls[0].text = "ready"
            compare(logViewModel.searchText, "ready")
            mouseClick(controls[1])
            compare(logViewModel.errorsOnly, true)
            mouseClick(controls[2])
            compare(logViewModel.clearCalls, 1)
            mouseClick(controls[3])
            compare(logViewModel.autoScroll, false)
            mouseClick(controls[4])
            compare(openRequests, 1)
            panel.destroy()
            logViewModel.destroy()
        }

        function test_standalonePanelLogsActionsAndTailBehavior() {
            const component = Qt.createComponent(
                        "qrc:/qt/qml/StackPad/app/qml/LogsPanel.qml")
            tryVerify(function() {
                return component.status !== Component.Loading
            }, 3000, "LogsPanel.qml component did not settle")
            verify(component.status === Component.Ready,
                   "LogsPanel.qml unavailable (expected Red before implementation): " +
                   component.errorString())

            const logViewModel = fakeLogViewModelComponent.createObject(testRoot)
            verify(logViewModel !== null, "Fake LogViewModel failed to create")
            const panel = createTemporaryObject(component, testRoot, {
                width: 900, height: 600,
                logViewModel: logViewModel,
                logAvailable: false
            })
            verify(panel !== null, "LogsPanel failed to create")
            verify(panel.logViewModel === logViewModel,
                   "LogsPanel must expose the injected LogViewModel")
            verify(panel.logAvailable === false,
                   "LogsPanel must expose saved-log availability")

            const search = findChild(panel, "logSearchField")
            const errorsOnly = findChild(panel, "errorsOnlyButton")
            const clear = findChild(panel, "clearLogsButton")
            const autoScroll = findChild(panel, "autoScrollButton")
            const openLog = findChild(panel, "openLogButton")
            const list = findChild(panel, "logList")
            verify(search && errorsOnly && clear && autoScroll && openLog && list,
                   "LogsPanel must expose stable, discoverable control object names")

            tryVerify(function() { return list.count === 2 }, 3000,
                      "Both initial log rows must render")
            const healthyLine = findChild(panel, "logLine_0")
            const errorLine = findChild(panel, "logLine_1")
            verify(healthyLine && errorLine,
                   "Rendered log rows must use logLine_<row-index> object names")
            compare(errorLine.text, "<script>plain text</script>",
                    "Log output must render as literal plain text")
            compare(errorLine.textFormat, Text.PlainText,
                    "Log output must not be interpreted as rich text")
            verify(errorLine.color !== healthyLine.color,
                   "Error-looking output must be tinted differently from healthy output")

            const narrowMetrics = Qt.createQmlObject(
                        'import QtQuick; TextMetrics { text: "iiii" }',
                        panel, "narrowLogMetrics")
            const wideMetrics = Qt.createQmlObject(
                        'import QtQuick; TextMetrics { text: "WWWW" }',
                        panel, "wideLogMetrics")
            verify(narrowMetrics && wideMetrics,
                   "Could not create font metrics for log font check")
            const healthyText = findChild(healthyLine, "logText_0")
            verify(healthyText, "Log row must expose its visible Text as logText_<row-index>")
            narrowMetrics.font = healthyText.font
            wideMetrics.font = healthyText.font
            compare(narrowMetrics.advanceWidth, wideMetrics.advanceWidth,
                    "Visible log text must use a fixed-pitch font")

            search.text = "server"
            tryCompare(logViewModel, "searchCalls", 1)
            compare(logViewModel.searchText, "server")
            mouseClick(errorsOnly)
            compare(logViewModel.errorsOnlyCalls, 1)
            compare(logViewModel.errorsOnly, true)
            mouseClick(errorsOnly)
            compare(logViewModel.errorsOnlyCalls, 2)
            compare(logViewModel.errorsOnly, false)

            for (let i = 0; i < 40; ++i) {
                logViewModel.lines.append({
                    timestamp: "09:37:54", stream: "stdout",
                    text: "new tail row " + i, errorLooking: false
                })
            }
            tryVerify(function() { return list.count === 42 }, 3000,
                      "Inserted model rows must appear")
            mouseClick(autoScroll)
            compare(logViewModel.autoScrollCalls, 1)
            compare(logViewModel.autoScroll, false)
            tryVerify(function() {
                if (list.contentHeight <= list.height)
                    return false
                list.contentY = (list.contentHeight - list.height) / 2
                return true
            }, 3000, "Log list must have scrollable content before positioning")
            tryVerify(function() {
                return list.contentY > 0 &&
                        list.contentY < list.contentHeight - list.height
            }, 1000, "Log list must reach a non-tail position before pausing")
            const oldContentY = list.contentY
            logViewModel.lines.append({
                timestamp: "09:37:54", stream: "stdout",
                text: "paused tail row", errorLooking: false
            })
            tryVerify(function() { return list.count === 43 }, 3000,
                      "Appended row must appear while auto-scroll is disabled")
            wait(100)
            verify(list.contentY <= oldContentY + 1,
                   "Disabled auto-scroll must not jump to the newest row")

            const pausedContentY = list.contentY
            logViewModel.lines.clear()
            logViewModel.lines.append({
                timestamp: "09:37:54", stream: "stdout",
                text: "after reset", errorLooking: false
            })
            tryVerify(function() { return list.count === 1 }, 3000,
                      "Rows after clearing and repopulating the model must appear")
            tryVerify(function() { return Math.abs(list.contentY - pausedContentY) <= 1 },
                      1000, "Disabled auto-scroll must preserve position across clear/repopulate")

            mouseClick(autoScroll)
            compare(logViewModel.autoScrollCalls, 2)
            compare(logViewModel.autoScroll, true)
            const longText = "long line " + "W".repeat(12000)
            logViewModel.lines.append({
                timestamp: "09:37:55", stream: "stdout",
                text: longText, errorLooking: false
            })
            for (let i = 0; i < 2050; ++i) {
                logViewModel.lines.append({
                    timestamp: "09:37:56", stream: "stdout",
                    text: "bulk tail row " + i, errorLooking: false
                })
            }
            tryVerify(function() { return list.count === 2052 }, 5000,
                      "Long-line and bulk rows must enter the view model")
            tryVerify(function() {
                return list.contentY >= list.contentHeight - list.height - 1
            }, 5000, "Enabled auto-scroll must follow the bulk appended tail")
            verify(isFinite(list.contentHeight) && list.contentHeight > list.height,
                   "Large log content must keep finite, scrollable geometry")
            const tailLine = findChild(panel, "logLine_2051")
            verify(tailLine, "The final row must remain discoverable after bulk rendering")

            search.text = ""
            mouseClick(clear)
            compare(logViewModel.clearCalls, 1)
            tryCompare(list, "count", 0)

            verify(!openLog.enabled,
                   "Open log file must be disabled when no saved log is available")
            panel.logAvailable = true
            tryVerify(function() { return openLog.enabled },
                      1000, "Open log file must enable when a saved log is available")
            let openRequests = 0
            panel.openLogRequested.connect(function() { openRequests++ })
            mouseClick(openLog)
            compare(openRequests, 1,
                    "Open log file must emit openLogRequested")
            narrowMetrics.destroy()
            wideMetrics.destroy()
            panel.destroy()
            logViewModel.destroy()
        }
    }
}

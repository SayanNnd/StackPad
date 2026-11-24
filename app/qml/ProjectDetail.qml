import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import StackPad

Item {
    id: screen
    property var project: null
    property string selectedLogInstanceId: ""
    property var selectedLogViewModel: null
    property bool selectedLogAvailable: false
    property bool splitLogs: false
    property string secondaryLogInstanceId: ""
    property var secondaryLogViewModel: null
    property bool secondaryLogAvailable: false

    function showInstanceLogs(id, available) {
        if (screen.splitLogs && screen.selectedLogViewModel &&
                id !== screen.selectedLogInstanceId) {
            const previous = screen.secondaryLogViewModel
            screen.secondaryLogViewModel = null
            screen.secondaryLogInstanceId = id
            screen.secondaryLogAvailable = available
            const next = screen.project ? screen.project.createLogViewModel(id) : null
            screen.secondaryLogViewModel = next
            if (previous && previous !== next)
                previous.deleteLater()
            return
        }
        const previous = screen.selectedLogViewModel
        screen.selectedLogViewModel = null
        screen.selectedLogInstanceId = id
        screen.selectedLogAvailable = available
        const next = screen.project ? screen.project.createLogViewModel(id) : null
        screen.selectedLogViewModel = next
        if (previous && previous !== next)
            previous.deleteLater()
    }

    function toggleSplitLogs() {
        if (screen.splitLogs) {
            const previous = screen.secondaryLogViewModel
            screen.secondaryLogViewModel = null
            screen.secondaryLogInstanceId = ""
            screen.secondaryLogAvailable = false
            screen.splitLogs = false
            if (previous)
                previous.deleteLater()
        } else {
            screen.splitLogs = true
        }
    }

    function metric(value, suffix) {
        return value === undefined || value === null ? "—" : value + suffix
    }
    function memory(value) {
        if (value === undefined || value === null)
            return "—"
        if (value === 0)
            return "0 MB"
        return (value / 1048576).toFixed(value % 1048576 === 0 ? 0 : 1) + " MB"
    }
    function uptime(value) {
        if (value === undefined || value === null)
            return "—"
        const seconds = Math.max(0, Math.floor(value))
        const minutes = Math.floor(seconds / 60)
        return minutes > 0 ? minutes + "m " + (seconds % 60) + "s" : seconds + "s"
    }
    function instanceMetric(state, value, suffix) {
        if (state !== "running")
            return "—"
        return metric(value, suffix)
    }
    function countInstances() {
        return screen.project && screen.project.instanceCount !== undefined
                ? screen.project.instanceCount : "—"
    }
    function countRunning() {
        return screen.project && screen.project.runningCount !== undefined
                ? screen.project.runningCount : "—"
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.spacing * 3
        spacing: Theme.spacing * 2

        RowLayout {
            Layout.fillWidth: true
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 4
                Label {
                    objectName: "projectName"
                    text: screen.project ? screen.project.name : ""
                    textFormat: Text.PlainText
                    color: Theme.text
                    font.family: Theme.fontFamily
                    font.pixelSize: 24
                    font.weight: Font.DemiBold
                    elide: Text.ElideRight
                    Accessible.name: "Project: " + text
                }
                StatusPill {
                    objectName: "projectStatus"
                    status: screen.project ? screen.project.status : "stopped"
                }
            }
            Button {
                objectName: "runAllButton"
                text: "Run all"
                highlighted: true
                enabled: !!screen.project && !screen.project.busy &&
                         !["running", "starting"].includes(String(screen.project.status).toLowerCase())
                Accessible.name: "Run all instances"
                onClicked: screen.project.runAll()
            }
            Button {
                objectName: "stopAllButton"
                text: "Stop all"
                enabled: !!screen.project && !screen.project.busy &&
                         String(screen.project.status).toLowerCase() !== "stopped"
                Accessible.name: "Stop all instances"
                onClicked: screen.project.stopAll()
            }
        }

        Label {
            objectName: "projectError"
            Layout.fillWidth: true
            visible: !!screen.project && !!screen.project.errorText
            text: visible ? screen.project.errorText : ""
            textFormat: Text.PlainText
            color: Theme.failedText
            wrapMode: Text.Wrap
            Accessible.role: Accessible.AlertMessage
        }

        GridLayout {
            Layout.fillWidth: true
            columns: width < 700 ? 2 : 4
            rowSpacing: Theme.spacing
            columnSpacing: Theme.spacing
            Repeater {
                model: [
                    { title: "Instances", value: screen.countInstances() },
                    { title: "Running", value: screen.countRunning() },
                    { title: "CPU usage", value: screen.project ? screen.metric(screen.project.cpuPercent, "%") : "—" },
                    { title: "Memory", value: screen.project ? screen.memory(screen.project.memoryBytes) : "—" }
                ]
                delegate: Card {
                    required property var modelData
                    Layout.fillWidth: true
                    Layout.preferredHeight: 82
                    Column {
                        anchors.fill: parent
                        spacing: 6
                        Label {
                            text: modelData.title
                            textFormat: Text.PlainText
                            color: Theme.mutedText
                            font.family: Theme.fontFamily
                        }
                        Label {
                            objectName: modelData.title === "CPU usage" ? "projectCpuStat"
                                      : modelData.title === "Memory" ? "projectMemoryStat" : ""
                            text: modelData.value
                            textFormat: Text.PlainText
                            color: Theme.text
                            font.family: Theme.fontFamily
                            font.pixelSize: 20
                            font.weight: Font.DemiBold
                        }
                    }
                }
            }
            Card {
                Layout.fillWidth: true
                Layout.preferredHeight: 82
                Column {
                    anchors.fill: parent
                    spacing: 6
                    Label {
                        text: "Uptime"
                        textFormat: Text.PlainText
                        color: Theme.mutedText
                        font.family: Theme.fontFamily
                    }
                    Label {
                        objectName: "projectUptimeStat"
                        text: !screen.project || screen.project.uptimeSeconds === undefined ||
                              screen.project.uptimeSeconds === null
                              ? "—" : screen.uptime(screen.project.uptimeSeconds)
                        textFormat: Text.PlainText
                        color: Theme.text
                        font.family: Theme.fontFamily
                        font.pixelSize: 20
                        font.weight: Font.DemiBold
                    }
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            Label {
                Layout.fillWidth: true
                text: "Instances"
                color: Theme.text
                font.family: Theme.fontFamily
                font.pixelSize: 16
                font.weight: Font.DemiBold
            }
            Label {
                Layout.fillWidth: true
                text: "Manage each process independently"
                color: Theme.mutedText
                font.family: Theme.fontFamily
            }
            Button {
                objectName: "splitLogsButton"
                text: screen.splitLogs ? "Single" : "Split logs"
                checkable: true
                checked: screen.splitLogs
                Accessible.name: screen.splitLogs
                    ? "Turn off split log view" : "Turn on split log view"
                onClicked: screen.toggleSplitLogs()
            }
        }

        Card {
            Layout.fillWidth: true
            Layout.preferredHeight: Math.max(180, screen.height * 0.38)
            Layout.minimumWidth: Math.max(0, screen.width - Theme.spacing * 6)
            Layout.minimumHeight: 120
            ColumnLayout {
                anchors.fill: parent
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 34
                    Label { text: "INSTANCE"; Layout.fillWidth: true; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 10 }
                    Label { text: "STACK"; Layout.preferredWidth: 90; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 10 }
                    Label { text: "STATUS"; Layout.preferredWidth: 78; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 10 }
                    Label { text: "COMMAND"; Layout.fillWidth: true; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 10 }
                    Label { text: "CPU"; Layout.preferredWidth: 64; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 10 }
                    Label { text: "MEMORY"; Layout.preferredWidth: 76; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 10 }
                    Label { text: "ACTIONS"; Layout.preferredWidth: 190; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 10 }
                }
                Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border }
                Flickable {
                    objectName: "instancesList"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.minimumWidth: Math.max(0, screen.width - Theme.spacing * 10)
                    Layout.minimumHeight: 80
                    clip: true
                    contentWidth: width
                    contentHeight: instanceRows.height
                    boundsBehavior: Flickable.StopAtBounds
                    Column {
                        id: instanceRows
                        width: Math.max(0, screen.width - Theme.spacing * 10)
                        Repeater {
                            model: screen.project ? screen.project.instances : null
                            delegate: Item {
                                id: row
                                required property var model
                                required property string instanceId
                                required property string name
                                required property string stack
                                required property string command
                                required property var cpuPercent
                                 required property var memoryBytes
                                 required property var logPath
                                 readonly property string stableId: instanceId
                                 onLogPathChanged: {
                                     if (stableId === screen.selectedLogInstanceId)
                                          screen.selectedLogAvailable = !!logPath
                                     if (stableId === screen.secondaryLogInstanceId)
                                         screen.secondaryLogAvailable = !!logPath
                                 }
                                objectName: "instanceRow_" + stableId
                                width: instanceRows.width
                                height: 58
                                RowLayout {
                                    anchors.fill: parent
                                    Label {
                                        objectName: "instanceName_" + row.stableId
                                        text: row.name
                                        textFormat: Text.PlainText
                                        color: Theme.text
                                        font.family: Theme.fontFamily
                                        Layout.fillWidth: true
                                        elide: Text.ElideRight
                                        Accessible.name: "Instance: " + text
                                    }
                                    Badge { text: row.stack; Layout.preferredWidth: 90 }
                                    StatusPill {
                                        objectName: "instanceStatus_" + row.stableId
                                        status: row.model.state
                                        Layout.preferredWidth: 78
                                        Accessible.name: row.name + " status: " + row.model.state
                                    }
                                    Label {
                                        text: row.command.length ? row.command : "—"
                                        textFormat: Text.PlainText
                                        color: Theme.mutedText
                                        font.family: Theme.fontFamily
                                        Layout.fillWidth: true
                                        elide: Text.ElideRight
                                        Accessible.name: "Command: " + text
                                    }
                                    Label {
                                        text: screen.instanceMetric(row.model.state, row.cpuPercent, "%")
                                        color: Theme.mutedText
                                        Layout.preferredWidth: 64
                                    }
                                    Label {
                                        text: row.model.state !== "running" ? "—" : screen.memory(row.memoryBytes)
                                        color: Theme.mutedText
                                        Layout.preferredWidth: 76
                                    }
                                    RowLayout {
                                         Layout.preferredWidth: 350
                                        Loader {
                                            active: Number(row.model.port) > 0
                                            Layout.preferredWidth: active ? 76 : 0
                                            sourceComponent: Button {
                                                objectName: "instancePortLink_" + row.stableId
                                                text: "Open " + row.model.port
                                                enabled: row.model.state === "running" && !!screen.project
                                                Accessible.name: "Open local port " + row.model.port + " for " + row.name
                                                onClicked: screen.project.openPort(row.stableId)
                                            }
                                        }
                                        Button {
                                            objectName: (row.model.state === "running" ? "restart" : "start") +
                                                        "InstanceButton_" + row.stableId
                                            text: row.model.state === "running" ? "Restart"
                                                  : row.model.state === "starting" ? "Starting…" : "Start"
                                            enabled: !!screen.project && !screen.project.busy &&
                                                     row.model.state !== "starting"
                                            Accessible.name: text + " " + row.name
                                            onClicked: row.model.state === "running"
                                                       ? screen.project.restartInstance(row.stableId)
                                                       : screen.project.startInstance(row.stableId)
                                        }
                                        Button {
                                            objectName: "stopInstanceButton_" + row.stableId
                                            text: "Stop"
                                            enabled: !!screen.project && !screen.project.busy &&
                                                     row.model.state === "running"
                                            Accessible.name: "Stop " + row.name
                                            onClicked: screen.project.stopInstance(row.stableId)
                                        }
                                         Button {
                                             objectName: "instanceLogsButton_" + row.stableId
                                            text: "Logs"
                                            Accessible.name: "View logs for " + row.name
                                             onClicked: screen.showInstanceLogs(row.stableId,
                                                                              !!row.logPath)
                                         }
                                    }
                                }
                                Rectangle {
                                    anchors.bottom: parent.bottom
                                    width: parent.width
                                    height: 1
                                    color: Theme.border
                                }
                            }
                        }
                    }
                }
                Label {
                    visible: !!screen.project && screen.countInstances() === 0
                    text: "No instances configured"
                    color: Theme.mutedText
                    font.family: Theme.fontFamily
                    Layout.alignment: Qt.AlignHCenter
                    padding: Theme.spacing * 2
                }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: !!screen.selectedLogViewModel
            spacing: Theme.spacing
            LogsPanel {
                id: logsPanel
                objectName: "logsPanel"
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumWidth: 0
                logViewModel: screen.selectedLogViewModel
                logAvailable: screen.selectedLogAvailable
                onOpenLogRequested: if (screen.project)
                                        screen.project.openLog(screen.selectedLogInstanceId)
            }
            LogsPanel {
                objectName: "secondaryLogsPanel"
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumWidth: 0
                visible: screen.splitLogs && !!screen.secondaryLogViewModel
                logViewModel: screen.secondaryLogViewModel
                logAvailable: screen.secondaryLogAvailable
                onOpenLogRequested: if (screen.project)
                                        screen.project.openLog(screen.secondaryLogInstanceId)
            }
        }
    }
}

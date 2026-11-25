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
    readonly property bool compactHeight: screen.height < 500
    readonly property bool shortHeight: screen.height < 650

    function showInstanceLogs(id, available) {
        const previous = screen.selectedLogViewModel
        screen.selectedLogViewModel = null
        screen.selectedLogInstanceId = id
        screen.selectedLogAvailable = available
        const next = screen.project ? screen.project.createLogViewModel(id) : null
        screen.selectedLogViewModel = next
        if (previous && previous !== next)
            previous.deleteLater()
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
        return suffix === "%" && value !== undefined && value !== null
                ? (Number.isInteger(Number(value)) ? Number(value) : Number(value).toFixed(1)) + suffix
                : metric(value, suffix)
    }
    function projectMetric(value, suffix) {
        return value === undefined || value === null ? "—"
                : (suffix === "%" && Number.isInteger(Number(value))
                   ? Number(value) : Number(value).toFixed(1)) + suffix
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
        anchors.margins: screen.compactHeight ? Theme.spacing
                         : screen.shortHeight ? Theme.spacing * 2 : Theme.spacing * 3
        spacing: screen.compactHeight ? Theme.spacing
                 : screen.shortHeight ? Theme.spacing * 1.5 : Theme.spacing * 2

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
                objectName: "projectActionButton"
                Layout.preferredWidth: 112
                text: screen.project && ["running", "starting"].includes(String(screen.project.status).toLowerCase()) ? "Stop all" : "Run all"
                highlighted: text === "Run all"
                enabled: !!screen.project && !screen.project.busy && (text === "Run all" ? !["running", "starting"].includes(String(screen.project.status).toLowerCase()) : String(screen.project.status).toLowerCase() !== "stopped")
                Accessible.name: text + " instances"
                onClicked: text === "Run all" ? screen.project.runAll() : screen.project.stopAll()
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
            columns: screen.compactHeight ? 5 : width < 700 ? 2 : 4
            rowSpacing: Theme.spacing
            columnSpacing: Theme.spacing
            Repeater {
                model: [
                    { title: "Instances", value: screen.countInstances() },
                    { title: "Running", value: screen.countRunning() },
                    { title: "CPU usage", value: screen.project ? screen.projectMetric(screen.project.cpuPercent, "%") : "—" },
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
        }

        Card {
            Layout.fillWidth: true
            Layout.preferredHeight: screen.compactHeight ? 124
                                    : screen.shortHeight ? 180 : Math.max(180, screen.height * 0.38)
            Layout.minimumWidth: Math.max(0, screen.width - Theme.spacing * 6)
            Layout.minimumHeight: 120
            ColumnLayout {
                anchors.fill: parent
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 34
                    Label { text: "INSTANCE"; Layout.fillWidth: true; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 12 }
                    Label { text: "STACK"; Layout.preferredWidth: 60; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 12 }
                    Label { text: "STATUS"; Layout.preferredWidth: 70; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 12 }
                    Label { text: "COMMAND"; Layout.fillWidth: true; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 12 }
                    Label { text: "CPU"; Layout.preferredWidth: 46; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 12 }
                    Label { text: "MEMORY"; Layout.preferredWidth: 58; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 12 }
                    Label { text: "ACTIONS"; Layout.preferredWidth: 262; color: Theme.mutedText; font.family: Theme.fontFamily; font.pixelSize: 12 }
                }
                Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border }
                Flickable {
                    objectName: "instancesList"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.minimumWidth: Math.max(0, screen.width - Theme.spacing * 10)
                    Layout.minimumHeight: screen.compactHeight ? 0 : 80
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
                                    Badge { text: row.stack; Layout.preferredWidth: 60 }
                                    StatusPill {
                                        objectName: "instanceStatus_" + row.stableId
                                        status: row.model.state
                                        Layout.preferredWidth: 70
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
                                        Layout.preferredWidth: 46
                                    }
                                    Label {
                                        text: row.model.state !== "running" ? "—" : screen.memory(row.memoryBytes)
                                        color: Theme.mutedText
                                        Layout.preferredWidth: 58
                                    }
                                    RowLayout {
                                         Layout.preferredWidth: 262
                                         spacing: 2
                                        Loader {
                                            active: Number(row.model.port) > 0
                                              Layout.preferredWidth: active ? 92 : 0
                                             sourceComponent: Button {
                                                   width: 92
                                                   implicitWidth: 92
                                                  leftPadding: 4
                                                  rightPadding: 4
                                                 objectName: "instancePortLink_" + row.stableId
                                                text: "Open " + row.model.port
                                                enabled: row.model.state === "running" && !!screen.project
                                                Accessible.name: "Open local port " + row.model.port + " for " + row.name
                                                onClicked: screen.project.openPort(row.stableId)
                                            }
                                        }
                                         Button {
                                              Layout.preferredWidth: 68
                                              leftPadding: 4
                                              rightPadding: 4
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
                                              Layout.preferredWidth: 48
                                              leftPadding: 4
                                              rightPadding: 4
                                             objectName: "stopInstanceButton_" + row.stableId
                                            text: "Stop"
                                            enabled: !!screen.project && !screen.project.busy &&
                                                     row.model.state === "running"
                                            Accessible.name: "Stop " + row.name
                                            onClicked: screen.project.stopInstance(row.stableId)
                                        }
                                          Button {
                                               Layout.preferredWidth: 48
                                               leftPadding: 4
                                               rightPadding: 4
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
                Layout.minimumHeight: screen.compactHeight ? 72 : 0
                logViewModel: screen.selectedLogViewModel
                logAvailable: screen.selectedLogAvailable
                onOpenLogRequested: if (screen.project)
                                        screen.project.openLog(screen.selectedLogInstanceId)
            }
        }
    }
}

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import StackPad

Item {
    id: screen
    property var projectList: null
    property string pendingRemovalId: ""
    readonly property real tableContentWidth: Math.max(0, projectsCard.width - Theme.spacing * 8)
    readonly property bool compactTable: tableContentWidth < 680
    readonly property int tableGap: Theme.spacing
    readonly property int statusColumnWidth: compactTable ? 72 : 88
    readonly property int stacksColumnWidth: compactTable ? 92 : 130
    readonly property int instancesColumnWidth: compactTable ? 60 : 70
    readonly property int lastRunColumnWidth: compactTable ? 84 : 110
    readonly property int actionsColumnWidth: compactTable ? 120 : 120

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: 28
        anchors.rightMargin: 28
        anchors.topMargin: 20
        anchors.bottomMargin: 20
        spacing: 16

        RowLayout {
            Layout.fillWidth: true
            Text {
                text: "Saved projects"
                color: Theme.text
                font.family: Theme.fontFamily
                font.pixelSize: 16
                font.weight: Font.DemiBold
            }
            Item { Layout.fillWidth: true }
            Button {
                objectName: "addProjectButton"
                text: "Add project"
                enabled: false
                Accessible.name: "Add project (available in a later release)"
            }
        }

        Label {
            objectName: "projectStoreError"
            Layout.fillWidth: true
            visible: !!screen.projectList && !!screen.projectList.errorText
            text: visible ? screen.projectList.errorText : ""
            color: Theme.failedText
            wrapMode: Text.Wrap
            Accessible.role: Accessible.AlertMessage
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            Rectangle {
                anchors.fill: parent
                color: "transparent"
                visible: !!screen.projectList && screen.projectList.busy &&
                         screen.projectList.totalCount === 0 &&
                         !screen.projectList.errorText
                Column {
                    anchors.centerIn: parent
                    spacing: 8
                    BusyIndicator { anchors.horizontalCenter: parent.horizontalCenter; running: parent.parent.visible }
                    Label {
                        text: "Loading saved projects…"
                        color: Theme.mutedText
                        font.family: Theme.fontFamily
                    }
                }
            }

            Card {
                objectName: "emptyProjectsState"
                anchors.centerIn: parent
                width: Math.min(parent.width - 32, 440)
                height: 180
                visible: !!screen.projectList && !screen.projectList.busy &&
                         !screen.projectList.errorText && screen.projectList.totalCount === 0
                Column {
                    anchors.centerIn: parent
                    width: parent.width - Theme.spacing * 4
                    spacing: 10
                    Image {
                        anchors.horizontalCenter: parent.horizontalCenter
                        source: "qrc:/qt/qml/StackPad/assets/folder.svg"
                        sourceSize.width: 24
                        sourceSize.height: 24
                        Accessible.ignored: true
                    }
                    Label {
                        anchors.horizontalCenter: parent.horizontalCenter
                        text: "No saved projects"
                        color: Theme.text
                        font.family: Theme.fontFamily
                        font.pixelSize: 18
                        font.weight: Font.DemiBold
                    }
                    Label {
                        anchors.horizontalCenter: parent.horizontalCenter
                        width: parent.width
                        text: "Projects you add will appear here. Your project files stay where they are."
                        color: Theme.mutedText
                        font.family: Theme.fontFamily
                        wrapMode: Text.Wrap
                        horizontalAlignment: Text.AlignHCenter
                    }
                }
            }

            Column {
                objectName: "noProjectsMatchState"
                anchors.centerIn: parent
                spacing: 8
                visible: !!screen.projectList && !screen.projectList.busy &&
                         !screen.projectList.errorText && screen.projectList.totalCount > 0 &&
                         projectRows.count === 0
                Label {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: "No matching projects"
                    color: Theme.text
                    font.family: Theme.fontFamily
                    font.pixelSize: 16
                }
                Label {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: "Try another name, path, or instance."
                    color: Theme.mutedText
                    font.family: Theme.fontFamily
                }
            }

            Card {
                id: projectsCard
                anchors.fill: parent
                visible: !!screen.projectList && projectRows.count > 0
                Item {
                    anchors.fill: parent
                    ColumnLayout {
                        anchors.fill: parent
                        spacing: 0
                        RowLayout {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 38
                            Layout.minimumHeight: 38
                            Layout.maximumHeight: 38
                            Layout.fillHeight: false
                            Layout.leftMargin: Theme.spacing * 2
                            Layout.rightMargin: Theme.spacing * 2
                            spacing: screen.tableGap
                            Label { Layout.preferredWidth: screen.statusColumnWidth; text: "Status"; color: Theme.mutedText; font.family: Theme.fontFamily }
                            Label { Layout.fillWidth: true; Layout.minimumWidth: 0; text: "Project"; color: Theme.mutedText; font.family: Theme.fontFamily }
                            Label { Layout.preferredWidth: screen.stacksColumnWidth; text: "Stacks"; color: Theme.mutedText; font.family: Theme.fontFamily }
                            Label { Layout.preferredWidth: screen.instancesColumnWidth; text: screen.compactTable ? "Inst." : "Instances"; color: Theme.mutedText; font.family: Theme.fontFamily }
                            Label { Layout.preferredWidth: screen.lastRunColumnWidth; text: "Last run"; color: Theme.mutedText; font.family: Theme.fontFamily }
                            Label { Layout.preferredWidth: screen.actionsColumnWidth; text: "Actions"; color: Theme.mutedText; font.family: Theme.fontFamily }
                        }
                        Rectangle {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 1
                            Layout.minimumHeight: 1
                            Layout.maximumHeight: 1
                            color: Theme.border
                        }
                        Flickable {
                            id: projectScroll
                            objectName: "projectsList"
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            Layout.minimumHeight: 0
                            clip: true
                            boundsBehavior: Flickable.StopAtBounds
                            contentWidth: width
                            contentHeight: rowItems.height
                            Column {
                                id: rowItems
                                width: projectScroll.width
                                Repeater {
                                    id: projectRows
                                    model: screen.projectList ? screen.projectList.projects : null
                                    delegate: TableRow {
                                        id: projectRow
                                        required property string projectId
                                        required property string name
                                        required property string path
                                        required property var stackBadges
                                        required property int instanceCount
                                        required property string status
                                        required property var lastRun
                                        objectName: "projectRow_" + projectId
                                        width: rowItems.width
                                        height: 64
                                        Accessible.name: name + ", " + status + ", " + path
                                        RowLayout {
                                            anchors.fill: parent
                                            spacing: screen.tableGap
                                            StatusPill {
                                                objectName: "projectStatus_" + projectRow.projectId
                                                Layout.preferredWidth: screen.statusColumnWidth
                                                status: projectRow.status
                                            }
                                            ColumnLayout {
                                                Layout.fillWidth: true
                                                Layout.minimumWidth: 0
                                                spacing: 2
                                                Label {
                                                    objectName: "projectName_" + projectRow.projectId
                                                    Layout.fillWidth: true
                                                    text: projectRow.name
                                                    color: Theme.text
                                                    font.family: Theme.fontFamily
                                                    font.weight: Font.DemiBold
                                                    elide: Text.ElideRight
                                                    Accessible.name: "Project name: " + projectRow.name
                                                }
                                                Label {
                                                    objectName: "projectPath_" + projectRow.projectId
                                                    Layout.fillWidth: true
                                                    text: projectRow.path
                                                    color: Theme.mutedText
                                                    font.family: Theme.fontFamily
                                                    font.pixelSize: 11
                                                    elide: Text.ElideMiddle
                                                    Accessible.name: "Project path: " + projectRow.path
                                                }
                                            }
                                            RowLayout {
                                                Layout.preferredWidth: screen.stacksColumnWidth
                                                spacing: 4
                                                Repeater {
                                                    model: screen.compactTable && projectRow.stackBadges.length > 2
                                                           ? [projectRow.stackBadges[0], "+" + (projectRow.stackBadges.length - 1)]
                                                           : projectRow.stackBadges
                                                    delegate: Badge {
                                                        required property string modelData
                                                        text: modelData
                                                    }
                                                }
                                            }
                                            Label {
                                                objectName: "projectInstanceCount_" + projectRow.projectId
                                                Layout.preferredWidth: screen.instancesColumnWidth
                                                text: String(projectRow.instanceCount)
                                                color: Theme.text
                                                font.family: Theme.fontFamily
                                            }
                                            Label {
                                                objectName: "projectLastRun_" + projectRow.projectId
                                                Layout.preferredWidth: screen.lastRunColumnWidth
                                                text: projectRow.lastRun && projectRow.lastRun.toString().length
                                                      ? Qt.formatDateTime(projectRow.lastRun, "MMM d, yyyy") : "—"
                                                color: Theme.mutedText
                                                font.family: Theme.fontFamily
                                                font.pixelSize: 12
                                                Accessible.name: projectRow.lastRun ? "Last run" : "Last run: Never"
                                            }
                                            RowLayout {
                                                Layout.preferredWidth: screen.actionsColumnWidth
                                                spacing: 2
                                                ToolButton {
                                                    objectName: "runProjectButton"
                                                    enabled: false
                                                    Layout.preferredWidth: 36
                                                    Layout.minimumWidth: 32
                                                    Layout.preferredHeight: 36
                                                    icon.source: "qrc:/qt/qml/StackPad/assets/run.svg"
                                                    icon.width: 20
                                                    icon.height: 20
                                                    Accessible.name: "Run " + projectRow.name + " (not available yet)"
                                                    ToolTip.visible: hovered
                                                    ToolTip.text: "Run is not available yet"
                                                }
                                                ToolButton {
                                                    objectName: "stopProjectButton"
                                                    enabled: false
                                                    Layout.preferredWidth: 36
                                                    Layout.minimumWidth: 32
                                                    Layout.preferredHeight: 36
                                                    icon.source: "qrc:/qt/qml/StackPad/assets/stop.svg"
                                                    icon.width: 20
                                                    icon.height: 20
                                                    Accessible.name: "Stop " + projectRow.name + " (not available yet)"
                                                    ToolTip.visible: hovered
                                                    ToolTip.text: "Stop is not available yet"
                                                }
                                                ToolButton {
                                                    objectName: "removeProjectButton"
                                                    Layout.preferredWidth: 36
                                                    Layout.minimumWidth: 32
                                                    Layout.preferredHeight: 36
                                                    icon.width: 20
                                                    icon.height: 20
                                                    Accessible.name: "Remove " + projectRow.name + " from StackPad"
                                                    icon.source: "qrc:/qt/qml/StackPad/assets/trash.svg"
                                                    onClicked: {
                                                        screen.pendingRemovalId = projectRow.projectId
                                                        removeProjectConfirmation.open()
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Dialog {
        id: removeProjectConfirmation
        objectName: "removeProjectConfirmation"
        modal: true
        anchors.centerIn: parent
        width: Math.min(screen.width - 32, 440)
        title: "Remove saved project?"
        standardButtons: Dialog.NoButton
        ColumnLayout {
            width: parent.width
            spacing: 12
            Label {
                Layout.fillWidth: true
                text: "This removes the project entry from StackPad, including app-saved settings and overrides. Project files on disk will be kept."
                color: Theme.text
                font.family: Theme.fontFamily
                wrapMode: Text.Wrap
            }
            RowLayout {
                Layout.alignment: Qt.AlignRight
                Button {
                    objectName: "cancelRemoveProjectButton"
                    text: "Cancel"
                    onClicked: removeProjectConfirmation.close()
                }
                Button {
                    objectName: "confirmRemoveProjectButton"
                    text: "Remove"
                    highlighted: true
                    onClicked: {
                        if (screen.projectList && screen.pendingRemovalId)
                            screen.projectList.removeProject(screen.pendingRemovalId)
                        screen.pendingRemovalId = ""
                        removeProjectConfirmation.close()
                    }
                }
            }
        }
    }
}

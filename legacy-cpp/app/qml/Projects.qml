import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import StackPad

Item {
    id: screen
    property var projectList: null
    property var addProject: null
    signal addProjectRequested()
    property string pendingRemovalId: ""
    readonly property real tableContentWidth: Math.max(0, projectsCard.width - Theme.spacing * 8)
    readonly property bool compactTable: projectsCard.width < 900
    readonly property int tableGap: 6
    readonly property int statusColumnWidth: compactTable ? 76 : 88
    readonly property int stacksColumnWidth: compactTable ? badgeWidth * 2 + tableGap
        : badgeWidth * 4 + tableGap * 3
    readonly property int instancesColumnWidth: compactTable ? 48 : 70
    readonly property int lastRunColumnWidth: compactTable ? 76 : 110
    readonly property int actionsColumnWidth: compactTable ? 160 : 180
    readonly property int projectColumnWidth: Math.max(96, Math.min(
        tableContentWidth > 1000 ? 300 : 240,
        tableContentWidth - statusColumnWidth - stacksColumnWidth -
        instancesColumnWidth - lastRunColumnWidth - actionsColumnWidth - tableGap * 5))
    readonly property int badgeWidth: compactTable ? 40 : (tableContentWidth > 1000 ? 64 : 48)
    readonly property int projectColumnX: statusColumnWidth + tableGap
    readonly property int stacksColumnX: projectColumnX + projectColumnWidth + tableGap
    readonly property int instancesColumnX: stacksColumnX + stacksColumnWidth + tableGap
    readonly property int lastRunColumnX: instancesColumnX + instancesColumnWidth + tableGap
    readonly property int actionsColumnX: lastRunColumnX + lastRunColumnWidth + tableGap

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
                enabled: !!screen.addProject
                Accessible.name: "Add project"
                onClicked: screen.addProjectRequested()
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
                visible: !!screen.projectList && !!screen.projectList.busy &&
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
                anchors.fill: parent
                visible: !!screen.projectList && !screen.projectList.busy &&
                         !screen.projectList.errorText && screen.projectList.totalCount === 0
                ColumnLayout {
                    anchors.centerIn: parent
                    width: Math.min(parent.width - Theme.spacing * 4, 520)
                    spacing: 8
                    Rectangle {
                        Layout.alignment: Qt.AlignHCenter
                        Layout.preferredWidth: 64
                        Layout.preferredHeight: 64
                        radius: Theme.radius
                        color: Theme.selected
                        Image {
                            anchors.centerIn: parent
                            source: "qrc:/qt/qml/StackPad/assets/folder.svg"
                            sourceSize.width: 24
                            sourceSize.height: 24
                            Accessible.ignored: true
                        }
                    }
                    Label {
                        Layout.fillWidth: true
                        text: "A good day to build something."
                        color: Theme.text
                        font.family: Theme.fontFamily
                        font.pixelSize: 22
                        font.weight: Font.DemiBold
                        horizontalAlignment: Text.AlignHCenter
                    }
                    Label {
                        Layout.fillWidth: true
                        text: "Add a project folder. I’ll find the services you can run together."
                        color: Theme.mutedText
                        font.family: Theme.fontFamily
                        wrapMode: Text.Wrap
                        horizontalAlignment: Text.AlignHCenter
                    }
                    Button {
                        Layout.alignment: Qt.AlignHCenter
                        Layout.topMargin: 8
                        text: "Add your first project"
                        fixedWidth: 208
                        enabled: !!screen.addProject
                        Accessible.name: "Add your first project"
                        onClicked: screen.addProjectRequested()
                    }
                    Label {
                        Layout.fillWidth: true
                        Layout.topMargin: 4
                        text: "Supports Node, Vite, Expo, and custom commands"
                        color: Theme.mutedText
                        font.family: Theme.fontFamily
                        font.pixelSize: 14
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
                        Item {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 38
                            Layout.minimumHeight: 38
                            Layout.maximumHeight: 38
                            Layout.fillHeight: false
                            Layout.leftMargin: Theme.spacing * 2
                            Layout.rightMargin: Theme.spacing * 2
                            Label { x: 0; width: screen.statusColumnWidth; text: "Status"; color: Theme.mutedText; font.family: Theme.fontFamily }
                            Label { x: screen.projectColumnX; width: screen.projectColumnWidth; text: "Project"; color: Theme.mutedText; font.family: Theme.fontFamily }
                            Label { x: screen.stacksColumnX; width: screen.stacksColumnWidth; text: "Stacks"; color: Theme.mutedText; font.family: Theme.fontFamily }
                            Label { x: screen.instancesColumnX; width: screen.instancesColumnWidth; text: screen.compactTable ? "Inst." : "Instances"; color: Theme.mutedText; font.family: Theme.fontFamily }
                            Label { x: screen.lastRunColumnX; width: screen.lastRunColumnWidth; text: "Last run"; color: Theme.mutedText; font.family: Theme.fontFamily }
                            Label { x: screen.actionsColumnX; width: screen.actionsColumnWidth; text: "Actions"; color: Theme.mutedText; font.family: Theme.fontFamily }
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
                            Item {
                                id: rowItems
                                width: projectScroll.width
                                height: projectRows.count * 54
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
                                        required property int index
                                        objectName: "projectRow_" + projectId
                                        width: rowItems.width
                                        height: 54
                                        y: index * height
                                        Accessible.name: name + ", " + status + ", " + path
                                        Item {
                                            anchors.fill: parent
                                            StatusPill {
                                                objectName: "projectStatus_" + projectRow.projectId
                                                x: 0
                                                anchors.verticalCenter: parent.verticalCenter
                                                width: screen.statusColumnWidth
                                                status: projectRow.status
                                            }
                                            Column {
                                                x: screen.projectColumnX
                                                width: screen.projectColumnWidth
                                                anchors.verticalCenter: parent.verticalCenter
                                                spacing: 2
                                                Button {
                                                    objectName: "openProjectButton_" + projectRow.projectId
                                                    property string projectIdForOpen: projectRow.projectId
                                                    width: parent.width
                                                    height: 26
                                                    flat: true
                                                    leftPadding: 0
                                                    rightPadding: 0
                                                    text: projectRow.name
                                                    Accessible.name: "Open project " + projectRow.name
                                                    background: Rectangle {
                                                        color: "transparent"
                                                        radius: Theme.radius
                                                        border.color: parent.activeFocus
                                                                      ? Theme.accent : "transparent"
                                                    }
                                                    contentItem: Label {
                                                        objectName: "projectName_" + projectRow.projectId
                                                        text: projectRow.name
                                                        textFormat: Text.PlainText
                                                        color: Theme.text
                                                        font.family: Theme.fontFamily
                                                        font.weight: Font.DemiBold
                                                        font.pixelSize: screen.tableContentWidth > 1000 ? 16 : 14
                                                        elide: Text.ElideRight
                                                        verticalAlignment: Text.AlignVCenter
                                                    }
                                                    onClicked: {
                                                        if (screen.projectList)
                                                            screen.projectList.selectProject(projectIdForOpen)
                                                    }
                                                }
                                                Label {
                                                    objectName: "projectPath_" + projectRow.projectId
                                                    width: parent.width
                                                    text: projectRow.path
                                                    textFormat: Text.PlainText
                                                    color: Theme.mutedText
                                                    font.family: Theme.fontFamily
                                                     font.pixelSize: 14
                                                    elide: Text.ElideMiddle
                                                    Accessible.name: "Project path: " + projectRow.path
                                                }
                                            }
                                            Item {
                                                x: screen.stacksColumnX
                                                width: screen.stacksColumnWidth
                                                height: parent.height
                                                Item {
                                                    objectName: "stackBadges_" + projectRow.projectId
                                                    anchors.fill: parent
                                                    Repeater {
                                                        model: screen.compactTable && projectRow.stackBadges.length > 2
                                                               ? [projectRow.stackBadges[0], "+" + (projectRow.stackBadges.length - 1)]
                                                               : projectRow.stackBadges
                                                        delegate: Badge {
                                                            required property string modelData
                                                            required property int index
                                                            text: modelData
                                                            width: screen.badgeWidth
                                                            x: index * (screen.badgeWidth + screen.tableGap)
                                                            anchors.verticalCenter: parent.verticalCenter
                                                            Accessible.name: modelData.startsWith("+")
                                                                ? projectRow.stackBadges.join(", ")
                                                                : modelData
                                                            ToolTip.visible: false
                                                            ToolTip.text: projectRow.stackBadges.join(", ")
                                                        }
                                                    }
                                                }
                                            }
                                            Label {
                                                objectName: "projectInstanceCount_" + projectRow.projectId
                                                x: screen.instancesColumnX
                                                width: screen.instancesColumnWidth
                                                text: String(projectRow.instanceCount)
                                                color: Theme.text
                                                font.family: Theme.fontFamily
                                                anchors.verticalCenter: parent.verticalCenter
                                            }
                                            Label {
                                                objectName: "projectLastRun_" + projectRow.projectId
                                                x: screen.lastRunColumnX
                                                width: screen.lastRunColumnWidth
                                                text: projectRow.lastRun && projectRow.lastRun.toString().length
                                                      ? Qt.formatDateTime(projectRow.lastRun, "MMM d, yyyy") : "—"
                                                color: Theme.mutedText
                                                font.family: Theme.fontFamily
                                                font.pixelSize: 14
                                                elide: Text.ElideRight
                                                Accessible.name: projectRow.lastRun ? "Last run" : "Last run: Never"
                                                anchors.verticalCenter: parent.verticalCenter
                                            }
                                            Row {
                                                x: screen.actionsColumnX
                                                width: screen.actionsColumnWidth
                                                y: (parent.height - height) / 2
                                                spacing: 4
                                                Button {
                                                    objectName: canStop || projectRow.status === "stopping"
                                                               ? "stopProjectButton" : "runProjectButton"
                                                    property string actionProjectId: projectRow.projectId
                                                    readonly property bool canStop: projectRow.status === "running" ||
                                                                                   projectRow.status === "starting" ||
                                                                                   projectRow.status === "stopping"
                                                    text: canStop ? "Stop" : "Run"
                                                    width: 72
                                                    height: 30
                                                    fixedWidth: 72
                                                    enabled: !!screen.projectList && !screen.projectList.busy &&
                                                             (canStop
                                                              ? projectRow.status !== "stopping" &&
                                                                !!screen.projectList.stopProject
                                                              : !!screen.projectList.runProject &&
                                                                projectRow.instanceCount > 0 &&
                                                                projectRow.status !== "stopping")
                                                    Accessible.name: text + " " + projectRow.name
                                                    onClicked: {
                                                        if (!screen.projectList)
                                                            return
                                                        if (canStop && screen.projectList.stopProject)
                                                            screen.projectList.stopProject(actionProjectId)
                                                        else if (!canStop && screen.projectList.runProject)
                                                            screen.projectList.runProject(actionProjectId)
                                                    }
                                                }
                                                Button {
                                                    objectName: "removeProjectButton"
                                                    text: "Delete"
                                                    width: 76
                                                    height: 30
                                                    fixedWidth: 76
                                                    Accessible.name: "Remove " + projectRow.name + " from StackPad"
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

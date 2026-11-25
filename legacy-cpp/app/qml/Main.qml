import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Window
import StackPad

Window {
    id: shell
    width: 1100
    height: 720
    minimumWidth: 760
    minimumHeight: 520
    title: "StackPad"
    visible: true
    color: Theme.background

    property alias searchText: searchField.text
    property var projectList: null
    property var addProject: null
    property bool showingAddProject: false
    readonly property bool showingProjectDetail: !!projectList && !!projectList.projectDetail
    property string pendingLeave: ""
    property bool allowClose: false
    property bool closeAfterSave: false

    onProjectListChanged: {
        if (projectList) {
            searchField.text = projectList.searchText
        }
    }

    Connections {
        target: shell.projectList
        ignoreUnknownSignals: true
        function onSearchTextChanged() {
            if (searchField.text !== shell.projectList.searchText)
                searchField.text = shell.projectList.searchText
        }
    }

    Shortcut {
        sequence: "Ctrl+K"
                                 onActivated: {
            searchField.forceActiveFocus()
            searchField.selectAll()
                             }
    }

    function requestLeave(destination) {
        if (!showingAddProject) {
            if (destination === "projects") {
                if (projectList && projectList.closeProjectDetail)
                    projectList.closeProjectDetail()
                return
            }
            showingAddProject = destination === "add"
            return
        }
        if (!addProject || !addProject.dirty) {
            if (addProject) addProject.cancel()
            showingAddProject = false
            if (destination === "close") {
                allowClose = true
                close()
            }
            return
        }
        if (addProject.busy)
            return
        pendingLeave = destination
        unsavedDraftConfirmation.open()
    }

    function completeLeave(discard) {
        const destination = pendingLeave
        pendingLeave = ""
        unsavedDraftConfirmation.close()
        if (discard && addProject)
            addProject.cancel()
        if (destination === "close") {
            allowClose = true
            close()
        } else {
            showingAddProject = destination === "add"
        }
    }

    onClosing: function(close) {
        if (allowClose)
            return
        if (!showingAddProject)
            return
        if (addProject && addProject.busy) {
            close.accepted = false
            return
        }
        if (addProject && addProject.dirty) {
            close.accepted = false
            requestLeave("close")
            return
        }
        if (addProject) addProject.cancel()
        showingAddProject = false
    }

    Connections {
        target: shell.addProject
        function onSaved(projectId) {
            if (shell.projectList) shell.projectList.refresh()
            shell.showingAddProject = false
            if (shell.closeAfterSave) {
                shell.closeAfterSave = false
                shell.allowClose = true
                shell.close()
            }
        }
        function onErrorTextChanged() {
            if (shell.addProject && shell.addProject.errorText)
                shell.closeAfterSave = false
        }
        function onCancelled() {
            shell.showingAddProject = false
            shell.pendingLeave = ""
        }
    }

    RowLayout {
        anchors.fill: parent
        spacing: 0

        Rectangle {
            Layout.fillHeight: true
            Layout.preferredWidth: Theme.sidebarWidth
            color: Theme.sidebar
            ColumnLayout {
                anchors.fill: parent
                anchors.topMargin: 18
                spacing: 20
                Button {
                    id: projectsNavButton
                    objectName: "projectsNavButton"
                    Layout.alignment: Qt.AlignHCenter
                    Layout.preferredWidth: 64
                    Layout.preferredHeight: 60
                    Accessible.name: "Projects"
                    Accessible.role: Accessible.Button
                    background: Rectangle {
                        radius: Theme.radius
                        color: Theme.selected
                    }
                    onClicked: shell.requestLeave("projects")
                    contentItem: Column {
                        spacing: 5
                        Image {
                            anchors.horizontalCenter: parent.horizontalCenter
                            source: "qrc:/qt/qml/StackPad/assets/projects.svg"
                            sourceSize.width: 20
                            sourceSize.height: 20
                        }
                        Text {
                            anchors.horizontalCenter: parent.horizontalCenter
                            text: "Projects"
                            color: Theme.text
                            font.family: Theme.fontFamily
                             font.pixelSize: 12
                        }
                    }
                }
                Item { Layout.fillHeight: true }
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0

            Rectangle {
                Layout.fillWidth: true
                Layout.preferredHeight: Theme.topBarHeight
                color: Theme.background
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 28
                    anchors.rightMargin: 28
                    Text {
                        text: shell.showingAddProject ? "Add project" :
                              shell.showingProjectDetail && shell.projectList &&
                              shell.projectList.projectDetail
                              ? shell.projectList.projectDetail.name : "Projects"
                        color: Theme.text
                        font.family: Theme.fontFamily
                        font.pixelSize: 20
                        font.weight: Font.DemiBold
                    }
                    Item { Layout.fillWidth: true }
                    Rectangle {
                        Layout.preferredWidth: 320
                        Layout.preferredHeight: 38
                        color: Theme.panel
                        radius: Theme.radius
                        border.color: searchField.activeFocus ? Theme.accent : Theme.border
                        RowLayout {
                            anchors.fill: parent
                            spacing: 8
                            Image {
                                Layout.leftMargin: 10
                                source: "qrc:/qt/qml/StackPad/assets/search.svg"
                                sourceSize.width: 20
                                sourceSize.height: 20
                            }
                            TextField {
                                id: searchField
                                objectName: "searchField"
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                Accessible.name: "Search projects"
                                placeholderText: "Search projects..."
                                onTextChanged: {
                                    if (shell.projectList)
                                        shell.projectList.searchText = text
                                }
                                selectByMouse: true
                                color: Theme.text
                                placeholderTextColor: Theme.mutedText
                                font.family: Theme.fontFamily
                                font.pixelSize: 13
                                background: Rectangle {
                                    color: "transparent"
                                    border.width: 0
                                }
                            }
                            Text {
                                Layout.rightMargin: 10
                                text: "Ctrl+K"
                                color: Theme.mutedText
                                font.family: Theme.fontFamily
                                 font.pixelSize: 12
                            }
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

            Item {
                objectName: "workspace"
                Layout.fillWidth: true
                Layout.fillHeight: true
                Projects {
                    anchors.fill: parent
                    projectList: shell.projectList
                    addProject: shell.addProject
                    visible: !shell.showingAddProject && !shell.showingProjectDetail
                    onAddProjectRequested: shell.requestLeave("add")
                }
                Loader {
                    anchors.fill: parent
                    active: shell.showingProjectDetail && !shell.showingAddProject
                    sourceComponent: Component {
                        ProjectDetail {
                            anchors.fill: parent
                            project: shell.projectList ? shell.projectList.projectDetail : null
                        }
                    }
                }
                AddProject {
                    id: addProjectScreen
                    anchors.fill: parent
                    addProject: shell.addProject
                    visible: shell.showingAddProject
                    onLeaveRequested: shell.requestLeave("projects")
                    onSaveConfirmationRequested: saveProjectConfirmation.open()
                }
            }

            Rectangle {
                Layout.fillWidth: true
                Layout.preferredHeight: Theme.statusBarHeight
                color: Theme.sidebar
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 24
                    anchors.rightMargin: 24
                    spacing: 22
                    RowLayout {
                        spacing: 7
                        Rectangle { width: 6; height: 6; radius: 3; color: Theme.mutedText }
                        Text { text: "Running"; color: Theme.mutedText; font.pixelSize: 12; font.family: Theme.fontFamily }
                        Text {
                            objectName: "runningCountValue"
                            text: shell.projectList && shell.projectList.runningCount !== undefined
                                  ? shell.projectList.runningCount : 0
                            color: Theme.text
                            font.pixelSize: 12
                            font.family: Theme.fontFamily
                        }
                    }
                    RowLayout {
                        spacing: 7
                        Text { text: "CPU"; color: Theme.mutedText; font.pixelSize: 12; font.family: Theme.fontFamily }
                        Text {
                            objectName: "cpuValue"
                            text: Number(shell.projectList && shell.projectList.cpuPercent !== undefined
                                         ? shell.projectList.cpuPercent : 0).toFixed(1)
                            color: Theme.text
                            font.pixelSize: 12
                            font.family: Theme.fontFamily
                        }
                        Text { text: "%"; color: Theme.mutedText; font.pixelSize: 12; font.family: Theme.fontFamily }
                    }
                    RowLayout {
                        spacing: 7
                        Text { text: "Memory"; color: Theme.mutedText; font.pixelSize: 12; font.family: Theme.fontFamily }
                        Text {
                            objectName: "memoryValue"
                            text: Number(shell.projectList && shell.projectList.memoryBytes !== undefined
                                         ? shell.projectList.memoryBytes / 1048576 : 0).toFixed(1)
                            color: Theme.text
                            font.pixelSize: 12
                            font.family: Theme.fontFamily
                        }
                        Text { text: "MB"; color: Theme.mutedText; font.pixelSize: 12; font.family: Theme.fontFamily }
                    }
                    Item { Layout.fillWidth: true }
                    Text { text: "StackPad"; color: Theme.mutedText; font.pixelSize: 12; font.family: Theme.fontFamily }
                }
                Rectangle {
                    anchors.top: parent.top
                    width: parent.width
                    height: 1
                    color: Theme.border
                }
            }
        }
    }

    Dialog {
        id: saveProjectConfirmation
        objectName: "saveProjectConfirmation"
        modal: true
        anchors.centerIn: parent
        width: Math.min(shell.width - 32, 420)
        title: "Save project?"
        standardButtons: Dialog.NoButton
        ColumnLayout {
            width: parent.width
            Label {
                Layout.fillWidth: true
                text: "Add this project and its selected instances to StackPad?"
                color: Theme.text
                font.family: Theme.fontFamily
                wrapMode: Text.Wrap
            }
            RowLayout {
                Layout.alignment: Qt.AlignRight
                Button {
                    objectName: "cancelSaveProjectButton"
                    text: "Cancel"
                    onClicked: {
                        shell.closeAfterSave = false
                        saveProjectConfirmation.close()
                    }
                }
                Button {
                    objectName: "confirmSaveProjectButton"
                    text: "Save project"
                    highlighted: true
                    enabled: !!shell.addProject && !shell.addProject.busy
                    onClicked: {
                        shell.closeAfterSave = false
                        saveProjectConfirmation.close()
                        shell.addProject.save()
                    }
                }
            }
        }
    }

    Dialog {
        id: unsavedDraftConfirmation
        objectName: "unsavedDraftConfirmation"
        modal: true
        anchors.centerIn: parent
        width: Math.min(shell.width - 32, 460)
        title: "Unsaved project"
        standardButtons: Dialog.NoButton
        closePolicy: Popup.NoAutoClose
        ColumnLayout {
            width: parent.width
            Label {
                Layout.fillWidth: true
                text: "Save this project before leaving?"
                color: Theme.text
                font.family: Theme.fontFamily
                wrapMode: Text.Wrap
            }
            RowLayout {
                Layout.alignment: Qt.AlignRight
                Button {
                    objectName: "keepEditingButton"
                    text: "Keep editing"
                    onClicked: {
                        shell.pendingLeave = ""
                        unsavedDraftConfirmation.close()
                    }
                }
                Button {
                    objectName: "discardDraftButton"
                    text: "Discard"
                    enabled: !shell.addProject || !shell.addProject.busy
                    onClicked: shell.completeLeave(true)
                }
                Button {
                    objectName: "saveDraftAndLeaveButton"
                    text: "Save"
                    highlighted: true
                    enabled: !!shell.addProject && !shell.addProject.busy
                    onClicked: {
                        const destination = shell.pendingLeave
                        shell.closeAfterSave = false
                        if (shell.addProject.prepareSave()) {
                            unsavedDraftConfirmation.close()
                            shell.pendingLeave = ""
                            shell.closeAfterSave = destination === "close"
                            addProjectScreen.requestSaveConfirmation()
                        }
                    }
                }
            }
        }
    }

}

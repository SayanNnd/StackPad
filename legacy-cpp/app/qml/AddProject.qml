import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import QtQml.Models
import StackPad

Item {
    id: screen
    objectName: "addProjectScreen"
    property var addProject: null
    signal leaveRequested()
    signal saveConfirmationRequested()
    readonly property var rows: addProject ? addProject.instances : null
    function requestSaveConfirmation() { saveConfirmationRequested() }

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: 40
        anchors.rightMargin: 40
        anchors.topMargin: 16
        anchors.bottomMargin: 12
        spacing: 10

        RowLayout {
            Layout.fillWidth: true
            Label {
                text: "Projects   /   Add project"
                color: Theme.mutedText
                font.family: Theme.fontFamily
                font.pixelSize: 14
                Accessible.name: "Projects"
            }
            Item { Layout.fillWidth: true }
            Button {
                objectName: "cancelAddProjectButton"
                text: "Cancel"
                Accessible.name: "Cancel adding project"
                onClicked: screen.leaveRequested()
            }
        }

        RowLayout {
            Layout.fillWidth: true
            ColumnLayout {
                spacing: 3
                Label {
                    text: "Add project"
                    color: Theme.text
                    font.family: Theme.fontFamily
                    font.pixelSize: 26
                    font.weight: Font.DemiBold
                }
                Label {
                    text: "Choose a folder. Bring your whole stack along."
                    color: Theme.mutedText
                    font.family: Theme.fontFamily
                    font.pixelSize: 14
                }
            }
            Item { Layout.fillWidth: true }
        }

        Card {
            Layout.fillWidth: true
            Layout.preferredHeight: 112
            RowLayout {
                anchors.fill: parent
                spacing: 14
                Image {
                    source: "qrc:/qt/qml/StackPad/assets/folder.svg"
                    sourceSize.width: 20
                    sourceSize.height: 20
                    Layout.preferredWidth: 20
                    Layout.preferredHeight: 20
                    Accessible.name: "Project folder"
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 3
                    Label {
                        objectName: "projectFolderValue"
                        Layout.fillWidth: true
                        text: screen.addProject ? screen.addProject.folder : ""
                        color: Theme.text
                        font.family: Theme.fontFamily
                        elide: Text.ElideMiddle
                        Accessible.name: "Project folder"
                    }
                    Label {
                        objectName: "projectFolderError"
                        visible: !!screen.addProject &&
                                 !!screen.addProject.validationErrors.folder
                        text: visible ? screen.addProject.validationErrors.folder : ""
                        Layout.fillWidth: true
                        color: Theme.failedText
                        wrapMode: Text.Wrap
                        Accessible.role: Accessible.AlertMessage
                    }
                    Label {
                        text: "Drop a different project folder here, or browse to change it."
                        color: Theme.mutedText
                        font.family: Theme.fontFamily
                        font.pixelSize: 14
                    }
                }
                Button {
                    objectName: "browseFolderButton"
                    text: "Browse folder"
                    Accessible.name: "Browse for project folder"
                    onClicked: if (screen.addProject) screen.addProject.chooseFolder()
                }
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 4
            RowLayout {
                Layout.fillWidth: true
                Label {
                    text: "Detected setup"
                    color: Theme.text
                    font.family: Theme.fontFamily
                    font.pixelSize: 17
                    font.weight: Font.DemiBold
                }
                Item { Layout.fillWidth: true }
                Label {
                    text: {
                        if (!instanceRepeater) return "0 selected"
                        let selected = 0
                        for (let i = 0; i < instanceRepeater.count; ++i) {
                            const row = instanceRepeater.itemAt(i)
                            if (row && row.selected) ++selected
                        }
                        return selected + " of " + instanceRepeater.count + " selected"
                    }
                    color: Theme.mutedText
                    font.family: Theme.fontFamily
                    font.pixelSize: 14
                    Accessible.name: text
                }
            }
            Label {
                text: "Select the instances to add to this project."
                color: Theme.mutedText
                font.family: Theme.fontFamily
                font.pixelSize: 14
            }
        }

        Label {
            visible: !!screen.addProject && !!screen.addProject.errorText
            text: visible ? screen.addProject.errorText : ""
            Layout.fillWidth: true
            color: Theme.failedText
            wrapMode: Text.Wrap
            Accessible.role: Accessible.AlertMessage
        }

        Label {
            objectName: "instanceSelectionError"
            visible: !!screen.addProject &&
                     !!screen.addProject.validationErrors.instances
            text: visible ? screen.addProject.validationErrors.instances : ""
            Layout.fillWidth: true
            color: Theme.failedText
            wrapMode: Text.Wrap
            Accessible.role: Accessible.AlertMessage
        }

        Flickable {
            objectName: "detectedInstances"
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 40
            clip: true
            contentWidth: width
            contentHeight: cards.height
            boundsBehavior: Flickable.StopAtBounds
            Column {
                id: cards
                width: parent.width
                spacing: 10
                Repeater {
                    id: instanceRepeater
                    model: screen.rows
                    delegateModelAccess: DelegateModel.ReadWrite
                    delegate: Card {
                        id: instanceCard
                        required property string instanceId
                        required property string name
                        required property string workingDir
                        required property string stack
                        required property string command
                        required property bool selected
                        required property int index
                        objectName: "instanceCard_" + instanceId
                        width: cards.width
                        height: 88
                        enabled: !screen.addProject || !screen.addProject.busy
                        RowLayout {
                            anchors.fill: parent
                            anchors.margins: 8
                            spacing: 12
                            CheckBox {
                                objectName: "instanceSelectedCheckBox_" + instanceCard.instanceId
                                checked: instanceCard.selected
                                Accessible.name: "Include " + instanceCard.name
                                onToggled: instanceCard.selected = checked
                            }
                            ColumnLayout {
                                Layout.preferredWidth: 0
                                Layout.fillWidth: true
                                spacing: 2
                                TextField {
                                    objectName: "instanceNameField_" + instanceCard.instanceId
                                    Layout.fillWidth: true
                                    text: instanceCard.name
                                    Accessible.name: "Instance name"
                                    selectByMouse: true
                                    onEditingFinished: instanceCard.name = text
                                    color: Theme.text
                                    font.family: Theme.fontFamily
                                    background: Rectangle { color: "transparent"; border.width: 0 }
                                }
                                Label {
                                    objectName: "instanceNameError_" + instanceCard.instanceId
                                    visible: !!screen.addProject &&
                                             !!screen.addProject.validationErrors[instanceCard.instanceId + ".name"]
                                    text: visible ? screen.addProject.validationErrors[instanceCard.instanceId + ".name"] : ""
                                    Layout.fillWidth: true
                                    color: Theme.failedText
                                    wrapMode: Text.Wrap
                                    Accessible.role: Accessible.AlertMessage
                                }
                                TextField {
                                    objectName: "instanceFolderField_" + instanceCard.instanceId
                                    Layout.fillWidth: true
                                    text: instanceCard.workingDir
                                    Accessible.name: "Instance working folder"
                                    selectByMouse: true
                                    onEditingFinished: instanceCard.workingDir = text
                                    color: Theme.mutedText
                                    font.family: Theme.fontFamily
                                    font.pixelSize: 14
                                    background: Rectangle { color: "transparent"; border.width: 0 }
                                }
                                Label {
                                    visible: !!screen.addProject &&
                                             !!screen.addProject.validationErrors[instanceCard.instanceId + ".folder"]
                                    text: visible ? screen.addProject.validationErrors[instanceCard.instanceId + ".folder"] : ""
                                    Layout.fillWidth: true
                                    color: Theme.failedText
                                    wrapMode: Text.Wrap
                                }
                            }
                            ColumnLayout {
                                Layout.preferredWidth: 0
                                Layout.fillWidth: true
                                spacing: 2
                                Label {
                                    text: "COMMAND"
                                    color: Theme.mutedText
                                    font.family: Theme.fontFamily
                                    font.pixelSize: 12
                                }
                                TextField {
                                    objectName: "instanceCommandField_" + instanceCard.instanceId
                                    Layout.fillWidth: true
                                    text: instanceCard.command
                                    Accessible.name: "Instance command"
                                    selectByMouse: true
                                    onEditingFinished: instanceCard.command = text
                                    color: Theme.text
                                    font.family: Theme.fontFamily
                                    background: Rectangle { color: "transparent"; border.width: 0 }
                                }
                                Label {
                                    visible: !!screen.addProject &&
                                             !!screen.addProject.validationErrors[instanceCard.instanceId + ".command"]
                                    text: visible ? screen.addProject.validationErrors[instanceCard.instanceId + ".command"] : ""
                                    Layout.fillWidth: true
                                    color: Theme.failedText
                                    wrapMode: Text.Wrap
                                }
                            }
                            Badge {
                                text: instanceCard.stack
                                stackName: instanceCard.stack
                                Accessible.name: "Stack: " + instanceCard.stack
                            }
                        }
                    }
                }
                Label {
                    visible: !!screen.addProject && !screen.addProject.busy &&
                             screen.rows && screen.rows.count === 0
                    text: "No runnable setup detected. You can add an instance."
                    color: Theme.mutedText
                    font.family: Theme.fontFamily
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            Button {
                objectName: "addCustomInstanceButton"
                text: "+  Add custom instance"
                Accessible.name: "Add custom instance"
                enabled: !!screen.addProject && !screen.addProject.busy
                onClicked: screen.addProject.addCustomInstance()
            }
            Item { Layout.fillWidth: true }
        }

        RowLayout {
            Layout.fillWidth: true
            Label {
                text: "You can change commands and environment variables later."
                color: Theme.mutedText
                font.family: Theme.fontFamily
                font.pixelSize: 14
                wrapMode: Text.Wrap
            }
            Item { Layout.fillWidth: true }
            Button {
                objectName: "saveProjectButton"
                text: screen.addProject && screen.addProject.busy ? "Saving…" : "Save project"
                highlighted: true
                enabled: !!screen.addProject && !screen.addProject.busy
                Accessible.name: "Save project"
                onClicked: {
                    if (screen.addProject && screen.addProject.prepareSave())
                        screen.requestSaveConfirmation()
                }
            }
        }
    }

    FolderDialog {
        id: folderDialog
        title: "Choose project folder"
        onAccepted: if (screen.addProject) screen.addProject.setFolder(selectedFolder)
    }

    Connections {
        target: screen.addProject
        ignoreUnknownSignals: true
        function onChooseFolderRequested() { folderDialog.open() }
    }
}

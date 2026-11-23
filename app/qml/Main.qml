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

    onProjectListChanged: {
        if (projectList) {
            searchField.text = projectList.searchText
        }
    }

    Connections {
        target: shell.projectList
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
                            font.pixelSize: 11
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
                        text: "Projects"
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
                                font.pixelSize: 11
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
                        Text { text: "Running"; color: Theme.mutedText; font.pixelSize: 11; font.family: Theme.fontFamily }
                        Text { objectName: "runningCountValue"; text: "0"; color: Theme.text; font.pixelSize: 11; font.family: Theme.fontFamily }
                    }
                    RowLayout {
                        spacing: 7
                        Text { text: "CPU"; color: Theme.mutedText; font.pixelSize: 11; font.family: Theme.fontFamily }
                        Text { objectName: "cpuValue"; text: "0"; color: Theme.text; font.pixelSize: 11; font.family: Theme.fontFamily }
                        Text { text: "%"; color: Theme.mutedText; font.pixelSize: 11; font.family: Theme.fontFamily }
                    }
                    RowLayout {
                        spacing: 7
                        Text { text: "Memory"; color: Theme.mutedText; font.pixelSize: 11; font.family: Theme.fontFamily }
                        Text { objectName: "memoryValue"; text: "0"; color: Theme.text; font.pixelSize: 11; font.family: Theme.fontFamily }
                        Text { text: "MB"; color: Theme.mutedText; font.pixelSize: 11; font.family: Theme.fontFamily }
                    }
                    Item { Layout.fillWidth: true }
                    Text { text: "StackPad"; color: Theme.mutedText; font.pixelSize: 11; font.family: Theme.fontFamily }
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
}

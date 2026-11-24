import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import StackPad

Item {
    id: panel
    property var logViewModel: null
    property bool logAvailable: false
    signal openLogRequested()

    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.spacing

        ColumnLayout {
            Layout.fillWidth: true
            RowLayout {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                TextField {
                    id: searchField
                    objectName: "logSearchField"
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    placeholderText: "Search logs"
                    Accessible.name: "Search logs"
                    onTextChanged: if (panel.logViewModel) panel.logViewModel.setSearchText(text)
                }
                Button {
                    objectName: "errorsOnlyButton"
                    text: panel.logViewModel && panel.logViewModel.errorsOnly ? "All lines" : "Errors only"
                    checkable: true
                    checked: !!panel.logViewModel && panel.logViewModel.errorsOnly
                    Accessible.name: "Show errors only"
                    onClicked: if (panel.logViewModel) panel.logViewModel.setErrorsOnly(checked)
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Button {
                    objectName: "autoScrollButton"
                    text: panel.logViewModel && panel.logViewModel.autoScroll ? "Following" : "Auto-scroll"
                    checkable: true
                    checked: !!panel.logViewModel && panel.logViewModel.autoScroll
                    Accessible.name: "Toggle log auto-scroll"
                    onClicked: if (panel.logViewModel)
                                   panel.logViewModel.setAutoScroll(!panel.logViewModel.autoScroll)
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Button {
                    objectName: "clearLogsButton"
                    text: "Clear"
                    Accessible.name: "Clear visible logs"
                    onClicked: if (panel.logViewModel) panel.logViewModel.clear()
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Button {
                    objectName: "openLogButton"
                    text: "Open log file"
                    enabled: panel.logAvailable
                    Accessible.name: "Open saved log file"
                    onClicked: panel.openLogRequested()
                }
            }
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.fillHeight: true
            color: Theme.panel
            radius: Theme.radius
            border.color: Theme.border

            Flickable {
                id: logList
                objectName: "logList"
                anchors.fill: parent
                anchors.margins: Theme.spacing
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                contentWidth: width
                contentHeight: logRows.height
                property alias count: linesRepeater.count
                property bool resetting: false
                property real savedContentY: 0

                function scrollToEnd() {
                    contentY = Math.max(0, contentHeight - height)
                }
                function restoreAfterReset() {
                    if (panel.logViewModel && panel.logViewModel.autoScroll) {
                        scrollToEnd()
                    } else {
                        contentY = Math.max(0, Math.min(savedContentY, contentHeight - height))
                    }
                    resetting = false
                }

                onCountChanged: {
                    if (!resetting && panel.logViewModel && panel.logViewModel.autoScroll)
                        Qt.callLater(function() {
                            if (panel.logViewModel && panel.logViewModel.autoScroll)
                                scrollToEnd()
                        })
                }

                Connections {
                    target: panel.logViewModel ? panel.logViewModel.lines : null
                    function onModelAboutToBeReset() {
                        logList.savedContentY = logList.contentY
                        logList.resetting = true
                    }
                    function onModelReset() {
                        Qt.callLater(logList.restoreAfterReset)
                    }
                }

                Column {
                    id: logRows
                    width: logList.width
                    Repeater {
                        id: linesRepeater
                        model: panel.logViewModel ? panel.logViewModel.lines : null
                        delegate: Item {
                            id: line
                            objectName: "logLine_" + line.index
                            required property string timestamp
                            required property string stream
                            required property string text
                            required property bool errorLooking
                            required property int index
                            width: logRows.width
                            height: Math.max(22, content.implicitHeight + 4)
                            property color color: errorLooking ? Theme.failedText : Theme.text
                            property int textFormat: Text.PlainText

                            RowLayout {
                                id: content
                                anchors.fill: parent
                                spacing: Theme.spacing
                                Text {
                                    text: line.timestamp
                                    textFormat: Text.PlainText
                                    color: Theme.mutedText
                                    font.family: "Consolas"
                                    Layout.preferredWidth: 76
                                    Accessible.ignored: true
                                }
                                Text {
                                    text: line.stream
                                    textFormat: Text.PlainText
                                    color: Theme.mutedText
                                    font.family: "Consolas"
                                    Layout.preferredWidth: 48
                                    Accessible.ignored: true
                                 }
                                Text {
                                    objectName: "logText_" + line.index
                                    text: line.text
                                    textFormat: Text.PlainText
                                    color: line.color
                                    font.family: "Consolas"
                                    wrapMode: Text.Wrap
                                    Layout.fillWidth: true
                                    Accessible.name: line.timestamp + " " + line.stream + ": " + line.text
                                }
                            }
                        }
                    }
                }

                Label {
                    anchors.centerIn: parent
                    visible: logList.count === 0
                    text: "No log output yet"
                    color: Theme.mutedText
                    font.family: Theme.fontFamily
                    Accessible.name: text
                }
            }
        }
    }
}

import QtQuick
import QtQuick.Controls
import StackPad

Label {
    id: pill
    property string status: "stopped"
    property bool isRunning: status.toLowerCase() === "running"
    property color foreground: status === "running" ? Theme.runningText
                               : status === "failed" ? Theme.failedText
                               : status === "starting" ? Theme.startingText : Theme.mutedText
    text: status
    color: foreground
    leftPadding: 18
    rightPadding: 7
    rightInset: Math.max(0, width - Math.ceil(labelMetrics.advanceWidth) -
                         leftPadding - rightPadding)
    topPadding: 4
    bottomPadding: 4
    font.family: Theme.fontFamily
    font.pixelSize: 12
    TextMetrics {
        id: labelMetrics
        font: pill.font
        text: pill.text
    }
    Rectangle {
        objectName: "statusDot"
        anchors.left: parent.left
        anchors.leftMargin: 7
        anchors.verticalCenter: parent.verticalCenter
        width: 6
        height: 6
        radius: 3
        color: isRunning ? Theme.runningDot : Theme.stoppedDot
        SequentialAnimation on opacity {
            running: isRunning && visible
            loops: Animation.Infinite
            NumberAnimation { to: 0.78; duration: 1100; easing.type: Easing.InOutSine }
            NumberAnimation { to: 1; duration: 1100; easing.type: Easing.InOutSine }
        }
    }
    background: Rectangle {
        radius: height / 2
        color: status === "running" ? Theme.running
             : status === "failed" ? Theme.failed
             : status === "starting" ? Theme.starting : Theme.stopped
    }
}

import QtQuick
import QtQuick.Controls
import StackPad

Label {
    property string status: "stopped"
    property color foreground: status === "running" ? Theme.runningText
                               : status === "failed" ? Theme.failedText
                               : status === "starting" ? Theme.startingText : Theme.mutedText
    text: status
    color: foreground
    padding: 6
    font.family: Theme.fontFamily
    font.pixelSize: 12
    background: Rectangle {
        radius: height / 2
        color: status === "running" ? Theme.running
             : status === "failed" ? Theme.failed
             : status === "starting" ? Theme.starting : Theme.stopped
    }
}

import QtQuick
import QtQuick.Controls
import StackPad

Label {
    property string stackName: text
    color: Theme.stackBadgeTextColor(stackName)
    horizontalAlignment: Text.AlignHCenter
    width: 64
    padding: 4
    font.family: Theme.fontFamily
    font.pixelSize: 12
    background: Rectangle { radius: 5; color: Theme.stackBadgeColor(stackName) }
}

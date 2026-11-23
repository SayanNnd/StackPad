import QtQuick
import StackPad

Rectangle {
    default property alias content: body.data
    color: Theme.panel
    radius: Theme.radius
    border.color: Theme.border
    border.width: 1
    implicitWidth: body.implicitWidth + Theme.spacing * 4
    implicitHeight: body.implicitHeight + Theme.spacing * 4
    Item {
        id: body
        anchors.fill: parent
        anchors.margins: Theme.spacing * 2
    }
}

import QtQuick
import StackPad

Rectangle {
    default property alias content: row.data
    property bool selected: false
    color: selected ? Theme.selected : "transparent"
    implicitHeight: 48
    border.color: Theme.border
    border.width: 0
    Item {
        id: row
        anchors.fill: parent
        anchors.leftMargin: Theme.spacing * 2
        anchors.rightMargin: Theme.spacing * 2
    }
}

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Controls.Basic
import StackPad

Controls.Button {
    id: control
    property string iconText: ""
    enabled: text.trim().length > 0
    Accessible.name: text
    Controls.ToolTip.visible: hovered && text.trim().length > 0
    Controls.ToolTip.text: text
    implicitWidth: 36
    implicitHeight: 36
    font.family: Theme.fontFamily
    font.pixelSize: 16
    background: Rectangle {
        radius: Theme.radius
        color: control.down ? Theme.panel : "transparent"
        border.color: control.activeFocus ? Theme.text : "transparent"
        border.width: control.activeFocus ? 2 : 0
    }
    contentItem: Text {
        text: control.iconText
        color: control.enabled ? Theme.mutedText : Theme.border
        font: control.font
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }
}

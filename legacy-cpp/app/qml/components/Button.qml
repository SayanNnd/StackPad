import QtQuick
import QtQuick.Controls as Controls
import StackPad

Controls.Button {
    id: control
    property real fixedWidth: 140
    implicitWidth: fixedWidth
    implicitHeight: 38
    leftPadding: 16
    rightPadding: 16
    font.family: Theme.fontFamily
    font.pixelSize: 14
    contentItem: Text {
        text: control.text
        font: control.font
        color: Theme.text
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }
    palette.button: highlighted ? Theme.accent : Theme.panel
    palette.buttonText: Theme.text
    background: Rectangle {
        radius: Theme.radius
        color: !control.enabled ? Theme.stopped
              : control.down ? Qt.darker(control.highlighted ? Theme.accent : Theme.panel, 1.2)
              : control.highlighted ? Theme.accent : Theme.panel
        border.color: control.activeFocus ? Theme.text : Theme.border
        border.width: control.activeFocus ? 2 : 1
    }
}

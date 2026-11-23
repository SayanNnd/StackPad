import QtQuick
import QtQuick.Controls as Controls
import StackPad

Controls.TabBar {
    id: control
    background: Rectangle { color: "transparent"; border.color: Theme.border }
    contentItem: Row {
        spacing: Theme.spacing
        Repeater {
            model: control.contentModel
        }
    }
}

pragma Singleton
import QtQuick

QtObject {
    readonly property color background: "#0f1823"
    readonly property color panel: "#16212f"
    readonly property color sidebar: "#111c29"
    readonly property color border: "#263446"
    readonly property color accent: "#3987ff"
    readonly property color text: "#e6edf5"
    readonly property color mutedText: "#91a1b5"
    readonly property color running: "#18362f"
    readonly property color stopped: "#24303e"
    readonly property color starting: "#3b3224"
    readonly property color failed: "#3a2330"
    readonly property color badge: "#233143"
    readonly property color selected: "#1c3048"
    readonly property color runningText: "#8de0bd"
    readonly property color failedText: "#ff9cab"
    readonly property color startingText: "#f4ca78"
    readonly property int spacing: 8
    readonly property int radius: 8
    readonly property int sidebarWidth: 88
    readonly property int topBarHeight: 74
    readonly property int statusBarHeight: 32
    readonly property string fontFamily: Qt.application.font.family
}

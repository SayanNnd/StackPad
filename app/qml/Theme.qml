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
    readonly property color viteBadge: "#39334d"
    readonly property color nodeBadge: "#294136"
    readonly property color expoBadge: "#263e4b"
    readonly property color neutralBadge: "#303b49"
    readonly property color selected: "#1c3048"
    readonly property color runningText: "#8de0bd"
    readonly property color failedText: "#ff9cab"
    readonly property color startingText: "#f4ca78"
    readonly property color stoppedDot: "#ef6b75"
    readonly property color runningDot: "#65d6a4"
    function stackBadgeColor(name) {
        const key = String(name).toLowerCase()
        if (key === "vite") return viteBadge
        if (key === "node") return nodeBadge
        if (key === "expo") return expoBadge
        return neutralBadge
    }
    function stackBadgeTextColor(name) {
        const key = String(name).toLowerCase()
        if (key === "vite") return "#d5c9f0"
        if (key === "node") return "#bce4c9"
        if (key === "expo") return "#b9e4f0"
        return text
    }
    readonly property int spacing: 8
    readonly property int radius: 8
    readonly property int sidebarWidth: 88
    readonly property int topBarHeight: 74
    readonly property int statusBarHeight: 32
    readonly property string fontFamily: Qt.application.font.family
}

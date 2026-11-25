import QtQuick
import QtTest
import StackPad

Item {
    id: fixture
    width: 400
    height: 300
    visible: true

    TestCase {
        id: testCase
        name: "SharedComponents"
        when: windowShown

        SignalSpy {
            id: clickedSpy
            signalName: "clicked"
        }

        function init() {
            clickedSpy.clear()
        }

        function test_themeSingletonIsAvailable() {
            verify(Theme !== null, "StackPad Theme singleton is unavailable")
            verify(Theme.background !== undefined,
                   "Theme must expose the dark background color")
            verify(Theme.panel !== undefined,
                   "Theme must expose the panel color")
            verify(Theme.accent !== undefined,
                   "Theme must expose the accent color")
            verify(Theme.spacing !== undefined,
                   "Theme must expose shared spacing")
            verify(Theme.radius !== undefined,
                   "Theme must expose shared radii")
            verify(Theme.fontFamily !== undefined,
                   "Theme must expose the interface font")
        }

        function test_sharedComponentsCanBeCreated_data() {
            return [
                { tag: "Button", url: "qrc:/qt/qml/StackPad/components/Button.qml" },
                { tag: "StatusPill", url: "qrc:/qt/qml/StackPad/components/StatusPill.qml" },
                { tag: "Badge", url: "qrc:/qt/qml/StackPad/components/Badge.qml" },
                { tag: "Card", url: "qrc:/qt/qml/StackPad/components/Card.qml" },
                { tag: "TableRow", url: "qrc:/qt/qml/StackPad/components/TableRow.qml" },
                { tag: "TabBar", url: "qrc:/qt/qml/StackPad/components/TabBar.qml" },
                { tag: "IconButton", url: "qrc:/qt/qml/StackPad/components/IconButton.qml" }
            ]
        }

        function test_sharedComponentsCanBeCreated(row) {
            const component = Qt.createComponent(row.url)
            verify(component.status !== Component.Error,
                   row.tag + " failed to load: " + component.errorString())
            tryCompare(component, "status", Component.Ready, 3000,
                       row.tag + " did not become ready")

            const item = component.createObject(null)
            verify(item !== null,
                   row.tag + " failed to create: " + component.errorString())
            item.destroy()
        }

        function test_buttonClickAndDisabledState() {
            const component = Qt.createComponent(
                        "qrc:/qt/qml/StackPad/components/Button.qml")
            tryCompare(component, "status", Component.Ready, 3000,
                       "Button did not become ready: " + component.errorString())

            const button = createTemporaryObject(component, fixture,
                                                 { text: "Run", enabled: true })
            verify(button !== null, "Button failed to create")
            clickedSpy.target = button

            mouseClick(button)
            tryCompare(clickedSpy, "count", 1, 1000,
                       "enabled Button did not emit clicked")

            button.enabled = false
            mouseClick(button)
            compare(clickedSpy.count, 1,
                    "disabled Button emitted clicked")
            clickedSpy.target = null
        }

        function test_buttonDimensionsStayFixedAcrossStateLabels() {
            const component = Qt.createComponent(
                        "qrc:/qt/qml/StackPad/components/Button.qml")
            tryCompare(component, "status", Component.Ready, 3000,
                       "Button did not become ready: " + component.errorString())

            const fixedButton = createTemporaryObject(component, fixture,
                                                      { text: "Run", fixedWidth: 140 })
            verify(fixedButton !== null, "fixed-width Button failed to create")
            compare(fixedButton.implicitWidth, 140,
                    "Button did not apply its fixedWidth variant")
            const fixedHeight = fixedButton.implicitHeight

            fixedButton.text = "Stop"
            compare(fixedButton.implicitWidth, 140,
                    "fixed-width Button width changed from Run to Stop")
            compare(fixedButton.implicitHeight, fixedHeight,
                    "fixed-width Button height changed from Run to Stop")

            const button = createTemporaryObject(component, fixture,
                                                 { text: "Run" })
            verify(button !== null, "Button failed to create")
            const width = button.implicitWidth
            const height = button.implicitHeight

            button.text = "Stop"
            compare(button.implicitWidth, width,
                    "Button width changed from Run to Stop")
            compare(button.implicitHeight, height,
                    "Button height changed from Run to Stop")
        }

        function test_tabBarLaysOutAndSelectsTabs() {
            const source = `
                import QtQuick
                import QtQuick.Controls
                import StackPad as SP
                SP.TabBar {
                    width: 300
                    height: 40
                    property alias secondTab: second
                    TabButton { text: "Projects" }
                    TabButton { id: second; text: "Settings" }
                }`
            const component = Qt.createQmlObject(source, fixture,
                                                  "tabBarInteractionTest")
            verify(component !== null, "TabBar with native TabButtons failed to create")
            const second = component.secondTab
            verify(second.visible, "second TabButton is not visible")
            verify(second.width > 0, "second TabButton has no laid-out width")
            verify(second.x >= 0 && second.x + second.width <= component.width,
                   "second TabButton is not laid out within the TabBar")

            mouseClick(second)
            compare(component.currentIndex, 1,
                    "clicking the second TabButton did not select index 1")
            component.destroy()
        }

        function test_iconButtonHasAccessibleNameOrIsUnavailable() {
            const component = Qt.createComponent(
                        "qrc:/qt/qml/StackPad/components/IconButton.qml")
            tryCompare(component, "status", Component.Ready, 3000,
                       "IconButton did not become ready: " + component.errorString())

            const labeled = createTemporaryObject(component, fixture,
                                                  { text: "Open logs" })
            verify(labeled !== null, "labeled IconButton failed to create")
            compare(labeled.Accessible.name, "Open logs",
                    "IconButton did not expose its label accessibly")
            labeled.destroy()

            const unnamed = createTemporaryObject(component, fixture, { text: "" })
            verify(unnamed !== null, "blank IconButton failed to create")
            verify(unnamed.Accessible.name.trim().length > 0 || !unnamed.enabled,
                   "blank IconButton is enabled without an accessible name")
            unnamed.destroy()
        }
    }
}

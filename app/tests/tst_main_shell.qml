import QtQuick
import QtQuick.Controls
import QtQuick.Templates as T
import QtTest
import StackPad as SP

Item {
    width: 640
    height: 480
    visible: true

    TestCase {
        name: "MainShell"
        when: windowShown

        function createMain() {
            const component = Qt.createComponent(
                        "qrc:/qt/qml/StackPad/app/qml/Main.qml")
            tryCompare(component, "status", Component.Ready, 3000,
                       "Main.qml did not load: " + component.errorString())
            const shell = component.createObject(null)
            verify(shell !== null, "Main.qml failed to create")
            tryCompare(shell, "visible", true, 3000,
                       "Main window did not become visible")
            return shell
        }

        function descendants(item) {
            let result = []
            const children = item.children || []
            for (let i = 0; i < children.length; ++i) {
                result.push(children[i])
                result = result.concat(descendants(children[i]))
            }
            return result
        }

        function test_nativeWindowAndProjectsOnlySidebar() {
            const shell = createMain()
            try {
                verify(shell instanceof Window, "Main.qml root must be a native Window")
                verify((shell.flags & Qt.FramelessWindowHint) === 0,
                       "Main window must retain native Windows controls")

                const projects = findChild(shell, "projectsNavButton")
                verify(projects !== null, "Projects sidebar destination is missing")
                compare(projects.Accessible.name, "Projects",
                        "Projects destination must have accessible name Projects")
                verify(projects.enabled, "Projects destination must be enabled")
                const destinations = descendants(shell.contentItem).filter(function(item) {
                    return item.objectName.endsWith("NavButton") && item.enabled
                })
                compare(destinations.length, 1,
                        "Projects must be the only enabled sidebar destination")
                verify(findChild(shell, "logsNavButton") === null,
                       "Logs must not be a sidebar destination")
                verify(findChild(shell, "settingsNavButton") === null,
                       "Settings must not be a sidebar destination")
            } finally {
                shell.destroy()
            }
        }

        function test_oneSearchFieldAndCtrlKFocus() {
            const shell = createMain()
            try {
                const fields = descendants(shell.contentItem).filter(function(item) {
                    return item instanceof T.TextField
                })
                compare(fields.length, 1,
                        "Shell must expose exactly one actual search TextField")
                const search = fields[0]
                compare(search.objectName, "searchField",
                        "Search field must have stable objectName searchField")
                verify(search.visible && search.enabled,
                       "Project search field must be available")

                shell.requestActivate()
                tryCompare(shell, "active", true, 1000,
                           "Main window did not activate")
                search.focus = false
                keyClick(Qt.Key_K, Qt.ControlModifier, 0)
                tryCompare(search, "activeFocus", true, 1000,
                           "Ctrl+K did not focus the project search field")
                search.text = "instance name"
                compare(shell.searchText, "instance name",
                        "Shell searchText must mirror field edits")
            } finally {
                shell.destroy()
            }
        }

        function test_footerStartsWithHonestZeroAggregates() {
            const shell = createMain()
            try {
                const running = findChild(shell, "runningCountValue")
                const cpu = findChild(shell, "cpuValue")
                const memory = findChild(shell, "memoryValue")
                verify(running !== null, "Running-count footer value is missing")
                verify(cpu !== null, "CPU footer value is missing")
                verify(memory !== null, "Memory footer value is missing")
                compare(Number(running.text), 0, "Running count must start at zero")
                compare(Number(cpu.text), 0, "Total CPU must start at zero")
                compare(Number(memory.text), 0, "Memory must start at zero")
            } finally {
                shell.destroy()
            }
        }
    }
}

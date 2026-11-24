cmake_minimum_required(VERSION 3.28)
project(StackPad LANGUAGES CXX)

option(STACKPAD_BUILD_APP "Build the Qt Quick application" OFF)

include(FetchContent)
if(WIN32)
    FetchContent_Declare(
        libsodium
        URL https://download.libsodium.org/libsodium/releases/libsodium-1.0.22-stable-msvc.zip
        URL_HASH SHA256=e5c4112f60cf993d1dab5216e5bed5e20dc1e561041be98c57a260d6e67521d1
    )
    FetchContent_MakeAvailable(libsodium)
    set(SODIUM_DIR "${libsodium_SOURCE_DIR}")
    add_library(libsodium SHARED IMPORTED GLOBAL)
    set_target_properties(libsodium PROPERTIES
        IMPORTED_IMPLIB_DEBUG "${SODIUM_DIR}/x64/Debug/v143/dynamic/libsodium.lib"
        IMPORTED_LOCATION_DEBUG "${SODIUM_DIR}/x64/Debug/v143/dynamic/libsodium.dll"
        IMPORTED_IMPLIB_RELEASE "${SODIUM_DIR}/x64/Release/v143/dynamic/libsodium.lib"
        IMPORTED_LOCATION_RELEASE "${SODIUM_DIR}/x64/Release/v143/dynamic/libsodium.dll"
        IMPORTED_IMPLIB_RELWITHDEBINFO "${SODIUM_DIR}/x64/Release/v143/dynamic/libsodium.lib"
        IMPORTED_LOCATION_RELWITHDEBINFO "${SODIUM_DIR}/x64/Release/v143/dynamic/libsodium.dll"
        IMPORTED_IMPLIB_MINSIZEREL "${SODIUM_DIR}/x64/Release/v143/dynamic/libsodium.lib"
        IMPORTED_LOCATION_MINSIZEREL "${SODIUM_DIR}/x64/Release/v143/dynamic/libsodium.dll"
        INTERFACE_INCLUDE_DIRECTORIES "${SODIUM_DIR}/include")
endif()
FetchContent_Declare(
    nlohmann_json
    URL https://github.com/nlohmann/json/releases/download/v3.12.0/json.tar.xz
    URL_HASH SHA256=42f6e95cad6ec532fd372391373363b62a14af6d771056dbfc86160e6dfff7aa
)
FetchContent_MakeAvailable(nlohmann_json)

function(stackpad_target_defaults target)
    set_target_properties(${target} PROPERTIES
        CXX_STANDARD 23
        CXX_STANDARD_REQUIRED ON
        CXX_EXTENSIONS OFF
    )
    if(MSVC)
        target_compile_options(${target} PRIVATE /W4)
    else()
        target_compile_options(${target} PRIVATE -Wall -Wextra)
    endif()
endfunction()

add_library(stackpad_core STATIC core/src/detect.cpp core/src/logstore.cpp core/src/process_status.cpp core/src/urlscan.cpp core/src/classify.cpp core/src/session.cpp)
if(WIN32)
    target_sources(stackpad_core PRIVATE core/src/process_windows.cpp core/src/store.cpp)
    target_link_libraries(stackpad_core PRIVATE libsodium)
endif()
target_include_directories(stackpad_core PUBLIC core/include)
target_link_libraries(stackpad_core PRIVATE nlohmann_json::nlohmann_json)
stackpad_target_defaults(stackpad_core)

add_executable(stackpad-cli cli/main.cpp)
target_link_libraries(stackpad-cli PRIVATE stackpad_core)
stackpad_target_defaults(stackpad-cli)
if(WIN32)
    add_custom_command(TARGET stackpad-cli POST_BUILD COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE:libsodium>" "$<TARGET_FILE_DIR:stackpad-cli>")
endif()

include(CTest)
if(BUILD_TESTING)
    add_executable(testhelper tests/helpers/testhelper/main.cpp)
    stackpad_target_defaults(testhelper)
    add_subdirectory(core/tests)
    if(WIN32)
        add_custom_target(stackpad_test_runtime
            COMMAND ${CMAKE_COMMAND} -E copy_if_different "$<TARGET_FILE:libsodium>" "${CMAKE_CURRENT_BINARY_DIR}/core/tests")
        add_dependencies(stackpad_core_tests stackpad_test_runtime)
    endif()
endif()

if(STACKPAD_BUILD_APP)
    find_package(Qt6 6.11 REQUIRED COMPONENTS Core Gui Quick QuickControls2 Test)
    qt_standard_project_setup()
    qt_policy(SET QTP0001 NEW)
    qt_policy(SET QTP0004 NEW)

    qt_add_executable(stackpad WIN32 app/main.cpp)
    set_source_files_properties(app/qml/Theme.qml PROPERTIES QT_QML_SINGLETON_TYPE TRUE)
    set_source_files_properties(app/qml/Theme.qml PROPERTIES QT_RESOURCE_ALIAS Theme.qml)
    foreach(component Button StatusPill Badge Card TableRow TabBar IconButton)
        set_source_files_properties(app/qml/components/${component}.qml
            PROPERTIES QT_RESOURCE_ALIAS components/${component}.qml)
    endforeach()
    set_source_files_properties(app/qml/Projects.qml PROPERTIES QT_RESOURCE_ALIAS Projects.qml)
    set_source_files_properties(app/qml/ProjectDetail.qml PROPERTIES QT_RESOURCE_ALIAS app/qml/ProjectDetail.qml)
    set_source_files_properties(app/qml/LogsPanel.qml PROPERTIES QT_RESOURCE_ALIAS app/qml/LogsPanel.qml)
    set_source_files_properties(app/qml/assets/projects.svg PROPERTIES QT_RESOURCE_ALIAS assets/projects.svg)
    set_source_files_properties(app/qml/assets/search.svg PROPERTIES QT_RESOURCE_ALIAS assets/search.svg)
    foreach(icon folder run stop)
        set_source_files_properties(app/qml/assets/${icon}.svg PROPERTIES QT_RESOURCE_ALIAS assets/${icon}.svg)
    endforeach()
    set_source_files_properties(app/qml/assets/trash.svg PROPERTIES QT_RESOURCE_ALIAS assets/trash.svg)
    qt_add_qml_module(stackpad_ui SHARED
        URI StackPad
        VERSION 1.0
        QML_FILES
            app/qml/Main.qml
            app/qml/Projects.qml
            app/qml/ProjectDetail.qml
            app/qml/LogsPanel.qml
            app/qml/AddProject.qml
            app/qml/Theme.qml
            app/qml/components/Button.qml
            app/qml/components/StatusPill.qml
            app/qml/components/Badge.qml
            app/qml/components/Card.qml
            app/qml/components/TableRow.qml
            app/qml/components/TabBar.qml
            app/qml/components/IconButton.qml
        RESOURCES
            app/qml/assets/projects.svg
            app/qml/assets/search.svg
            app/qml/assets/folder.svg
            app/qml/assets/run.svg
            app/qml/assets/stop.svg
            app/qml/assets/trash.svg
        RESOURCE_PREFIX /qt/qml
        OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/StackPad"
    )
    target_link_libraries(stackpad PRIVATE stackpad_core stackpad_ui Qt6::Core Qt6::Gui Qt6::Quick Qt6::QuickControls2)
    stackpad_target_defaults(stackpad)
    add_library(stackpad_project_list_view_model STATIC app/viewmodels/project_list_view_model.cpp)
    target_sources(stackpad_project_list_view_model PRIVATE
        app/viewmodels/project_session_registry.cpp
        app/viewmodels/project_view_model.cpp
        app/viewmodels/log_view_model.cpp)
    target_include_directories(stackpad_project_list_view_model PUBLIC app/viewmodels)
    target_link_libraries(stackpad_project_list_view_model PUBLIC stackpad_core Qt6::Core)
    stackpad_target_defaults(stackpad_project_list_view_model)
    target_link_libraries(stackpad PRIVATE stackpad_project_list_view_model)
    add_library(stackpad_add_project_view_model STATIC app/viewmodels/add_project_view_model.cpp)
    target_include_directories(stackpad_add_project_view_model PUBLIC app/viewmodels)
    target_link_libraries(stackpad_add_project_view_model PUBLIC stackpad_core Qt6::Core)
    stackpad_target_defaults(stackpad_add_project_view_model)
    target_link_libraries(stackpad PRIVATE stackpad_add_project_view_model)
    if(WIN32)
        add_custom_command(TARGET stackpad POST_BUILD COMMAND ${CMAKE_COMMAND} -E copy_if_different
            "$<TARGET_FILE:libsodium>" "$<TARGET_FILE_DIR:stackpad>")
    endif()

    if(BUILD_TESTING)
        add_executable(qt_project_list_view_model_test app/tests/tst_project_list_view_model.cpp)
        target_link_libraries(qt_project_list_view_model_test PRIVATE stackpad_project_list_view_model Qt6::Test)
        stackpad_target_defaults(qt_project_list_view_model_test)
        add_test(NAME qt_project_list_view_model COMMAND qt_project_list_view_model_test)
        set_tests_properties(qt_project_list_view_model PROPERTIES TIMEOUT 30
            ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:$<TARGET_FILE_DIR:qt_project_list_view_model_test>;PATH=path_list_prepend:$<TARGET_FILE_DIR:Qt6::Core>")
        if(WIN32)
            add_custom_command(TARGET qt_project_list_view_model_test POST_BUILD COMMAND ${CMAKE_COMMAND} -E copy_if_different
                "$<TARGET_FILE:libsodium>" "$<TARGET_FILE_DIR:qt_project_list_view_model_test>")
        endif()
        add_executable(qt_add_project_view_model_test app/tests/tst_add_project_view_model.cpp)
        target_compile_definitions(qt_add_project_view_model_test PRIVATE
            TEST_FIXTURE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/tests/fixtures")
        target_link_libraries(qt_add_project_view_model_test PRIVATE stackpad_add_project_view_model Qt6::Test)
        stackpad_target_defaults(qt_add_project_view_model_test)
        add_test(NAME qt_add_project_view_model COMMAND qt_add_project_view_model_test)
        set_tests_properties(qt_add_project_view_model PROPERTIES TIMEOUT 20
            ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:$<TARGET_FILE_DIR:qt_add_project_view_model_test>;PATH=path_list_prepend:$<TARGET_FILE_DIR:Qt6::Core>")
        add_executable(qt_add_project_edit_bridge_test app/tests/tst_add_project_edit_bridge.cpp)
        target_compile_definitions(qt_add_project_edit_bridge_test PRIVATE
            TEST_FIXTURE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/tests/fixtures"
            STACKPAD_QML_IMPORT_DIR="${CMAKE_CURRENT_BINARY_DIR}"
            STACKPAD_QML_FILE="${CMAKE_CURRENT_BINARY_DIR}/StackPad/app/qml/AddProject.qml")
        target_link_libraries(qt_add_project_edit_bridge_test PRIVATE
            stackpad_add_project_view_model stackpad_ui
            Qt6::Core Qt6::Gui Qt6::Quick Qt6::QuickControls2 Qt6::Test)
        stackpad_target_defaults(qt_add_project_edit_bridge_test)
        add_dependencies(qt_add_project_edit_bridge_test stackpad_ui)
        add_test(NAME qt_add_project_edit_bridge COMMAND qt_add_project_edit_bridge_test)
        set_tests_properties(qt_add_project_edit_bridge PROPERTIES
            TIMEOUT 30
            ENVIRONMENT_MODIFICATION
                "PATH=path_list_prepend:$<TARGET_FILE_DIR:qt_add_project_edit_bridge_test>;PATH=path_list_prepend:$<TARGET_FILE_DIR:stackpad_ui>;PATH=path_list_prepend:$<TARGET_FILE_DIR:Qt6::Core>;QT_QPA_PLATFORM=set:offscreen;QT_QPA_FONTDIR=set:$ENV{WINDIR}/Fonts;QT_QUICK_CONTROLS_STYLE=set:Basic")
        if(WIN32)
            add_custom_command(TARGET qt_add_project_edit_bridge_test POST_BUILD COMMAND ${CMAKE_COMMAND} -E copy_if_different
                "$<TARGET_FILE:libsodium>" "$<TARGET_FILE_DIR:qt_add_project_edit_bridge_test>")
        endif()
        add_executable(qt_logs_panel_reset_test app/tests/tst_logs_panel_reset.cpp)
        target_compile_definitions(qt_logs_panel_reset_test PRIVATE
            STACKPAD_QML_IMPORT_DIR="${CMAKE_CURRENT_BINARY_DIR}"
            STACKPAD_QML_FILE="${CMAKE_CURRENT_BINARY_DIR}/StackPad/app/qml/LogsPanel.qml")
        target_link_libraries(qt_logs_panel_reset_test PRIVATE
            stackpad_project_list_view_model stackpad_ui
            Qt6::Core Qt6::Gui Qt6::Quick Qt6::QuickControls2 Qt6::Test)
        stackpad_target_defaults(qt_logs_panel_reset_test)
        add_dependencies(qt_logs_panel_reset_test stackpad_ui)
        add_test(NAME qt_logs_panel_reset COMMAND qt_logs_panel_reset_test)
        set_tests_properties(qt_logs_panel_reset PROPERTIES
            TIMEOUT 30
            ENVIRONMENT_MODIFICATION
                "PATH=path_list_prepend:$<TARGET_FILE_DIR:qt_logs_panel_reset_test>;PATH=path_list_prepend:$<TARGET_FILE_DIR:stackpad_ui>;PATH=path_list_prepend:$<TARGET_FILE_DIR:Qt6::Core>;QT_QPA_PLATFORM=set:offscreen;QT_QPA_FONTDIR=set:$ENV{WINDIR}/Fonts;QT_QUICK_CONTROLS_STYLE=set:Basic")
        add_test(NAME qt_main_shell
            COMMAND Qt6::qmltestrunner -input "${CMAKE_CURRENT_SOURCE_DIR}/app/tests/tst_main_shell.qml"
                    -import "${CMAKE_CURRENT_BINARY_DIR}")
        set_tests_properties(qt_main_shell PROPERTIES
            TIMEOUT 20
            ENVIRONMENT_MODIFICATION
                "PATH=path_list_prepend:$<TARGET_FILE_DIR:stackpad_ui>;PATH=path_list_prepend:$<TARGET_FILE_DIR:Qt6::Core>;QT_QUICK_CONTROLS_STYLE=set:Basic")
        add_test(NAME qt_shared_components
            COMMAND Qt6::qmltestrunner -input "${CMAKE_CURRENT_SOURCE_DIR}/app/tests/tst_shared_components.qml"
                    -import "${CMAKE_CURRENT_BINARY_DIR}")
        set_tests_properties(qt_shared_components PROPERTIES
            TIMEOUT 20
            ENVIRONMENT_MODIFICATION
                "PATH=path_list_prepend:$<TARGET_FILE_DIR:stackpad_ui>;PATH=path_list_prepend:$<TARGET_FILE_DIR:Qt6::Core>;QT_QUICK_CONTROLS_STYLE=set:Basic")
        add_test(NAME qt_projects_screen
            COMMAND Qt6::qmltestrunner -input "${CMAKE_CURRENT_SOURCE_DIR}/app/tests/tst_projects_screen.qml"
                    -import "${CMAKE_CURRENT_BINARY_DIR}")
        set_tests_properties(qt_projects_screen PROPERTIES
            TIMEOUT 30
            ENVIRONMENT_MODIFICATION
                "PATH=path_list_prepend:$<TARGET_FILE_DIR:stackpad_ui>;PATH=path_list_prepend:$<TARGET_FILE_DIR:Qt6::Core>;QT_QUICK_CONTROLS_STYLE=set:Basic")
        add_test(NAME qt_add_project_screen
            COMMAND Qt6::qmltestrunner -input "${CMAKE_CURRENT_SOURCE_DIR}/app/tests/tst_add_project_screen.qml"
                    -import "${CMAKE_CURRENT_BINARY_DIR}")
        set_tests_properties(qt_add_project_screen PROPERTIES
            TIMEOUT 30
            ENVIRONMENT_MODIFICATION
                "PATH=path_list_prepend:$<TARGET_FILE_DIR:stackpad_ui>;PATH=path_list_prepend:$<TARGET_FILE_DIR:Qt6::Core>;QT_QPA_FONTDIR=set:$ENV{WINDIR}/Fonts;QT_QUICK_CONTROLS_STYLE=set:Basic")
        add_test(NAME qt_project_detail_screen
            COMMAND Qt6::qmltestrunner -input "${CMAKE_CURRENT_SOURCE_DIR}/app/tests/tst_project_detail_screen.qml"
                    -import "${CMAKE_CURRENT_BINARY_DIR}"
                    -o "${CMAKE_CURRENT_BINARY_DIR}/qt_project_detail_screen.txt,txt")
        set_tests_properties(qt_project_detail_screen PROPERTIES
            TIMEOUT 30
            ENVIRONMENT_MODIFICATION
                "PATH=path_list_prepend:$<TARGET_FILE_DIR:stackpad_ui>;PATH=path_list_prepend:$<TARGET_FILE_DIR:Qt6::Core>;QT_QPA_PLATFORM=set:offscreen;QT_QPA_FONTDIR=set:$ENV{WINDIR}/Fonts;QT_QUICK_CONTROLS_STYLE=set:Basic")
        add_test(NAME qt_logs_panel
            COMMAND Qt6::qmltestrunner -input "${CMAKE_CURRENT_SOURCE_DIR}/app/tests/tst_logs_panel.qml"
                    -import "${CMAKE_CURRENT_BINARY_DIR}")
        set_tests_properties(qt_logs_panel PROPERTIES
            TIMEOUT 30
            ENVIRONMENT_MODIFICATION
                "PATH=path_list_prepend:$<TARGET_FILE_DIR:stackpad_ui>;PATH=path_list_prepend:$<TARGET_FILE_DIR:Qt6::Core>;QT_QPA_PLATFORM=set:offscreen;QT_QPA_FONTDIR=set:$ENV{WINDIR}/Fonts;QT_QUICK_CONTROLS_STYLE=set:Basic")
        add_executable(qt_window_smoke app/tests/qt_window_smoke.cpp)
        stackpad_target_defaults(qt_window_smoke)
        add_test(NAME qt_window_smoke
            COMMAND qt_window_smoke $<TARGET_FILE:stackpad>)
        set_tests_properties(qt_window_smoke PROPERTIES
            TIMEOUT 20
            ENVIRONMENT_MODIFICATION
                "PATH=path_list_prepend:$<TARGET_FILE_DIR:Qt6::Core>;APPDATA=set:${CMAKE_CURRENT_BINARY_DIR}/qt-window-smoke-appdata")
    endif()
endif()

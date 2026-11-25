include(FetchContent)
FetchContent_Declare(
    Catch2
    GIT_REPOSITORY https://github.com/catchorg/Catch2.git
    GIT_TAG v3.15.0
    GIT_SHALLOW TRUE
)
FetchContent_MakeAvailable(Catch2)

add_executable(stackpad_core_tests foundation_test.cpp detect_test.cpp urlscan_test.cpp classify_test.cpp)
target_link_libraries(stackpad_core_tests PRIVATE
    stackpad_core Catch2::Catch2WithMain nlohmann_json::nlohmann_json)
target_compile_definitions(stackpad_core_tests PRIVATE
    "STACKPAD_FIXTURE_DIR=\"${PROJECT_SOURCE_DIR}/../tests/fixtures\"")
stackpad_target_defaults(stackpad_core_tests)

add_library(stackpad_header_checks OBJECT
    headers/classify.cpp
    headers/detect.cpp
    headers/logstore.cpp
    headers/model.cpp
    headers/process.cpp
    headers/session.cpp
    headers/store.cpp
    headers/urlscan.cpp)
target_include_directories(stackpad_header_checks PRIVATE "${PROJECT_SOURCE_DIR}/core/include")
stackpad_target_defaults(stackpad_header_checks)
add_test(NAME HeaderStandaloneIncludes
    COMMAND "${CMAKE_COMMAND}" --build "${PROJECT_BINARY_DIR}" --target stackpad_header_checks)

if(WIN32)
    add_executable(stackpad_ctrlc_probe "${PROJECT_SOURCE_DIR}/tests/helpers/ctrlc_probe/main.cpp")
    stackpad_target_defaults(stackpad_ctrlc_probe)
    target_sources(stackpad_core_tests PRIVATE testhelper_test.cpp process_test.cpp store_test.cpp session_test.cpp)
    target_compile_definitions(stackpad_core_tests PRIVATE
        "STACKPAD_TESTHELPER_PATH=L\"$<TARGET_FILE:testhelper>\"")
    add_dependencies(stackpad_core_tests testhelper)
    add_test(NAME CliRun
        COMMAND "${CMAKE_COMMAND}"
            "-DCLI=$<TARGET_FILE:stackpad-cli>"
            "-DTESTHELPER=$<TARGET_FILE:testhelper>"
            "-DTEST_TMP=${PROJECT_BINARY_DIR}/cli-run-test"
            -P "${CMAKE_CURRENT_SOURCE_DIR}/cli_run_test.cmake")
    add_test(NAME CliCtrlC
        COMMAND "${CMAKE_COMMAND}"
            "-DCLI=$<TARGET_FILE:stackpad-cli>"
            "-DTESTHELPER=$<TARGET_FILE:testhelper>"
            "-DCTRLC_PROBE=$<TARGET_FILE:stackpad_ctrlc_probe>"
            "-DTEST_TMP=${PROJECT_BINARY_DIR}/cli-ctrlc-test"
            -P "${CMAKE_CURRENT_SOURCE_DIR}/ctrlc_test.cmake")
    add_test(NAME CliUnicode
        COMMAND "${CMAKE_COMMAND}"
            "-DCLI=$<TARGET_FILE:stackpad-cli>"
            "-DTESTHELPER=$<TARGET_FILE:testhelper>"
            "-DTEST_TMP=${PROJECT_BINARY_DIR}/cli-unicode-test"
            -P "${CMAKE_CURRENT_SOURCE_DIR}/cli_unicode_test.cmake")
endif()

list(APPEND CMAKE_MODULE_PATH "${catch2_SOURCE_DIR}/extras")
include(Catch)
catch_discover_tests(stackpad_core_tests)

foreach(detect_case IN ITEMS vite monorepo unicode invalid missing)
    add_test(NAME CliDetect_${detect_case}
        COMMAND "${CMAKE_COMMAND}"
            "-DCLI=$<TARGET_FILE:stackpad-cli>"
            "-DFIXTURES=${PROJECT_SOURCE_DIR}/../tests/fixtures"
            "-DCASE=${detect_case}"
            -P "${CMAKE_CURRENT_SOURCE_DIR}/cli_detect_test.cmake")
endforeach()

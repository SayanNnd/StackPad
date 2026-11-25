set(root "${TEST_TMP}/プロジェクト-日本語")
file(MAKE_DIRECTORY "${TEST_TMP}/bin" "${TEST_TMP}/appdata" "${root}/frontend")
set(ENV{APPDATA} "${TEST_TMP}/appdata")
file(REMOVE_RECURSE "${TEST_TMP}/appdata/stackpad")
file(COPY_FILE "${TESTHELPER}" "${TEST_TMP}/bin/testhelper.exe")
file(WRITE "${TEST_TMP}/bin/npm.cmd"
    "@echo off\r\n\"%~dp0testhelper.exe\" package-command %*\r\n")
set(ENV{PATH} "${TEST_TMP}/bin;$ENV{PATH}")
file(WRITE "${root}/package.json" "{\"name\":\"unicode\",\"workspaces\":[\"frontend\"]}")
file(WRITE "${root}/frontend/package.json"
    "{\"name\":\"frontend\",\"scripts\":{\"dev\":\"vite\"}}")
file(WRITE "${root}/frontend/exit-code" "0")
file(WRITE "${root}/frontend/skip-peer-wait" "")
execute_process(
    COMMAND "${CLI}" run-project "${root}"
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 20 ENCODING UTF-8)
if(NOT result EQUAL 0)
    message(FATAL_ERROR "Unicode project run failed; exit=${result}")
endif()
set(store "${TEST_TMP}/appdata/stackpad/projects.json")
if(NOT EXISTS "${store}")
    message(FATAL_ERROR "Expected Unicode project settings to be persisted")
endif()
file(READ "${store}" saved_projects)
string(JSON saved_name ERROR_VARIABLE json_error GET "${saved_projects}" projects 0 metadata name)
if(json_error OR NOT saved_name STREQUAL "プロジェクト-日本語")
    message(FATAL_ERROR "Expected exact Unicode project display name in persisted metadata")
endif()

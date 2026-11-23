file(MAKE_DIRECTORY "${TEST_TMP}/bin" "${TEST_TMP}/appdata"
    "${TEST_TMP}/project/frontend" "${TEST_TMP}/project/backend")
set(ENV{APPDATA} "${TEST_TMP}/appdata")
file(COPY_FILE "${TESTHELPER}" "${TEST_TMP}/bin/testhelper.exe")
file(WRITE "${TEST_TMP}/bin/npm.cmd"
    "@echo off\r\n\"%~dp0testhelper.exe\" package-command %*\r\n")
set(ENV{PATH} "${TEST_TMP}/bin;$ENV{PATH}")
foreach(dir IN ITEMS frontend backend)
    file(WRITE "${TEST_TMP}/project/${dir}/package.json"
        "{\"name\":\"${dir}\",\"scripts\":{\"dev\":\"vite\"}}")
    file(WRITE "${TEST_TMP}/project/${dir}/hold" "")
    file(REMOVE "${TEST_TMP}/project/${dir}/ready"
        "${TEST_TMP}/project/${dir}/worker.pid"
        "${TEST_TMP}/project/${dir}/skip-peer-wait")
endforeach()
file(REMOVE "${TEST_TMP}/project/backend/yarn.lock")

execute_process(
    COMMAND "${CTRLC_PROBE}" "${CLI}" "${TEST_TMP}/project"
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 25 ENCODING UTF-8)
file(REMOVE "${TEST_TMP}/project/frontend/hold"
    "${TEST_TMP}/project/backend/hold")
if(NOT result EQUAL 0)
    message(FATAL_ERROR "Private-console Ctrl+C probe failed; exit=${result}")
endif()

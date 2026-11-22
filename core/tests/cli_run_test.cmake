execute_process(
    COMMAND "${CLI}" run "${TESTHELPER}" print-lines 2
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 5 ENCODING UTF-8)

if(NOT result EQUAL 0)
    message(FATAL_ERROR "Expected run to succeed; exit=${result}, stdout=${output}, stderr=${error}")
endif()
if(NOT output MATCHES "\\[testhelper\\] stdout 1[\r\n]+\\[testhelper\\] stdout 2"
    OR NOT error MATCHES "\\[testhelper\\] stderr 1[\r\n]+\\[testhelper\\] stderr 2")
    message(FATAL_ERROR "Expected labeled output in per-stream order; stdout=${output}, stderr=${error}")
endif()

execute_process(
    COMMAND "${CLI}" run "${TESTHELPER}" exit 3
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 5 ENCODING UTF-8)
if(NOT result EQUAL 3)
    message(FATAL_ERROR "Expected child exit code 3 to be forwarded; exit=${result}, stdout=${output}, stderr=${error}")
endif()

get_filename_component(helper_dir "${TESTHELPER}" DIRECTORY)
file(MAKE_DIRECTORY "${TEST_TMP}/path")
file(COPY_FILE "${TESTHELPER}" "${TEST_TMP}/path/testhelper.exe")
set(helper_path "$ENV{PATH}")
set(ENV{PATH} "${TEST_TMP}/path;${helper_path}")

foreach(command_name IN ITEMS testhelper testhelper.exe)
    execute_process(
        COMMAND "${CLI}" run "${command_name}" print-lines 1
        RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
        TIMEOUT 5 ENCODING UTF-8)
    if(NOT result EQUAL 0 OR NOT output MATCHES "\\[testhelper\\] stdout 1"
        OR NOT error MATCHES "\\[testhelper\\] stderr 1")
        message(FATAL_ERROR "Expected labeled output for PATH command ${command_name}; exit=${result}, stdout=${output}, stderr=${error}")
    endif()
    execute_process(
        COMMAND "${CLI}" run "${command_name}" exit 3
        RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
        TIMEOUT 5 ENCODING UTF-8)
    if(NOT result EQUAL 3)
        message(FATAL_ERROR "Expected exit code 3 for PATH command ${command_name}; exit=${result}, stdout=${output}, stderr=${error}")
    endif()
endforeach()

execute_process(
    COMMAND "${CLI}" run ./testhelper.exe print-lines 1
    WORKING_DIRECTORY "${helper_dir}"
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 5 ENCODING UTF-8)
if(NOT result EQUAL 0 OR NOT output MATCHES "\\[testhelper\\] stdout 1"
    OR NOT error MATCHES "\\[testhelper\\] stderr 1")
    message(FATAL_ERROR "Expected labeled output for relative executable; exit=${result}, stdout=${output}, stderr=${error}")
endif()
execute_process(
    COMMAND "${CLI}" run ./testhelper.exe exit 3
    WORKING_DIRECTORY "${helper_dir}"
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 5 ENCODING UTF-8)
if(NOT result EQUAL 3)
    message(FATAL_ERROR "Expected exit code 3 for relative executable; exit=${result}, stdout=${output}, stderr=${error}")
endif()

file(MAKE_DIRECTORY "${TEST_TMP}/run-project/bin")
file(COPY_FILE "${TESTHELPER}" "${TEST_TMP}/run-project/bin/testhelper.exe")
file(WRITE "${TEST_TMP}/run-project/bin/npm.cmd"
    "@echo off\r\n\"%~dp0testhelper.exe\" package-command %*\r\n")
set(ENV{PATH} "${TEST_TMP}/run-project/bin")
file(MAKE_DIRECTORY "${TEST_TMP}/run-project/project/frontend"
    "${TEST_TMP}/run-project/project/backend")
file(REMOVE "${TEST_TMP}/run-project/project/backend/yarn.lock"
    "${TEST_TMP}/run-project/project/frontend/ready"
    "${TEST_TMP}/run-project/project/backend/ready"
    "${TEST_TMP}/run-project/project/frontend/skip-peer-wait")
file(WRITE "${TEST_TMP}/run-project/project/frontend/package.json"
    "{\"name\":\"frontend\",\"scripts\":{\"dev\":\"vite\"}}")
file(WRITE "${TEST_TMP}/run-project/project/backend/package.json"
    "{\"name\":\"backend\",\"scripts\":{\"dev\":\"vite\"},\"devDependencies\":{\"vite\":\"^6.0.0\"}}")
file(WRITE "${TEST_TMP}/run-project/project/frontend/exit-code" "0")
file(WRITE "${TEST_TMP}/run-project/project/backend/exit-code" "0")

file(REMOVE "${TEST_TMP}/run-project/project/frontend/ready"
    "${TEST_TMP}/run-project/project/backend/ready")
execute_process(
    COMMAND "${CLI}" run-project "${TEST_TMP}/run-project/project"
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 20 ENCODING UTF-8)
if(NOT result EQUAL 0
    OR NOT output MATCHES "\\[frontend\\][^\r\n]*draft=frontend cwd=frontend"
    OR NOT output MATCHES "\\[backend\\][^\r\n]*draft=backend cwd=backend"
    OR NOT output MATCHES "\\[frontend\\][^\r\n]*frontend package stdout"
    OR NOT output MATCHES "\\[backend\\][^\r\n]*backend package stdout"
    OR NOT error MATCHES "\\[frontend\\][^\r\n]*frontend package stderr"
    OR NOT error MATCHES "\\[backend\\][^\r\n]*backend package stderr")
    message(FATAL_ERROR "Expected both package scripts to launch from their draft directories with labeled stdout/stderr; exit=${result}, stdout=${output}, stderr=${error}")
endif()

file(WRITE "${TEST_TMP}/run-project/project/frontend/exit-code" "7")
file(REMOVE "${TEST_TMP}/run-project/project/frontend/ready"
    "${TEST_TMP}/run-project/project/backend/ready")
execute_process(
    COMMAND "${CLI}" run-project "${TEST_TMP}/run-project/project"
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 20 ENCODING UTF-8)
if(result EQUAL 0
    OR NOT output MATCHES "\\[frontend\\][^\r\n]*frontend package stdout"
    OR NOT output MATCHES "\\[backend\\][^\r\n]*backend package stdout"
    OR NOT error MATCHES "\\[frontend\\][^\r\n]*frontend package stderr"
    OR NOT error MATCHES "\\[backend\\][^\r\n]*backend package stderr")
    message(FATAL_ERROR "Expected failed draft to return nonzero without suppressing healthy draft output; exit=${result}, stdout=${output}, stderr=${error}")
endif()

file(WRITE "${TEST_TMP}/run-project/project/backend/yarn.lock" "")
file(WRITE "${TEST_TMP}/run-project/project/frontend/exit-code" "0")
file(WRITE "${TEST_TMP}/run-project/project/frontend/skip-peer-wait" "")
file(REMOVE "${TEST_TMP}/run-project/project/frontend/ready"
    "${TEST_TMP}/run-project/project/backend/ready")
execute_process(
    COMMAND "${CLI}" run-project "${TEST_TMP}/run-project/project"
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 20 ENCODING UTF-8)
if(result EQUAL 0 OR NOT output MATCHES "\\[frontend\\][^\r\n]*frontend package stdout"
    OR NOT error MATCHES "\\[frontend\\][^\r\n]*frontend package stderr"
    OR NOT error MATCHES "(^|[\r\n])\\[backend\\] Could not start command:")
    message(FATAL_ERROR "Expected a missing Yarn launcher to fail without suppressing the npm draft; exit=${result}, stdout=${output}, stderr=${error}")
endif()

execute_process(
    COMMAND "${CLI}" run-project "${TEST_TMP}/run-project/missing"
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 5 ENCODING UTF-8)
if(result EQUAL 0 OR NOT "${output}\n${error}" MATCHES "[Ii]nvalid|[Mm]issing|[Nn]ot found|[Nn]ot exist")
    message(FATAL_ERROR "Expected missing project path to fail clearly; exit=${result}, stdout=${output}, stderr=${error}")
endif()

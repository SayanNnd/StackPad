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

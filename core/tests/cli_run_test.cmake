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
file(MAKE_DIRECTORY "${TEST_TMP}/appdata")
set(ENV{APPDATA} "${TEST_TMP}/appdata")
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

# Isolate the prior run-project cases: one persists detected settings, so later
# fixture mutations must not be hidden by those saved settings.
file(REMOVE_RECURSE "${TEST_TMP}/appdata/stackpad")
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

# Verify the detected project and logs were persisted, then prove a rerun uses
# those saved settings rather than redetecting after the fixture changes.
if(NOT EXISTS "${TEST_TMP}/appdata/stackpad/projects.json")
    message(FATAL_ERROR "Expected run-project to persist project settings in projects.json")
endif()
file(READ "${TEST_TMP}/appdata/stackpad/projects.json" saved_projects)
string(JSON saved_project_id ERROR_VARIABLE json_error GET "${saved_projects}" projects 0 metadata id)
if(json_error)
    message(FATAL_ERROR "Expected persisted project metadata ID")
endif()
string(JSON saved_project_name ERROR_VARIABLE json_error GET "${saved_projects}" projects 0 metadata name)
if(json_error OR NOT saved_project_name STREQUAL "project")
    message(FATAL_ERROR "Expected persisted project metadata name")
endif()
string(JSON saved_instance_count ERROR_VARIABLE json_error LENGTH "${saved_projects}" projects 0 metadata instances)
if(json_error OR NOT saved_instance_count EQUAL 2)
    message(FATAL_ERROR "Expected both detected instances in persisted metadata")
endif()
string(JSON saved_instances GET "${saved_projects}" projects 0 metadata instances)
set(saved_instance_ids "")
foreach(index RANGE 0 1)
    string(JSON instance_id ERROR_VARIABLE json_error GET "${saved_projects}" projects 0 metadata instances ${index} id)
    string(JSON instance_name ERROR_VARIABLE json_error2 GET "${saved_projects}" projects 0 metadata instances ${index} name)
    string(JSON executable ERROR_VARIABLE json_error3 GET "${saved_projects}" projects 0 metadata instances ${index} executable)
    string(JSON args_length ERROR_VARIABLE json_error4 LENGTH "${saved_projects}" projects 0 metadata instances ${index} args)
    if(json_error OR json_error2 OR json_error3 OR json_error4
        OR instance_id STREQUAL "" OR executable STREQUAL "" OR args_length LESS 2
        OR NOT instance_name MATCHES "^(frontend|backend)$")
        message(FATAL_ERROR "Expected persisted instance IDs, names, and command settings")
    endif()
    string(JSON arg0 GET "${saved_projects}" projects 0 metadata instances ${index} args 0)
    string(JSON arg1 GET "${saved_projects}" projects 0 metadata instances ${index} args 1)
    if(NOT arg0 STREQUAL "run" OR NOT arg1 STREQUAL "dev")
        message(FATAL_ERROR "Expected persisted dev command arguments")
    endif()
    list(APPEND saved_instance_ids "${instance_name}:${instance_id}")
endforeach()
list(REMOVE_DUPLICATES saved_instance_ids)
if(NOT saved_instance_ids MATCHES "frontend:" OR NOT saved_instance_ids MATCHES "backend:")
    message(FATAL_ERROR "Expected distinct saved frontend and backend instances")
endif()
file(GLOB_RECURSE saved_logs LIST_DIRECTORIES false "${TEST_TMP}/appdata/stackpad/logs/*")
if(NOT saved_logs)
    message(FATAL_ERROR "Expected run-project to persist session logs")
endif()
set(saved_log_text "")
foreach(saved_log IN LISTS saved_logs)
    file(READ "${saved_log}" log_text)
    string(APPEND saved_log_text "${log_text}")
endforeach()
if(NOT saved_log_text MATCHES "frontend package stdout"
    OR NOT saved_log_text MATCHES "backend package stdout")
    message(FATAL_ERROR "Expected persisted logs to contain both worker outputs")
endif()
file(WRITE "${TEST_TMP}/run-project/project/backend/yarn.lock" "")
file(REMOVE "${TEST_TMP}/run-project/project/frontend/ready"
    "${TEST_TMP}/run-project/project/backend/ready")
execute_process(
    COMMAND "${CLI}" run-project "${TEST_TMP}/run-project/project"
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 20 ENCODING UTF-8)
if(NOT result EQUAL 0
    OR NOT output MATCHES "\\[frontend\\][^\r\n]*frontend package stdout"
    OR NOT output MATCHES "\\[backend\\][^\r\n]*backend package stdout"
    OR NOT error MATCHES "\\[frontend\\][^\r\n]*frontend package stderr"
    OR NOT error MATCHES "\\[backend\\][^\r\n]*backend package stderr")
    message(FATAL_ERROR "Expected repeat run to reuse saved npm settings after Yarn detection inputs changed; exit=${result}, stdout=${output}, stderr=${error}")
endif()
file(READ "${TEST_TMP}/appdata/stackpad/projects.json" rerun_projects)
string(JSON rerun_project_id ERROR_VARIABLE json_error GET "${rerun_projects}" projects 0 metadata id)
string(JSON rerun_instances GET "${rerun_projects}" projects 0 metadata instances)
if(json_error OR NOT rerun_project_id STREQUAL saved_project_id
    OR NOT rerun_instances STREQUAL saved_instances)
    message(FATAL_ERROR "Expected repeat run to preserve saved project and command IDs/settings")
endif()

file(REMOVE "${TEST_TMP}/run-project/project/backend/yarn.lock")
file(REMOVE_RECURSE "${TEST_TMP}/appdata/stackpad")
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

file(REMOVE_RECURSE "${TEST_TMP}/appdata/stackpad")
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

file(REMOVE "${TEST_TMP}/run-project/project/backend/yarn.lock"
    "${TEST_TMP}/run-project/project/frontend/skip-peer-wait"
    "${TEST_TMP}/run-project/project/frontend/hold"
    "${TEST_TMP}/run-project/project/backend/hold"
    "${TEST_TMP}/run-project/project/frontend/worker.pid"
    "${TEST_TMP}/run-project/project/backend/worker.pid")
execute_process(
    COMMAND "${CLI}" run-project "${TEST_TMP}/run-project/missing"
    RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
    TIMEOUT 5 ENCODING UTF-8)
if(result EQUAL 0 OR NOT "${output}\n${error}" MATCHES "[Ii]nvalid|[Mm]issing|[Nn]ot found|[Nn]ot exist")
    message(FATAL_ERROR "Expected missing project path to fail clearly; exit=${result}, stdout=${output}, stderr=${error}")
endif()

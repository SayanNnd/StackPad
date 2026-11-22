if(CASE STREQUAL "vite")
    set(path "${FIXTURES}/vite-react")
elseif(CASE STREQUAL "monorepo")
    set(path "${FIXTURES}/monorepo-front-back")
elseif(CASE STREQUAL "unicode")
    set(path "${FIXTURES}/café project")
elseif(CASE STREQUAL "invalid")
    set(path "${FIXTURES}/not-a-project")
elseif(CASE STREQUAL "missing")
    set(path)
else()
    message(FATAL_ERROR "Unknown test case: ${CASE}")
endif()

if(path)
    execute_process(COMMAND "${CLI}" detect "${path}"
        RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
        ENCODING UTF-8)
else()
    execute_process(COMMAND "${CLI}" detect
        RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error
        ENCODING UTF-8)
endif()
set(text "${output}\n${error}")

if(CASE STREQUAL "vite")
    if(NOT result EQUAL 0 OR NOT text MATCHES "Vite" OR NOT text MATCHES "npm run dev")
        message(FATAL_ERROR "Expected Vite and npm run dev; exit=${result}, output: ${text}")
    endif()
elseif(CASE STREQUAL "monorepo")
    if(NOT result EQUAL 0
        OR NOT text MATCHES "frontend" OR NOT text MATCHES "Vite"
        OR NOT text MATCHES "backend" OR NOT text MATCHES "Node")
        message(FATAL_ERROR "Expected frontend/Vite and backend/Node; exit=${result}, output: ${text}")
    endif()
elseif(CASE STREQUAL "unicode")
    if(NOT result EQUAL 0
        OR NOT output MATCHES "Path: [^\r\n]*café project"
        OR NOT text MATCHES "Node"
        OR NOT text MATCHES "npm run start")
        message(FATAL_ERROR "Expected Unicode path, Node and npm run start; exit=${result}, output: ${text}")
    endif()
else()
    if(result EQUAL 0 OR NOT text MATCHES "[Ii]nvalid|[Mm]issing|[Nn]ot found|[Nn]ot exist|[Uu]sage")
        message(FATAL_ERROR "Expected nonzero exit and clear path diagnostic; exit=${result}, output: ${text}")
    endif()
endif()

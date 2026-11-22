cmake_minimum_required(VERSION 3.28)
project(StackPad LANGUAGES CXX)

include(FetchContent)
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

add_library(stackpad_core STATIC core/src/detect.cpp core/src/logstore.cpp core/src/process_status.cpp)
if(WIN32)
    target_sources(stackpad_core PRIVATE core/src/process_windows.cpp)
endif()
target_include_directories(stackpad_core PUBLIC core/include)
target_link_libraries(stackpad_core PRIVATE nlohmann_json::nlohmann_json)
stackpad_target_defaults(stackpad_core)

add_executable(stackpad-cli cli/main.cpp)
target_link_libraries(stackpad-cli PRIVATE stackpad_core)
stackpad_target_defaults(stackpad-cli)

include(CTest)
if(BUILD_TESTING)
    add_executable(testhelper tests/helpers/testhelper/main.cpp)
    stackpad_target_defaults(testhelper)
    add_subdirectory(core/tests)
endif()

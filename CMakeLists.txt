cmake_minimum_required(VERSION 3.28)
project(StackPad LANGUAGES CXX)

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

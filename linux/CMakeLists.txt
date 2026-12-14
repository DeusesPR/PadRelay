cmake_minimum_required(VERSION 3.20)

project(PadRelayLinux LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

set(PADRELAY_LINUX_VERSION "0.3.0" CACHE STRING "PadRelay Linux edition version")
set(PADRELAY_GIT_COMMIT "unknown" CACHE STRING "PadRelay git short commit")
set(PADRELAY_SDL_PIN "ea3042350d3aac4b83ae83047185ba703d8f0a5c" CACHE STRING "Pinned SDL commit")
set(PADRELAY_REPO_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/.." CACHE PATH "Repository root path")
set(PADRELAY_SDL_SOURCE_DIR "${CMAKE_CURRENT_BINARY_DIR}/sdl-src" CACHE PATH "Prepared patched SDL3 source directory")

option(PADRELAY_BUILD_TESTS "Build PadRelay Linux unit tests" ON)

if(NOT EXISTS "${PADRELAY_SDL_SOURCE_DIR}/CMakeLists.txt")
    message(FATAL_ERROR
        "Patched SDL3 source not found at '${PADRELAY_SDL_SOURCE_DIR}'.\n"
        "Run 'bash linux/scripts/prepare-sdl.sh' or 'bash linux/scripts/build-package.sh' first.")
endif()

# Configure pinned SDL3 for lightweight headless Linux HIDAPI gamepad relay
set(SDL_REVISION "SDL-3.5.0-ea3042350-PadRelay" CACHE STRING "" FORCE)
set(SDL_SHARED OFF CACHE BOOL "" FORCE)
set(SDL_STATIC ON CACHE BOOL "" FORCE)
set(SDL_INSTALL OFF CACHE BOOL "" FORCE)
set(SDL_TEST_LIBRARY OFF CACHE BOOL "" FORCE)
set(SDL_TESTS OFF CACHE BOOL "" FORCE)
set(SDL_EXAMPLES OFF CACHE BOOL "" FORCE)

set(SDL_AUDIO OFF CACHE BOOL "" FORCE)
set(SDL_UNIX_CONSOLE_BUILD ON CACHE BOOL "" FORCE)
# Keep SDL's software renderer, which is referenced even on a console host.
set(SDL_VIDEO ON CACHE BOOL "" FORCE)
set(SDL_RENDER ON CACHE BOOL "" FORCE)
foreach(backend X11 WAYLAND KMSDRM OPENGL OPENGLES)
    set(SDL_${backend} OFF CACHE BOOL "" FORCE)
endforeach()
set(SDL_CAMERA OFF CACHE BOOL "" FORCE)
set(SDL_GPU OFF CACHE BOOL "" FORCE)
set(SDL_VULKAN OFF CACHE BOOL "" FORCE)
set(SDL_DIALOG OFF CACHE BOOL "" FORCE)
set(SDL_TRAY OFF CACHE BOOL "" FORCE)
set(SDL_DBUS OFF CACHE BOOL "" FORCE)

set(SDL_HIDAPI ON CACHE BOOL "" FORCE)
set(SDL_HIDAPI_JOYSTICK ON CACHE BOOL "" FORCE)
set(SDL_HIDAPI_LIBUSB OFF CACHE BOOL "" FORCE)
set(SDL_VIRTUAL_JOYSTICK ON CACHE BOOL "" FORCE)
set(SDL_LIBUDEV ON CACHE BOOL "" FORCE)
set(SDL_LIBUDEV_SHARED ON CACHE BOOL "" FORCE)

add_subdirectory("${PADRELAY_SDL_SOURCE_DIR}" "${CMAKE_CURRENT_BINARY_DIR}/sdl-build" EXCLUDE_FROM_ALL)

set(PADRELAY_WARN_FLAGS
    -Wall
    -Wextra
    -Wpedantic
    -ffile-prefix-map=${PADRELAY_REPO_ROOT}=.
    -ffile-prefix-map=${CMAKE_CURRENT_BINARY_DIR}=.
)

# Platform-independent mapping, profile, simulator, and uinput encoding library
add_library(padrelay_core STATIC
    src/controls.cpp
    src/profile.cpp
    src/mapping.cpp
    src/preview.cpp
    src/uinput_desktop.cpp
    src/uinput_xbox.cpp
    src/simulate.cpp
)
target_include_directories(padrelay_core PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}/src")
target_compile_options(padrelay_core PRIVATE ${PADRELAY_WARN_FLAGS})
target_compile_definitions(padrelay_core PUBLIC
    PADRELAY_LINUX_VERSION="${PADRELAY_LINUX_VERSION}"
    PADRELAY_GIT_COMMIT="${PADRELAY_GIT_COMMIT}"
    PADRELAY_SDL_PIN="${PADRELAY_SDL_PIN}"
)

# Main native PadRelay Linux binary
add_executable(padrelay
    src/sdl_relay.cpp
    src/tui.cpp
    src/main.cpp
)
target_compile_options(padrelay PRIVATE ${PADRELAY_WARN_FLAGS})
target_link_libraries(padrelay PRIVATE padrelay_core SDL3::SDL3-static)

if(PADRELAY_BUILD_TESTS)
    enable_testing()
    foreach(name IN ITEMS calibration desktop_output)
        add_executable(padrelay_${name}_test tests/test_${name}.cpp)
        target_link_libraries(padrelay_${name}_test PRIVATE padrelay_core)
        add_test(NAME padrelay_${name}_test COMMAND padrelay_${name}_test)
    endforeach()
    add_executable(padrelay_preview_test tests/test_preview.cpp)
    target_link_libraries(padrelay_preview_test PRIVATE padrelay_core)
    add_test(NAME padrelay_preview_test COMMAND padrelay_preview_test)

    add_executable(padrelay_mapping_test tests/test_mapping.cpp)
    target_compile_options(padrelay_mapping_test PRIVATE ${PADRELAY_WARN_FLAGS})
    target_link_libraries(padrelay_mapping_test PRIVATE padrelay_core)
    add_test(NAME padrelay_mapping_test COMMAND padrelay_mapping_test)

    add_executable(padrelay_uinput_test tests/test_uinput.cpp)
    target_compile_options(padrelay_uinput_test PRIVATE ${PADRELAY_WARN_FLAGS})
    target_link_libraries(padrelay_uinput_test PRIVATE padrelay_core)
    add_test(NAME padrelay_uinput_test COMMAND padrelay_uinput_test)

    # Host regression test for PadRelay's patched SDL Triton receiver driver
    set(TRITON_TEST_SRC "${PADRELAY_REPO_ROOT}/installer/tests/triton_reconnect_test.c")
    if(EXISTS "${TRITON_TEST_SRC}")
        set(TRITON_SHIM_DIR "${CMAKE_CURRENT_BINARY_DIR}/triton-test-shims")
        file(MAKE_DIRECTORY "${TRITON_SHIM_DIR}/src/joystick/hidapi/steam")
        file(COPY_FILE
            "${PADRELAY_SDL_SOURCE_DIR}/src/joystick/hidapi/SDL_hidapi_steam_triton.c"
            "${TRITON_SHIM_DIR}/src/joystick/hidapi/SDL_hidapi_steam_triton.c")
        file(COPY_FILE
            "${PADRELAY_SDL_SOURCE_DIR}/src/joystick/hidapi/steam/controller_constants.h"
            "${TRITON_SHIM_DIR}/src/joystick/hidapi/steam/controller_constants.h")
        file(COPY_FILE
            "${PADRELAY_SDL_SOURCE_DIR}/src/joystick/hidapi/steam/controller_structs.h"
            "${TRITON_SHIM_DIR}/src/joystick/hidapi/steam/controller_structs.h")
        file(WRITE "${TRITON_SHIM_DIR}/SDL_internal.h" "/* provided by test harness */\n")
        file(WRITE "${TRITON_SHIM_DIR}/src/joystick/SDL_sysjoystick.h" "/* provided by test harness */\n")
        file(WRITE "${TRITON_SHIM_DIR}/src/joystick/hidapi/SDL_hidapijoystick_c.h" "/* provided by test harness */\n")

        add_executable(padrelay_triton_patch_test "${TRITON_TEST_SRC}")
        set_target_properties(padrelay_triton_patch_test PROPERTIES C_STANDARD 11 C_STANDARD_REQUIRED ON)
        target_compile_definitions(padrelay_triton_patch_test PRIVATE _POSIX_C_SOURCE=200809L)
        target_include_directories(padrelay_triton_patch_test PRIVATE
            "${TRITON_SHIM_DIR}"
            "${TRITON_SHIM_DIR}/src/joystick/hidapi"
        )
        target_compile_options(padrelay_triton_patch_test PRIVATE
            -Wall -Wextra -Werror -Wno-unused-function -Wno-unused-parameter -Wno-sign-compare
        )
        add_test(NAME padrelay_triton_patch_test COMMAND padrelay_triton_patch_test)
    endif()
endif()

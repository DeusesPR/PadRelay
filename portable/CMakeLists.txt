cmake_minimum_required(VERSION 3.20)
project(PadRelayPortable LANGUAGES CXX)

# Exercise the platform-independent part without SDL, a desktop or virtual drivers.
set(core "${CMAKE_CURRENT_SOURCE_DIR}/../linux/src")
add_library(padrelay_mapper STATIC
    ${core}/controls.cpp ${core}/profile.cpp ${core}/mapping.cpp
    ${core}/preview.cpp ${core}/simulate.cpp)
target_compile_features(padrelay_mapper PUBLIC cxx_std_20)
target_include_directories(padrelay_mapper PUBLIC "${core}")
enable_testing()
foreach(test mapping preview)
    add_executable(test_${test} "../linux/tests/test_${test}.cpp")
    target_link_libraries(test_${test} PRIVATE padrelay_mapper)
    add_test(NAME ${test} COMMAND test_${test})
endforeach()

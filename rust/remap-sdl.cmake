# SDL diagnostics can otherwise include the full local checkout path.
if(CMAKE_C_COMPILER_ID MATCHES "GNU|Clang")
    add_compile_options("-ffile-prefix-map=${CMAKE_SOURCE_DIR}=SDL"
                        "-ffile-prefix-map=${CMAKE_BINARY_DIR}=build")
endif()

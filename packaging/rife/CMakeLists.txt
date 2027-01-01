cmake_minimum_required(VERSION 3.16)
project(furami_rife_helper LANGUAGES C CXX)

if(NOT CMAKE_SYSTEM_NAME STREQUAL "Linux" OR NOT CMAKE_SYSTEM_PROCESSOR MATCHES "^(x86_64|amd64)$")
    message(FATAL_ERROR "Furami RIFE wire v1 supports Linux x86_64 only")
endif()

# These pinned upstream CMake files still declare a pre-3.5 policy floor.
set(CMAKE_POLICY_VERSION_MINIMUM 3.5)
set(NCNN_VERSION 20220728)
set(NCNN_VULKAN ON CACHE BOOL "" FORCE)
foreach(option IN ITEMS NCNN_SYSTEM_GLSLANG NCNN_SHARED_LIB NCNN_BUILD_TOOLS NCNN_BUILD_EXAMPLES
        NCNN_BUILD_BENCHMARK NCNN_BUILD_TESTS NCNN_INSTALL_SDK NCNN_OPENMP
        NCNN_DISABLE_EXCEPTION NCNN_DISABLE_RTTI)
    set(${option} OFF CACHE BOOL "" FORCE)
endforeach()
option(FURAMI_RIFE_DIAGNOSTICS "Build only the instrumentable helper, not the release helper" OFF)
if(FURAMI_RIFE_DIAGNOSTICS)
    # NCNN_BENCHMARK also instruments Net::forward_layer and writes its own
    # query IDs. Enable only VkCompute's query API, in a private source copy.
    set(NCNN_BENCHMARK OFF CACHE BOOL "" FORCE)
    set(profile_source "${CMAKE_CURRENT_BINARY_DIR}/profile-ncnn")
    file(COPY "${FURAMI_NCNN_SOURCE}/CMakeLists.txt" "${FURAMI_NCNN_SOURCE}/cmake"
        "${FURAMI_NCNN_SOURCE}/glslang" "${FURAMI_NCNN_SOURCE}/src"
        DESTINATION "${profile_source}" PATTERN ".git" EXCLUDE)
    foreach(file IN ITEMS command.h command.cpp)
        file(READ "${FURAMI_NCNN_SOURCE}/src/${file}" contents)
        string(REPLACE "#if NCNN_BENCHMARK" "#if 1" contents "${contents}")
        file(WRITE "${profile_source}/src/${file}" "${contents}")
    endforeach()
    # Cover transfers as well as dispatches in both recording paths. Do
    # not let VK_NOT_READY pass as success with stale/partial results.
    execute_process(COMMAND patch --batch --forward --fuzz=0 "${profile_source}/src/command.cpp"
        -i "${CMAKE_CURRENT_SOURCE_DIR}/profile-command.patch" RESULT_VARIABLE profile_status)
    if(NOT profile_status EQUAL 0)
        message(FATAL_ERROR "Failed to apply the diagnostic VkCompute patch")
    endif()
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS profile-command.patch)
    set(FURAMI_NCNN_SOURCE "${profile_source}")
endif()
add_subdirectory("${FURAMI_NCNN_SOURCE}" ncnn EXCLUDE_FROM_ALL)

foreach(shader IN ITEMS warp warp_pack4 warp_pack8 rife_preproc rife_postproc rife_v4_timestep native native_pre)
    if(shader STREQUAL "native" OR shader STREQUAL "native_pre")
        set(source "${CMAKE_CURRENT_SOURCE_DIR}/${shader}.comp")
    else()
        set(source "${FURAMI_RIFE_SOURCE}/${shader}.comp")
    endif()
    set(header "${CMAKE_CURRENT_BINARY_DIR}/${shader}.comp.hex.h")
    set(generator "${FURAMI_RIFE_SOURCE}/generate_shader_comp_header.cmake")
    add_custom_command(OUTPUT "${header}"
        COMMAND "${CMAKE_COMMAND}" "-DSHADER_SRC=${source}" "-DSHADER_COMP_HEADER=${header}" -P "${generator}"
        DEPENDS "${source}" "${generator}"
        VERBATIM)
    list(APPEND shader_headers "${header}")
endforeach()
add_custom_target(rife-shaders DEPENDS ${shader_headers})

# Propagate shader setup failures from the pinned upstream Warp layer.
set(warp "${CMAKE_CURRENT_BINARY_DIR}/warp.cpp")
configure_file("${FURAMI_RIFE_SOURCE}/warp.cpp" "${warp}" COPYONLY)
execute_process(COMMAND patch --batch --forward "${warp}" -i "${CMAKE_CURRENT_SOURCE_DIR}/warp.patch"
    RESULT_VARIABLE patch_status)
if(NOT patch_status EQUAL 0)
    message(FATAL_ERROR "Failed to apply the Furami Warp patch")
endif()
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS warp.patch)

function(add_rife_executable target main)
    add_executable(${target} ${main} inference.cpp yuv.cpp "${warp}")
    add_dependencies(${target} rife-shaders)
    target_include_directories(${target} PRIVATE "${FURAMI_RIFE_SOURCE}" "${CMAKE_CURRENT_BINARY_DIR}")
    target_compile_features(${target} PRIVATE cxx_std_17)
    target_compile_options(${target} PRIVATE -ffile-prefix-map=${CMAKE_CURRENT_BINARY_DIR}=. -ffile-prefix-map=${FURAMI_RIFE_SOURCE}=rife)
    # Link the GNU runtime dynamically everywhere (single behavior for every
    # build path). ncnn and glslang remain compiled into the helper ELF;
    # libstdc++.so.6/libgcc_s.so.1 are declared host runtime deps alongside
    # libvulkan.so.1 by the packaging trust contract.
    target_link_libraries(${target} PRIVATE ncnn)
endfunction()

if(FURAMI_RIFE_DIAGNOSTICS)
    add_rife_executable(furami-rife-helper-diagnostic helper.cpp)
    target_compile_definitions(furami-rife-helper-diagnostic PRIVATE FURAMI_RIFE_DIAGNOSTICS=1)
else()
    add_rife_executable(furami-rife-helper helper.cpp)
endif()
if(FURAMI_RIFE_BUILD_TESTS)
    add_rife_executable(test-native test-native.cpp)
    add_rife_executable(test-native-pre test-native-pre.cpp)
    if(FURAMI_RIFE_DIAGNOSTICS)
        add_rife_executable(test-cpu-pre helper.cpp)
        target_compile_definitions(test-cpu-pre PRIVATE FURAMI_RIFE_DIAGNOSTICS=1 FURAMI_TEST_PRE_FALLBACK=1)
    endif()
    target_include_directories(test-native PRIVATE "${FURAMI_NCNN_SOURCE}/glslang")
endif()

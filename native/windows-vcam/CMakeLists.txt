cmake_minimum_required(VERSION 3.20)
project(phonecam_bridge_vcam LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
# Static CRT: the DLL runs inside the Frame Server service and must not depend on a VC++ redist.
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")

add_library(phonecam_bridge_vcam SHARED
    src/dllmain.cpp
    src/MediaSource.cpp
    src/MediaStream.cpp
    src/FrameChannel.cpp
    src/exports.def
)
target_compile_definitions(phonecam_bridge_vcam PRIVATE UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX)
target_compile_options(phonecam_bridge_vcam PRIVATE /W4 /WX /permissive- /EHsc)
target_link_libraries(phonecam_bridge_vcam PRIVATE mfplat mfuuid advapi32 ole32 shell32)

# Audio Units (AUv2) for the mixer and the click, macOS only.
#
# nih-plug has no AU output, so clap-wrapper (free-audio, MIT) wraps the
# finished CLAP bundles: each .component carries its .clap inside
# (Contents/PlugIns) and loads it at run time. CI does this after packaging
# the CLAPs:
#
#   cmake -S tools/au -B build/au -DCMAKE_BUILD_TYPE=Release \
#         -DMIXER_CLAP=$PWD/out/OverdeckMixer.clap -DCLICK_CLAP=$PWD/out/OverdeckClick.clap
#   cmake --build build/au --config Release
#   → build/au/OverdeckMixer.component, build/au/OverdeckClick.component
#
# clap-wrapper downloads the CLAP SDK and Apple's AudioUnitSDK (Apache-2.0)
# at configure time.
#
# Codes: manufacturer "Adst" (Audiodestrukt; Apple reserves all-lowercase).
#   OverdeckMixer  aufx OdMx Adst   an effect: Deck A on the main bus,
#                                   B–D as extra input buses, Phones as a
#                                   second output bus
#   OverdeckClick  aumu OdCk Adst   an instrument with no MIDI in
# `auval -v aufx OdMx Adst` checks one once it's in
# ~/Library/Audio/Plug-Ins/Components.

cmake_minimum_required(VERSION 3.21)
project(overdeck-au VERSION 0.1.0 LANGUAGES C CXX OBJC OBJCXX)

if (NOT APPLE)
    message(FATAL_ERROR "Audio Units are macOS only")
endif()
foreach(v MIXER_CLAP CLICK_CLAP)
    if (NOT IS_DIRECTORY "${${v}}")
        message(FATAL_ERROR "-D${v}=<path to the .clap bundle> is required (got '${${v}}')")
    endif()
endforeach()

set(CMAKE_CXX_STANDARD 17)
set(CLAP_WRAPPER_DOWNLOAD_DEPENDENCIES ON CACHE BOOL "" FORCE)
set(CLAP_WRAPPER_BUILD_AUV2 ON CACHE BOOL "" FORCE)

include(FetchContent)
FetchContent_Declare(clap-wrapper
    GIT_REPOSITORY https://github.com/free-audio/clap-wrapper.git
    GIT_TAG        c3a2531a5e66572b4246fc64271e2103d0de37bb)   # main, 2026-11-19
FetchContent_MakeAvailable(clap-wrapper)

# overdeck_au(<Name> <clap bundle> <type> <subtype>)
function(overdeck_au name clap type subtype)
    add_library(${name}_auv2 MODULE)
    target_add_auv2_wrapper(
        TARGET            ${name}_auv2
        OUTPUT_NAME       "${name}"
        BUNDLE_IDENTIFIER "com.audiodestrukt.${name}"
        BUNDLE_VERSION    "${PROJECT_VERSION}"
        MANUFACTURER_NAME "Audiodestrukt"
        MANUFACTURER_CODE "Adst"
        SUBTYPE_CODE      "${subtype}"
        INSTRUMENT_TYPE   "${type}"
        MACOS_EMBEDDED_CLAP_LOCATION "${clap}")
endfunction()

overdeck_au(OverdeckMixer "${MIXER_CLAP}" aufx OdMx)
overdeck_au(OverdeckClick "${CLICK_CLAP}" aumu OdCk)

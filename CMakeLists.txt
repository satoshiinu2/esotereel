cmake_minimum_required(VERSION 3.16)
project(EsotereelGui)
set(CMAKE_RUNTIME_OUTPUT_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}")

# clangdがプロジェクト全体を解析できるようにビルドフラグを出力
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
set(QT_NO_PRIVATE_MODULE_WARNING ON CACHE BOOL "" FORCE)

# cmakeの設定
set(CMAKE_CXX_STANDARD 23)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTOUIC ON)
set(CMAKE_AUTORCC ON)

set(ESOTEREEL_GUI_HELPER_HEADER "build/include")
set(ESOTEREEL_ENABLE_GPU_PREVIEW ON)

# Allow setting Qt6 path via environment variable
if(NOT Qt6_DIR)
    if(DEFINED ENV{Qt6_DIR})
        list(APPEND CMAKE_PREFIX_PATH "$ENV{Qt6_DIR}")
    elseif(DEFINED ENV{QT_DIR})
        list(APPEND CMAKE_PREFIX_PATH "$ENV{QT_DIR}")
    endif()
endif()

# ビルドタイプに応じた設定の切り替え
if(NOT CMAKE_BUILD_TYPE OR CMAKE_BUILD_TYPE STREQUAL "Debug")
    set(IS_DEBUG TRUE)
else()
    set(IS_DEBUG FALSE)
endif()

if(IS_DEBUG)
    set(RUST_PROFILE "debug")
    set(RUST_FLAG "")
else()
    set(RUST_PROFILE "release")
    set(RUST_FLAG "--release")
endif()

# ライブラリの拡張子とか
if(WIN32)
    set(DLIB_EXT "dll")
    set(RLIB_PREFIX "")
    set(CLANGD_OS "windows")
    set(CLANGD_DEFINES "    \"-DUNICODE\",\n    \"-D_UNICODE\",")
    set(CLANGD_SYS_INC "")
elseif(APPLE)
    set(DLIB_EXT "dylib")
    set(RLIB_PREFIX "lib")
    set(CLANGD_OS "darwin")
    set(CLANGD_DEFINES "")
    set(CLANGD_SYS_INC "")
else()
    set(DLIB_EXT "so")
    set(RLIB_PREFIX "lib")
    set(CLANGD_OS "linux")
    set(CLANGD_DEFINES "")
    set(CLANGD_SYS_INC "    \"-isystem\", \"/usr/include\",")
endif()

# Qt6 components - Wayland is platform-specific
set(QT_COMPONENTS Widgets Network Gui Core LinguistTools)

find_package(Qt6 REQUIRED COMPONENTS ${QT_COMPONENTS})

# qt ads
include(FetchContent)
FetchContent_Declare(
    ads
    GIT_REPOSITORY https://github.com/githubuser0xFFFF/Qt-Advanced-Docking-System.git
    GIT_TAG        5.0.0  # Using stable version with wayland support
)
set(BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(ADS_VERSION "5.0.0" CACHE STRING "" FORCE)  # Match the tag
FetchContent_MakeAvailable(ads)

# ADSターゲットが存在する場合、そのターゲットに対する警告をすべて無効化する
if (TARGET qtadvanceddocking-qt6)
    if(NOT MSVC)
        # GCC/Clang用: すべての警告を抑制 (-w)
        target_compile_options(qtadvanceddocking-qt6 PRIVATE "-w")
    else()
        # MSVC用
        target_compile_options(qtadvanceddocking-qt6 PRIVATE "/W0")
    endif()
endif()

# Qt6のインクルードパスを、clangdが読めるフォーマットに一括変換
set(CLANGD_QT_PATHS "")
if(TARGET Qt6::Core)
    get_target_property(QT6_INC_DIRS Qt6::Core INTERFACE_INCLUDE_DIRECTORIES)
    foreach(dir ${QT6_INC_DIRS})
        # セミコロンやリストのバグを防ぐため、1つずつ安全に整形して蓄積
        set(CLANGD_QT_PATHS "${CLANGD_QT_PATHS}    \"-I${dir}\",\n")
    endforeach()
endif()

# ライブラリとコア
set(RUST_TARGET_DIR "${CMAKE_SOURCE_DIR}/build/target/${RUST_PROFILE}")
set(GUI_HLP_LIB "${RUST_TARGET_DIR}/${RLIB_PREFIX}esotereel_gui_helper.${DLIB_EXT}")
# MSVCはDLL本体を直接リンクできないため、リンク時は対応するインポートライブラリ(.dll.lib)を使う
if(WIN32)
    set(GUI_HLP_LINK_LIB "${GUI_HLP_LIB}.lib")
else()
    set(GUI_HLP_LINK_LIB "${GUI_HLP_LIB}")
endif()
set(CORE_BIN "${RUST_TARGET_DIR}/esotereel_core")
file(GLOB_RECURSE RUST_SRC_FILES CONFIGURE_DEPENDS
    "${CMAKE_SOURCE_DIR}/core/src/*"
    "${CMAKE_SOURCE_DIR}/lib/src/*"
    "${CMAKE_SOURCE_DIR}/guihlp/src/*"
    "${CMAKE_SOURCE_DIR}/Cargo.toml"
)

# rustビルドするやつ
set(RUST_BUILD_ENV "CARGO_TARGET_DIR=${CMAKE_SOURCE_DIR}/build/target")

# GUI Helper (ライブラリ) のビルドコマンド
set(GUI_HLP_OUTPUTS ${GUI_HLP_LIB})
if(WIN32)
    list(APPEND GUI_HLP_OUTPUTS ${GUI_HLP_LINK_LIB})
endif()

add_custom_command(
    OUTPUT ${GUI_HLP_OUTPUTS}
    COMMAND ${CMAKE_COMMAND} -E env ${RUST_BUILD_ENV} cargo build ${RUST_FLAG} -p esotereel_gui_helper
    WORKING_DIRECTORY ${CMAKE_SOURCE_DIR}
    DEPENDS ${RUST_SRC_FILES}
    USES_TERMINAL
    COMMENT "Building Rust GUI Helper (${RUST_PROFILE})..."
)

# Core (サーバー) のビルドコマンド
add_custom_command(
    OUTPUT ${CORE_BIN}
    COMMAND ${CMAKE_COMMAND} -E env ${RUST_BUILD_ENV} cargo build ${RUST_FLAG} -p esotereel_core
    WORKING_DIRECTORY ${CMAKE_SOURCE_DIR}
    DEPENDS ${RUST_SRC_FILES}
    USES_TERMINAL
    COMMENT "Building Rust Core Server (${RUST_PROFILE})..."
)

# GUI実行に必要なヘルパーライブラリのみを自動ビルド対象にする
add_custom_target(rust_gui_helper ALL DEPENDS ${GUI_HLP_OUTPUTS})

# サーバー側は必要なときだけ単体でビルドできるように分離 (ALL を外す)
add_custom_target(rust_core DEPENDS ${CORE_BIN})

# Clangのエラー回避
string(REPLACE "-mno-direct-extern-access" "" CMAKE_CXX_FLAGS "${CMAKE_CXX_FLAGS}")

# 実行ファイル
file(GLOB_RECURSE SRC_FILES CONFIGURE_DEPENDS gui/src/*.cpp gui/src/*.h)
if(NOT ESOTEREEL_ENABLE_GPU_PREVIEW)
    list(REMOVE_ITEM SRC_FILES
        "${CMAKE_SOURCE_DIR}/gui/src/window/widget/preview/GpuPreviewWidget.cpp"
        "${CMAKE_SOURCE_DIR}/gui/src/window/widget/preview/GpuPreviewWidget.h"
        "${CMAKE_SOURCE_DIR}/gui/src/window/widget/preview/GpuRenderWorker.cpp"
        "${CMAKE_SOURCE_DIR}/gui/src/window/widget/preview/GpuRenderWorker.h"
    )
endif()
add_executable(esotereel_gui ${SRC_FILES})

# ライブラリリンク
target_include_directories(esotereel_gui PRIVATE "${CMAKE_SOURCE_DIR}/${ESOTEREEL_GUI_HELPER_HEADER}" "${CMAKE_SOURCE_DIR}/gui/src")
target_link_libraries(esotereel_gui PRIVATE
    Qt6::Widgets
    Qt6::Network
    qtadvanceddocking-qt6
    ${GUI_HLP_LINK_LIB}
)

# 生成ヘッダ (esotereel_gui_helper.h) は rust_gui_helper の cargo ビルドで
# 作られるため、GUI のコンパイル開始をその完了後に順序付ける
add_dependencies(esotereel_gui rust_gui_helper)

# フラグ設定
if(ESOTEREEL_ENABLE_GPU_PREVIEW)
    target_compile_definitions(esotereel_gui PRIVATE
        ESOTEREEL_ENABLE_GPU_PREVIEW
    )
endif()

# windows向けの依存関係の解決
if(WIN32)
    add_custom_command(TARGET esotereel_gui POST_BUILD
        COMMAND "${CMAKE_COMMAND}" -E copy_if_different
            "$<TARGET_FILE:qtadvanceddocking-qt6>"
            "$<TARGET_FILE_DIR:esotereel_gui>"
        VERBATIM
        COMMENT "Deploying Qt Advanced Docking System"
    )
endif()

# デバッガー
# if(MSVC)
#     target_compile_options(esotereel_gui PRIVATE
#         "$<$<CONFIG:Debug>:/fsanitize=address>"
#     )
# elseif(CMAKE_CXX_COMPILER_ID MATCHES "GNU|Clang")
#     target_compile_options(esotereel_gui PRIVATE
#         "$<$<CONFIG:Debug>:-fsanitize=address>"
#         "$<$<CONFIG:Debug>:-fno-omit-frame-pointer>"
#     )

#     target_link_options(esotereel_gui PRIVATE
#         "$<$<CONFIG:Debug>:-fsanitize=address>"
#     )
# endif()

# translate
qt_add_translations(esotereel_gui
    TS_FILES
        gui/lang/esotereel_ja.ts
        gui/lang/esotereel_en.ts
)

# .clangd ファイルの動的生成設定
set(CLANGD_REMOVE_FLAG "  Remove: [-mno-direct-extern-access]\n")
set(CLANGD_CONTENT
"If:
  OS: ${CLANGD_OS}
CompileFlags:
  CompilationDatabase: build/cmake
${CLANGD_REMOVE_FLAG}
  Add: [
    \"-Igui\",
    \"-I${ESOTEREEL_GUI_HELPER_HEADER}\",
    \"-Ibuild/_deps/ads-src/src\",
${CLANGD_QT_PATHS}${CLANGD_SYS_INC}
${CLANGD_DEFINES}
    \"-std=c++23\"
  ]
Index:
  Background: Build
"
)

file(WRITE "${CMAKE_CURRENT_SOURCE_DIR}/.clangd" "${CLANGD_CONTENT}")

# C++ / Qt 側のテスト (Qt Test)。-DBUILD_TESTING=OFF で無効化できる。
include(CTest)
if(BUILD_TESTING)
    add_subdirectory(gui/tests)
endif()

# windows向けの依存関係の解決
if(WIN32)
    find_program(ESOTEREEL_POWERSHELL
        NAMES pwsh powershell
        REQUIRED
    )

    # Rust DLL を先にビルドしてから GUI をビルドする
    add_dependencies(esotereel_gui rust_gui_helper)

    # 開発用の実行環境をまとめて準備する
    add_custom_target(setup_windows_dev ALL
        COMMAND "${ESOTEREEL_POWERSHELL}"
            -NoProfile
            -ExecutionPolicy Bypass
            -File "${PROJECT_SOURCE_DIR}/scripts/setup-windows-dev.ps1"
            -Configuration "$<CONFIG>"
        WORKING_DIRECTORY "${PROJECT_SOURCE_DIR}"
        VERBATIM
    )

    add_dependencies(setup_windows_dev esotereel_gui)
endif()

# ========== Linux パッケージング (deb / rpm) ==========
# システム Qt に依存するパッケージ。AppImage と違い Qt はバンドルしない。
if(LINUX)
    include(GNUInstallDirs)

    # バージョンは git タグから取る。タグが無い間は 0.0.0+git<短縮ハッシュ>。
    find_package(Git QUIET)
    set(ESOTEREEL_VERSION "0.0.0+nogit")
    if(GIT_FOUND AND EXISTS "${CMAKE_SOURCE_DIR}/.git")
        execute_process(
            COMMAND ${GIT_EXECUTABLE} rev-parse --short HEAD
            WORKING_DIRECTORY ${CMAKE_SOURCE_DIR}
            OUTPUT_VARIABLE _esotereel_sha
            OUTPUT_STRIP_TRAILING_WHITESPACE
            ERROR_QUIET)
        execute_process(
            COMMAND ${GIT_EXECUTABLE} describe --tags --match "v*" --abbrev=0
            WORKING_DIRECTORY ${CMAKE_SOURCE_DIR}
            OUTPUT_VARIABLE _esotereel_tag
            OUTPUT_STRIP_TRAILING_WHITESPACE
            ERROR_QUIET)
        if(_esotereel_tag MATCHES "^v([0-9]+\\.[0-9]+\\.[0-9]+)$")
            set(_esotereel_base "${CMAKE_MATCH_1}")
            execute_process(
                COMMAND ${GIT_EXECUTABLE} describe --tags --match "v*" --exact-match HEAD
                WORKING_DIRECTORY ${CMAKE_SOURCE_DIR}
                OUTPUT_VARIABLE _esotereel_exact
                OUTPUT_STRIP_TRAILING_WHITESPACE
                ERROR_QUIET
                RESULT_VARIABLE _esotereel_exact_result)
            if(_esotereel_exact_result EQUAL 0)
                set(ESOTEREEL_VERSION "${_esotereel_base}")
            elseif(_esotereel_sha)
                set(ESOTEREEL_VERSION "${_esotereel_base}+git${_esotereel_sha}")
            endif()
        elseif(_esotereel_sha)
            set(ESOTEREEL_VERSION "0.0.0+git${_esotereel_sha}")
        endif()
    endif()
    message(STATUS "Esotereel version: ${ESOTEREEL_VERSION}")

    # 実行ファイルは lib 下のプライベート配置にし、/usr/bin には
    # APPDIR を指すランチャーを置く (lib/src/dirs.rs の install_dir 参照)。
    configure_file(
        "${CMAKE_SOURCE_DIR}/installer/linux/esotereel.sh.in"
        "${CMAKE_BINARY_DIR}/esotereel-launcher"
        @ONLY)
    install(PROGRAMS "${CMAKE_BINARY_DIR}/esotereel-launcher"
        DESTINATION "${CMAKE_INSTALL_BINDIR}" RENAME esotereel)
    install(PROGRAMS "$<TARGET_FILE:esotereel_gui>"
        DESTINATION "${CMAKE_INSTALL_LIBDIR}/esotereel" RENAME esotereel)
    install(PROGRAMS "${GUI_HLP_LIB}" DESTINATION "${CMAKE_INSTALL_LIBDIR}")
    install(DIRECTORY "${CMAKE_SOURCE_DIR}/plugins/"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/esotereel/std_plugins")
    install(FILES "${CMAKE_SOURCE_DIR}/installer/linux/esotereel.desktop"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/applications")
    install(FILES "${CMAKE_SOURCE_DIR}/installer/icon.png"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/icons/hicolor/256x256/apps"
        RENAME esotereel.png)
    install(FILES "${CMAKE_SOURCE_DIR}/LICENSE"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/doc/esotereel" RENAME copyright)

    set(CPACK_PACKAGE_NAME "esotereel")
    set(CPACK_PACKAGE_VENDOR "satoshiinu2")
    set(CPACK_PACKAGE_CONTACT "satoshiinu2 <satoshiinu2@users.noreply.github.com>")
    set(CPACK_PACKAGE_DESCRIPTION_SUMMARY "Video editing application with a client-server architecture")
    set(CPACK_PACKAGE_DESCRIPTION "Esotereel is a video editing application with a client-server architecture.")
    set(CPACK_PACKAGE_HOMEPAGE_URL "https://github.com/satoshiinu2/esotereel")
    set(CPACK_PACKAGE_VERSION "${ESOTEREEL_VERSION}")
    set(CPACK_RESOURCE_FILE_LICENSE "${CMAKE_SOURCE_DIR}/LICENSE")

    set(CPACK_DEBIAN_PACKAGE_SECTION "video")
    set(CPACK_DEBIAN_PACKAGE_PRIORITY "optional")
    set(CPACK_DEBIAN_PACKAGE_HOMEPAGE "https://github.com/satoshiinu2/esotereel")
    set(CPACK_DEBIAN_PACKAGE_SHLIBDEPS ON)

    set(CPACK_RPM_PACKAGE_LICENSE "GPL-3.0-only")
    set(CPACK_RPM_PACKAGE_GROUP "Applications/Multimedia")
    set(CPACK_RPM_PACKAGE_URL "https://github.com/satoshiinu2/esotereel")
    set(CPACK_RPM_PACKAGE_RELEASE "1%{?dist}")

    include(CPack)
endif()

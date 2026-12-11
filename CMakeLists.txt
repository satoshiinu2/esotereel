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

# C++ / Qt tests (the theme resolver is the only Qt-tested unit so far;
# the Rust workspace tests run via `cargo test --workspace`).
option(ESOTEREEL_BUILD_GUI_TESTS "Build the Qt GUI tests" ON)
if(ESOTEREEL_BUILD_GUI_TESTS)
    find_package(Qt6 REQUIRED COMPONENTS Test)
    enable_testing()
    add_executable(theme_test gui/tests/ThemeTest.cpp gui/src/theme/Theme.cpp)
    target_include_directories(theme_test PRIVATE "${CMAKE_SOURCE_DIR}/gui/src")
    target_link_libraries(theme_test PRIVATE Qt6::Core Qt6::Gui Qt6::Widgets Qt6::Test)
    add_test(NAME theme_test COMMAND theme_test)
endif()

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

# ========== Linux パッケージング (deb / rpm / flatpak) ==========
# システム Qt に依存するパッケージ。AppImage と違い Qt はバンドルしない。
# Flatpak は KDE ランタイムの Qt を使う。ESOTEREEL_FLATPAK=ON で
# Flatpak 用のランチャー (APPDIR を設定しないもの) を入れる。
option(ESOTEREEL_FLATPAK "Install the Flatpak launcher instead of the system launcher" OFF)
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
    # install(TARGETS) で入れるとビルド時の RUNPATH が除去される。
    # install(PROGRAMS) では除去されないため、バイナリには使わない。
    # 共有ライブラリも同じプライベート配置に入れ、バイナリの RUNPATH を
    # $ORIGIN にしてそこから読む。システムの lib 下に置くと ldconfig の
    # trigger や shlibs を求められるため (lintian: lacks-ldconfig-trigger、
    # no-shlibs、sharedobject-in-library-directory-missing-soname)。
    set_target_properties(esotereel_gui PROPERTIES INSTALL_RPATH "$ORIGIN")
    # deb/rpm は APPDIR=/ を設定するランチャー、Flatpak は APPDIR を設定しない
    # ランチャー (install_dir() は Flatpak では FLATPAK_ID で解決する)。
    if(ESOTEREEL_FLATPAK)
        configure_file(
            "${CMAKE_SOURCE_DIR}/installer/linux/esotereel-flatpak.sh.in"
            "${CMAKE_BINARY_DIR}/esotereel-launcher"
            @ONLY)
    else()
        configure_file(
            "${CMAKE_SOURCE_DIR}/installer/linux/esotereel.sh.in"
            "${CMAKE_BINARY_DIR}/esotereel-launcher"
            @ONLY)
    endif()
    configure_file(
        "${CMAKE_SOURCE_DIR}/installer/linux/esotereel.sh.in"
        "${CMAKE_BINARY_DIR}/esotereel-launcher"
        @ONLY)
    install(PROGRAMS "${CMAKE_BINARY_DIR}/esotereel-launcher"
        DESTINATION "${CMAKE_INSTALL_BINDIR}" RENAME esotereel COMPONENT esotereel)
    install(TARGETS esotereel_gui
        RUNTIME DESTINATION "${CMAKE_INSTALL_LIBDIR}/esotereel" COMPONENT esotereel)
    install(PROGRAMS "${GUI_HLP_LIB}"
        DESTINATION "${CMAKE_INSTALL_LIBDIR}/esotereel" COMPONENT esotereel)
    # install(PROGRAMS) で入れた共有ライブラリは CPack の strip 対象に
    # ならないため、ここで明示的に strip する。
    install(CODE "execute_process(COMMAND \"${CMAKE_STRIP}\" \"\$ENV{DESTDIR}\${CMAKE_INSTALL_PREFIX}/${CMAKE_INSTALL_LIBDIR}/esotereel/libesotereel_gui_helper.so\")" COMPONENT esotereel)
    # ADS は FetchContent でビルドされる共有ライブラリで、システムには無い。
    # 実行時に必要なのでパッケージ内に同梱する (AppImage は
    # linuxdeployqt がビルドツリーから束ねるため、この install 規則は使わない)。
    # 開発用シンボリックリンク (.so) はパッケージに含めない。
    install(TARGETS qtadvanceddocking-qt6
        LIBRARY DESTINATION "${CMAKE_INSTALL_LIBDIR}/esotereel"
        COMPONENT esotereel NAMELINK_COMPONENT ads-dev)
    install(DIRECTORY "${CMAKE_SOURCE_DIR}/plugins/"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/esotereel/std_plugins" COMPONENT esotereel
        USE_SOURCE_PERMISSIONS)
    # デスクトップファイルとアイコンは flatpak ではアプリ ID 名でないと
    # export されない (flatpak-builder が "non-allowed export filename"
    # として弾く)。deb/rpm は従来通り esotereel 名。
    if(ESOTEREEL_FLATPAK)
        set(ESOTEREEL_DESKTOP_ID "net.mreina_tits_leaks.Esotereel")
    else()
        set(ESOTEREEL_DESKTOP_ID "esotereel")
    endif()
    set(ESOTEREEL_DESKTOP_ICON "${ESOTEREEL_DESKTOP_ID}")
    configure_file(
        "${CMAKE_SOURCE_DIR}/installer/linux/esotereel.desktop.in"
        "${CMAKE_BINARY_DIR}/${ESOTEREEL_DESKTOP_ID}.desktop"
        @ONLY)
    install(FILES "${CMAKE_BINARY_DIR}/${ESOTEREEL_DESKTOP_ID}.desktop"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/applications" COMPONENT esotereel)
    # アイコンは各サイズを hicolor に入れる。単一の 1254px を 256x256 に
    # 置くと lintian が寸法違いを指摘するため、実寸のものを入れる。
    foreach(_esotereel_icon_size 16 22 24 32 48 64 128 256 512)
        install(FILES "${CMAKE_SOURCE_DIR}/installer/linux/icons/hicolor/${_esotereel_icon_size}x${_esotereel_icon_size}/apps/esotereel.png"
            DESTINATION "${CMAKE_INSTALL_DATADIR}/icons/hicolor/${_esotereel_icon_size}x${_esotereel_icon_size}/apps"
            RENAME "${ESOTEREEL_DESKTOP_ID}.png"
            COMPONENT esotereel)
    endforeach()
    # AppStream metainfo (Flatpak で必須、deb/rpm でもあると良い)。
    string(TIMESTAMP ESOTEREEL_DATE "%Y-%m-%d")
    configure_file(
        "${CMAKE_SOURCE_DIR}/installer/linux/net.mreina_tits_leaks.Esotereel.metainfo.xml.in"
        "${CMAKE_BINARY_DIR}/net.mreina_tits_leaks.Esotereel.metainfo.xml"
        @ONLY)
    install(FILES "${CMAKE_BINARY_DIR}/net.mreina_tits_leaks.Esotereel.metainfo.xml"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/metainfo" COMPONENT esotereel)
    install(FILES "${CMAKE_SOURCE_DIR}/installer/linux/esotereel.desktop"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/applications" COMPONENT esotereel)
    install(FILES "${CMAKE_SOURCE_DIR}/installer/icon.png"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/icons/hicolor/256x256/apps"
        RENAME esotereel.png COMPONENT esotereel)
    install(FILES "${CMAKE_SOURCE_DIR}/installer/linux/copyright"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/doc/esotereel" COMPONENT esotereel)

    # changelog.Debian.gz を git log から生成する (lintian の no-changelog 対策)。
    find_program(GZIP_EXECUTABLE gzip)
    if(GIT_FOUND AND GZIP_EXECUTABLE AND EXISTS "${CMAKE_SOURCE_DIR}/.git")
        execute_process(
            COMMAND ${GIT_EXECUTABLE} log -1 --format=%ad "--date=format:%a, %d %b %Y %H:%M:%S %z"
            WORKING_DIRECTORY ${CMAKE_SOURCE_DIR}
            OUTPUT_VARIABLE _esotereel_date
            OUTPUT_STRIP_TRAILING_WHITESPACE
            ERROR_QUIET)
        if(_esotereel_date)
            if(ESOTEREEL_VERSION MATCHES "^[0-9]+\\.[0-9]+\\.[0-9]+$")
                set(_esotereel_changelog_entry "Release ${ESOTEREEL_VERSION}.")
            else()
                set(_esotereel_changelog_entry "Development snapshot.")
            endif()
            file(WRITE "${CMAKE_BINARY_DIR}/changelog.Debian"
                "esotereel (${ESOTEREEL_VERSION}-1) unstable; urgency=medium\n\n  * ${_esotereel_changelog_entry}\n\n -- satoshiinu2 <satoshiinu2@users.noreply.github.com>  ${_esotereel_date}\n")
            execute_process(
                COMMAND ${GZIP_EXECUTABLE} -n -9 -c "${CMAKE_BINARY_DIR}/changelog.Debian"
                OUTPUT_FILE "${CMAKE_BINARY_DIR}/changelog.Debian.gz")
            install(FILES "${CMAKE_BINARY_DIR}/changelog.Debian.gz"
                DESTINATION "${CMAKE_INSTALL_DATADIR}/doc/esotereel" COMPONENT esotereel)
        endif()
    endif()

    set(CPACK_PACKAGE_NAME "esotereel")
    set(CPACK_PACKAGE_VENDOR "satoshiinu2")
    set(CPACK_PACKAGE_CONTACT "satoshiinu2 <satoshiinu2@users.noreply.github.com>")
    set(CPACK_PACKAGE_DESCRIPTION_SUMMARY "Video editing application with a client-server architecture")
    set(CPACK_PACKAGE_DESCRIPTION "Esotereel is a video editing application with a client-server architecture. It supports multiple simultaneous clients and an open plugin system.")
    set(CPACK_PACKAGE_HOMEPAGE_URL "https://github.com/satoshiinu2/esotereel")
    set(CPACK_PACKAGE_VERSION "${ESOTEREEL_VERSION}")
    set(CPACK_RESOURCE_FILE_LICENSE "${CMAKE_SOURCE_DIR}/LICENSE")
    set(CPACK_STRIP_FILES ON)

    set(CPACK_DEBIAN_PACKAGE_SECTION "video")
    set(CPACK_DEBIAN_PACKAGE_PRIORITY "optional")
    set(CPACK_DEBIAN_PACKAGE_HOMEPAGE "https://github.com/satoshiinu2/esotereel")
    set(CPACK_DEBIAN_PACKAGE_SHLIBDEPS ON)
    set(CPACK_DEBIAN_PACKAGE_RELEASE "1")
    # コンポーネント分割時は CPACK_PACKAGE_DESCRIPTION が無視されるため、
    # 長い説明はコンポーネント側に置く (要約は CPACK_PACKAGE_DESCRIPTION_SUMMARY)。
    set(CPACK_COMPONENT_ESOTEREEL_DESCRIPTION "Esotereel is a video editing application with a client-server architecture.\nIt supports multiple simultaneous clients and an open plugin system.")
    # コンポーネント単位のインストールではパッケージ名にコンポーネント名が
    # 付く (esotereel-esotereel になる) ため、明示的に esotereel に戻す。
    # ファイル名も既定ではコンポーネント名が付くため、Debian 流の
    # <name>_<version>_<arch>.deb (DEB-DEFAULT) に固定する。
    # RPM も同様にパッケージ名とファイル名を明示的に戻す。
    set(CPACK_DEBIAN_ESOTEREEL_PACKAGE_NAME "esotereel")
    set(CPACK_DEBIAN_FILE_NAME "DEB-DEFAULT")
    set(CPACK_RPM_ESOTEREEL_PACKAGE_NAME "esotereel")
    set(CPACK_RPM_FILE_NAME "RPM-DEFAULT")

    set(CPACK_RPM_PACKAGE_LICENSE "GPL-3.0-only")
    set(CPACK_RPM_PACKAGE_GROUP "Applications/Multimedia")
    set(CPACK_RPM_PACKAGE_URL "https://github.com/satoshiinu2/esotereel")
    set(CPACK_RPM_PACKAGE_RELEASE "1%{?dist}")
    # /usr/share/icons は hicolor-icon-theme の持ち物のため、パッケージの
    # 所有ディレクトリから外す (rpmlint: standard-dir-owned-by-package)。
    set(CPACK_RPM_EXCLUDE_FROM_AUTO_FILELIST_ADDITION "/usr/share/icons")

    # FetchContent で入る Qt Advanced Docking System も install() ルールを
    # 持つが、それをパッケージに含めない。esotereel コンポーネントだけを出す。
    # コンポーネント単位のインストールを有効にしないと、CPACK_COMPONENTS_ALL
    # は無視されて全コンポーネントが1つのパッケージに入る。
    set(CPACK_COMPONENTS_ALL esotereel)
    set(CPACK_DEB_COMPONENT_INSTALL ON)
    set(CPACK_RPM_COMPONENT_INSTALL ON)

    include(CPack)
endif()

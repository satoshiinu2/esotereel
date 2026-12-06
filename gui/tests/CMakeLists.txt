# C++ / Qt 側のテスト (Qt Test)。
# アプリ本体と同じコンパイル単位を小さなサポートライブラリとしてリンクし、
# FFI ラッパと UI ファクトリの「観測可能な契約」を検証する。
# 実サーバーや実プロジェクトが要る統合レベルの対象 (ClipPropertiesPanel 本体等)
# はここには含めない。

find_package(Qt6 REQUIRED COMPONENTS Test)

add_library(esotereel_gui_test_support STATIC
    "${CMAKE_SOURCE_DIR}/gui/src/ffi/FieldValue.cpp"
    "${CMAKE_SOURCE_DIR}/gui/src/ffi/Assets.cpp"
    "${CMAKE_SOURCE_DIR}/gui/src/window/dialog/property/FieldControlFactory.cpp"
)
target_include_directories(esotereel_gui_test_support PUBLIC
    "${CMAKE_SOURCE_DIR}/${ESOTEREEL_GUI_HELPER_HEADER}"
    "${CMAKE_SOURCE_DIR}/gui/src"
)
target_link_libraries(esotereel_gui_test_support PUBLIC
    Qt6::Widgets
    ${GUI_HLP_LINK_LIB}
)
# 生成ヘッダとヘルパーライブラリは cargo ビルドで作られるため順序付ける
add_dependencies(esotereel_gui_test_support rust_gui_helper)

function(esotereel_add_gui_test name)
    add_executable(${name} ${name}.cpp)
    target_link_libraries(${name} PRIVATE esotereel_gui_test_support Qt6::Test)
    # Windows では実行ファイルと同じフォルダの DLL が探索されるため、
    # ヘルパーライブラリを隣に置く (他 OS では無害)。
    add_custom_command(TARGET ${name} POST_BUILD
        COMMAND ${CMAKE_COMMAND} -E copy_if_different
            "${GUI_HLP_LIB}" "$<TARGET_FILE_DIR:${name}>"
        VERBATIM
    )
    add_test(NAME ${name} COMMAND ${name})
    set_tests_properties(${name} PROPERTIES ENVIRONMENT
        "QT_QPA_PLATFORM=offscreen;LD_LIBRARY_PATH=${RUST_TARGET_DIR};DYLD_LIBRARY_PATH=${RUST_TARGET_DIR}")
endfunction()

esotereel_add_gui_test(TestFieldValue)
esotereel_add_gui_test(TestFfiWrappers)
esotereel_add_gui_test(TestFieldControlFactory)

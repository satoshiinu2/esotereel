//! スクリプト名前空間化（ファイル単位＋制限付き import）の契約テスト
//!
//! 既存テストは合流前提の経路（corner_deform 等）しか持たず、import の
//! 解決規則・範囲制限・循環検出は未カバーだったため追加

use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use super::{CompiledScript, PluginModuleResolver, new_plugin_script_engine, new_script_engine};

/// 一時プラグインディレクトリ。Drop で削除
struct TempPlugin {
    root: PathBuf,
}

impl TempPlugin {
    fn new(files: &[(&str, &str)]) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "esotereel-import-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let plugin = Self { root };
        for (path, contents) in files {
            plugin.write(path, contents);
        }
        plugin
    }

    fn write(&self, path: &str, contents: &str) {
        let full = self.root.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, contents).unwrap();
    }

    fn engine(&self) -> rhai::Engine {
        new_plugin_script_engine(PluginModuleResolver::new(&self.root).unwrap())
    }

    fn compile(&self, path: &str) -> CompiledScript {
        CompiledScript::compile(&self.root, &self.root.join(path)).unwrap()
    }

    fn call(&self, path: &str) -> anyhow::Result<i64> {
        self.compile(path).call(&self.engine(), "main", ())
    }
}

impl Drop for TempPlugin {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn nested_relative_import_tracks_importer() {
    // import 元が変われば相対の基準も変わる
    let plugin = TempPlugin::new(&[
        (
            "components/main.rhai",
            "import \"./sub/helper\" as h; fn main() { h::value() }",
        ),
        (
            "components/sub/helper.rhai",
            "import \"../deep\" as d; import \"./sibling\" as s; \
             fn value() { d::value() + s::value() }",
        ),
        ("components/deep.rhai", "fn value() { 40 }"),
        ("components/sub/sibling.rhai", "fn value() { 2 }"),
    ]);
    assert_eq!(plugin.call("components/main.rhai").unwrap(), 42);
}

#[test]
fn root_and_bare_import_paths() {
    let plugin = TempPlugin::new(&[
        (
            "components/sub/main.rhai",
            "import \"/shared/util\" as u; import \"local\" as l; \
             fn main() { u::value() + l::value() }",
        ),
        ("shared/util.rhai", "fn value() { 40 }"),
        ("components/sub/local.rhai", "fn value() { 2 }"),
    ]);
    assert_eq!(plugin.call("components/sub/main.rhai").unwrap(), 42);
}

#[test]
fn parent_import_staying_inside_plugin() {
    // shader → component の形。../ で内側に留まるのは可
    let plugin = TempPlugin::new(&[
        (
            "shaders/main.rhai",
            "import \"../components/comp\" as c; fn main() { c::value() }",
        ),
        ("components/comp.rhai", "fn value() { 42 }"),
    ]);
    assert_eq!(plugin.call("shaders/main.rhai").unwrap(), 42);
}

#[test]
fn import_escaping_plugin_is_error() {
    let plugin = TempPlugin::new(&[(
        "components/main.rhai",
        "import \"../../secret\" as s; fn main() { s::value() }",
    )]);
    // プラグイン外に実在するファイルでも取り込めない
    let outside = plugin.root.parent().unwrap().join("secret.rhai");
    fs::write(&outside, "fn value() { 42 }").unwrap();
    let result = plugin.call("components/main.rhai");
    let _ = fs::remove_file(&outside);
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("outside the plugin directory"), "{error}");
}

#[cfg(unix)]
#[test]
fn symlink_escape_is_error() {
    let plugin = TempPlugin::new(&[(
        "components/main.rhai",
        "import \"./linked\" as s; fn main() { s::value() }",
    )]);
    let outside = plugin.root.parent().unwrap().join(format!(
        "esotereel-import-outside-{}.rhai",
        std::process::id()
    ));
    fs::write(&outside, "fn value() { 42 }").unwrap();
    std::os::unix::fs::symlink(&outside, plugin.root.join("components/linked.rhai")).unwrap();
    let result = plugin.call("components/main.rhai");
    let _ = fs::remove_file(&outside);
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("outside the plugin directory"), "{error}");
}

#[test]
fn double_import_evaluates_module_once() {
    // ダイヤモンド＋別名の二重 import でもトップレベル評価は1回
    let plugin = TempPlugin::new(&[
        (
            "main.rhai",
            "import \"./a\" as a; import \"./b\" as b; import \"./shared\" as s; \
             fn main() { a::value() + b::value() + s::value() }",
        ),
        ("a.rhai", "import \"./shared\" as s; fn value() { s::value() }"),
        ("b.rhai", "import \"./shared\" as s; fn value() { s::value() }"),
        ("shared.rhai", "bump(); fn value() { 14 }"),
    ]);
    let count = Arc::new(Mutex::new(0));
    let counter = count.clone();
    let mut engine = plugin.engine();
    engine.register_fn("bump", move || {
        *counter.lock().unwrap() += 1;
    });
    let script = plugin.compile("main.rhai");
    assert_eq!(script.call::<i64>(&engine, "main", ()).unwrap(), 42);
    assert_eq!(script.call::<i64>(&engine, "main", ()).unwrap(), 42);
    assert_eq!(*count.lock().unwrap(), 1);
}

#[test]
fn circular_import_is_error_with_chain() {
    let plugin = TempPlugin::new(&[
        ("a.rhai", "import \"./b\" as b; fn main() { b::value() }"),
        ("b.rhai", "import \"./a\" as a; fn value() { a::main() }"),
    ]);
    let error = format!("{:#}", plugin.call("a.rhai").unwrap_err());
    assert!(error.contains("circular import"), "{error}");
    assert!(error.contains("a.rhai -> b.rhai -> a.rhai"), "{error}");
}

#[test]
fn self_import_is_error() {
    let plugin = TempPlugin::new(&[(
        "main.rhai",
        "import \"./main\" as m; fn main() { m::main() }",
    )]);
    let error = format!("{:#}", plugin.call("main.rhai").unwrap_err());
    assert!(error.contains("circular import"), "{error}");
}

#[test]
fn missing_import_error_names_importer_and_target() {
    let plugin = TempPlugin::new(&[(
        "components/main.rhai",
        "import \"./nope\" as n; fn main() { n::value() }",
    )]);
    let error = format!("{:#}", plugin.call("components/main.rhai").unwrap_err());
    assert!(error.contains("components/main.rhai"), "{error}");
    assert!(error.contains("components/nope.rhai"), "{error}");
}

#[test]
fn different_components_define_same_render_frame() {
    // 名前空間分離の本命。合流時代は同名同引数で衝突していた形
    let plugin = TempPlugin::new(&[
        (
            "components/text_point/render.rhai",
            "fn render_frame(ctx, props) { 1 }",
        ),
        (
            "components/text_box/render.rhai",
            "fn render_frame(ctx, props) { 2 }",
        ),
    ]);
    let engine = plugin.engine();
    let point = plugin.compile("components/text_point/render.rhai");
    let text_box = plugin.compile("components/text_box/render.rhai");
    assert_eq!(
        point.call::<i64>(&engine, "render_frame", (0_i64, 0_i64)).unwrap(),
        1
    );
    assert_eq!(
        text_box
            .call::<i64>(&engine, "render_frame", (0_i64, 0_i64))
            .unwrap(),
        2
    );
}

#[test]
fn shader_without_import_cannot_call_dependency_function() {
    // [[requires]] は props 注入のみ。関数は import しないと見えない
    let plugin = TempPlugin::new(&[
        (
            "shaders/main.rhai",
            "fn main() { get_offsets(#{}) }",
        ),
        ("components/comp.rhai", "fn get_offsets(props) { 42 }"),
    ]);
    assert!(plugin.call("shaders/main.rhai").is_err());
}

#[test]
fn duplicate_function_in_same_file_is_compile_error() {
    // Rhai 本体の既存挙動を固定。引数数違いのオーバーロードは可
    let plugin = TempPlugin::new(&[
        ("dup.rhai", "fn f(x) { 1 } fn f(x) { 2 } fn main() { f(0) }"),
        (
            "overload.rhai",
            "fn f(x) { 1 } fn f(x, y) { 2 } fn main() { f(0) + f(0, 0) }",
        ),
    ]);
    assert!(
        CompiledScript::compile(&plugin.root, &plugin.root.join("dup.rhai")).is_err()
    );
    assert_eq!(plugin.call("overload.rhai").unwrap(), 3);
}

#[test]
fn invalid_import_forms_are_errors() {
    let plugin = TempPlugin::new(&[
        ("util.txt", "fn value() { 42 }"),
        ("sub/inner.rhai", "fn value() { 42 }"),
    ]);
    for (name, import) in [
        ("ext.rhai", "./util.txt"),
        ("backslash.rhai", ".\\\\sub\\\\inner"),
        ("dir.rhai", "./sub"),
        ("empty_segment.rhai", "./sub//inner"),
    ] {
        plugin.write(
            name,
            &format!("import \"{import}\" as u; fn main() {{ u::value() }}"),
        );
        let error = format!("{:#}", plugin.call(name).unwrap_err());
        assert!(error.contains("invalid import"), "{name}: {error}");
    }
}

#[test]
fn entry_script_outside_plugin_is_rejected() {
    // TOML の script 指定でプラグイン外を指す形も塞ぐ
    let plugin = TempPlugin::new(&[]);
    let outside = plugin.root.parent().unwrap().join(format!(
        "esotereel-import-entry-{}.rhai",
        std::process::id()
    ));
    fs::write(&outside, "fn main() { 42 }").unwrap();
    let result = CompiledScript::compile(&plugin.root, &outside);
    let _ = fs::remove_file(&outside);
    assert!(result.is_err());
}

#[test]
fn import_is_disabled_on_plain_engine() {
    // resolver なしエンジンでは import 自体が効かない（Issue #100）
    let plugin = TempPlugin::new(&[
        ("main.rhai", "import \"./util\" as u; fn main() { u::value() }"),
        ("util.rhai", "fn value() { 42 }"),
    ]);
    let script = plugin.compile("main.rhai");
    assert!(script.call::<i64>(&new_script_engine(), "main", ()).is_err());
}

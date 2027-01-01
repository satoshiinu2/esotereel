use std::path::{Path, PathBuf};

use anyhow::Context;

pub mod action;
pub mod assets;
pub use rhai::{Dynamic, EvalAltResult};
pub mod api;
pub mod bridge;
pub mod file_drop;
pub mod project;
pub mod props;
pub mod render;
pub mod resolver;

pub use resolver::PluginModuleResolver;

/// 上限付きのスクリプトエンジンを作る。
///
/// プラグインスクリプトの無限ループや深い再帰で呼び出し側が固まらないよう、
/// 実行系のエンジンは必ずこちらを使う。
pub(crate) fn new_script_engine() -> rhai::Engine {
    let mut engine = rhai::Engine::new();
    engine.set_max_operations(10_000_000);
    engine.set_max_call_levels(128);
    engine.set_max_expr_depths(128, 64);
    engine.set_max_array_size(1_000_000);
    engine.set_max_map_size(10_000);
    engine.set_max_string_size(10_000_000);
    // 既定は import 無効。プラグイン用は resolver 付きで作る
    engine.set_module_resolver(rhai::module_resolvers::DummyModuleResolver::new());
    engine
}

/// プラグイン内限定 import 付きのスクリプトエンジンを作る
pub(crate) fn new_plugin_script_engine(resolver: PluginModuleResolver) -> rhai::Engine {
    let mut engine = new_script_engine();
    engine.set_module_resolver(resolver);
    engine
}

thread_local! {
    /// for compile only
     static SCRIPT_ENGINE: rhai::Engine = new_script_engine();
}

/// ファイル単位でコンパイルしたプラグインスクリプト
///
/// 他ファイルの関数は `import` 経由でのみ見える。合流はしない
#[derive(Debug, Clone)]
pub struct CompiledScript {
    pub ast: rhai::AST,

    pub available_functions: Vec<String>,

    /// 入口ファイルの実パス（循環 import の連鎖表示用）
    pub source_path: Option<PathBuf>,
}

impl CompiledScript {
    /// プラグイン内の1ファイルをコンパイルする。
    ///
    /// `source_path` がプラグインディレクトリ外・`.rhai` 以外ならエラー。
    /// 同一ファイル内の同名同引数関数は Rhai 本体が弾く
    pub fn compile(plugin_dir: &Path, source_path: &Path) -> anyhow::Result<CompiledScript> {
        let root = plugin_dir.canonicalize().with_context(|| {
            format!(
                "failed to resolve plugin directory {}",
                plugin_dir.display()
            )
        })?;
        let canonical = source_path
            .canonicalize()
            .with_context(|| format!("failed to resolve script {}", source_path.display()))?;
        if !canonical.starts_with(&root) {
            anyhow::bail!(
                "script `{}` is outside the plugin directory",
                source_path.display()
            );
        }
        if canonical.extension().is_none_or(|e| e != "rhai") {
            anyhow::bail!("script `{}` is not a `.rhai` file", source_path.display());
        }
        let ast = SCRIPT_ENGINE.with(|engine| engine.compile_file(canonical.clone()))?;
        let available_functions = ast.iter_functions().map(|f| f.name.to_string()).collect();
        Ok(CompiledScript {
            ast,
            available_functions,
            source_path: Some(canonical),
        })
    }

    /// コンパイル済み AST から作る（ファイルを持たないスクリプト用）
    pub fn from_ast(ast: rhai::AST) -> CompiledScript {
        let available_functions = ast.iter_functions().map(|f| f.name.to_string()).collect();
        CompiledScript {
            ast,
            available_functions,
            source_path: None,
        }
    }

    pub fn call<R: Clone + Send + Sync + 'static>(
        &self,
        engine: &rhai::Engine,
        fn_name: &str,
        args: impl rhai::FuncArgs,
    ) -> anyhow::Result<R> {
        // 入口を循環検出の連鎖先頭に積む
        let _guard = self
            .source_path
            .as_deref()
            .map(resolver::EntryScriptGuard::enter);
        let mut scope = rhai::Scope::new();
        let result = engine
            .call_fn::<R>(&mut scope, &self.ast, fn_name, args)
            .map_err(|e| anyhow::anyhow!("Function '{}' call error: {}", fn_name, e))?;
        Ok(result)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/script/import_tests.rs"]
mod import_tests;

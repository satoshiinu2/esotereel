//! プラグイン内限定の Rhai モジュール解決
//!
//! `import` の解決先をプラグインディレクトリ内に閉じる。パス規約は
//! `./`・`../`・接頭辞なしが import 元ファイルからの相対、`/` が
//! プラグインルート基準。拡張子は `.rhai` のみ（省略時は補完）

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::Context;
use rhai::{Dynamic, EvalAltResult, Module, Position, Scope, Shared};

type SharedModule = Shared<Module>;

thread_local! {
    /// 解決中の import 連鎖（循環検出用、実パス）
    static RESOLVING: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    /// resolver 再入の深さ（最外側だけ評価ロックを取る）
    static RESOLVE_DEPTH: RefCell<usize> = const { RefCell::new(0) };
}

/// 入口スクリプトを解決連鎖の先頭に積むガード
///
/// 自己 import と入口へ戻る循環を連鎖ごとエラーに出すため
pub(crate) struct EntryScriptGuard;

impl EntryScriptGuard {
    pub(crate) fn enter(source_path: &Path) -> Self {
        RESOLVING.with(|stack| stack.borrow_mut().push(source_path.to_path_buf()));
        Self
    }
}

impl Drop for EntryScriptGuard {
    fn drop(&mut self) {
        RESOLVING.with(|stack| {
            stack.borrow_mut().pop();
        });
    }
}

struct ResolverInner {
    /// プラグインルート（実パス）
    root: PathBuf,
    /// 実パス → 評価済みモジュール（ダイヤモンド import の評価は1回）
    cache: Mutex<HashMap<PathBuf, SharedModule>>,
    /// モジュール評価の直列化（並行 import でも評価1回）
    eval_lock: Mutex<()>,
}

/// プラグイン単位のモジュール resolver。複製はキャッシュを共有する
#[derive(Clone)]
pub struct PluginModuleResolver {
    inner: Arc<ResolverInner>,
}

impl PluginModuleResolver {
    /// プラグインディレクトリを解決範囲として作る。存在しないとエラー
    pub fn new(plugin_dir: &Path) -> anyhow::Result<Self> {
        let root = plugin_dir.canonicalize().with_context(|| {
            format!(
                "failed to resolve plugin directory {}",
                plugin_dir.display()
            )
        })?;
        Ok(Self {
            inner: Arc::new(ResolverInner {
                root,
                cache: Mutex::new(HashMap::new()),
                eval_lock: Mutex::new(()),
            }),
        })
    }

    /// 同じプラグイン読み込み由来か（再読み込み後の古いキャッシュ判定用）
    pub fn same_instance(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// プラグインルート相対の表示パス（エラー用、区切りは `/`）
    fn display_path(&self, path: &Path) -> String {
        match path.strip_prefix(&self.inner.root) {
            Ok(relative) => relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
            Err(_) => path.display().to_string(),
        }
    }

    fn error(&self, message: String, pos: Position) -> Box<EvalAltResult> {
        Box::new(EvalAltResult::ErrorRuntime(Dynamic::from(message), pos))
    }

    /// import パス文字列を実パスへ解決する。範囲外・不正形式はエラー
    fn resolve_path(
        &self,
        importer: Option<&Path>,
        path: &str,
        pos: Position,
    ) -> Result<PathBuf, Box<EvalAltResult>> {
        let importer_label = importer
            .map(|p| self.display_path(p))
            .unwrap_or_else(|| "<unknown>".to_string());
        let invalid = |reason: &str| {
            self.error(
                format!("invalid import `{path}` in `{importer_label}`: {reason}"),
                pos,
            )
        };

        if path.is_empty() {
            return Err(invalid("empty path"));
        }
        if path.contains('\\') {
            return Err(invalid("use `/` as the path separator"));
        }
        let bytes = path.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return Err(invalid("drive letters are not allowed"));
        }

        let (base, rest) = if let Some(rest) = path.strip_prefix('/') {
            (self.inner.root.clone(), rest)
        } else {
            let Some(importer) = importer else {
                return Err(invalid("relative import without a source file"));
            };
            let Some(parent) = importer.parent() else {
                return Err(invalid("source file has no parent directory"));
            };
            (parent.to_path_buf(), path)
        };

        let segments: Vec<&str> = rest.split('/').collect();
        if segments.iter().any(|s| s.is_empty()) {
            return Err(invalid("empty path segment"));
        }
        let Some(last) = segments.last() else {
            return Err(invalid("empty path"));
        };
        if *last == "." || *last == ".." {
            return Err(invalid("directory import is not allowed"));
        }
        // 拡張子は .rhai のみ。省略時は補完
        let file_name = match last.rsplit_once('.') {
            Some((stem, "rhai")) if !stem.is_empty() => last.to_string(),
            Some((_, _)) => return Err(invalid("only `.rhai` files can be imported")),
            None => format!("{last}.rhai"),
        };

        // ディレクトリ指定は index 解決しない
        let mut raw = base.clone();
        for segment in &segments {
            raw.push(segment);
        }
        if raw.is_dir() {
            return Err(invalid("directory import is not allowed"));
        }

        let mut candidate = base;
        for segment in &segments[..segments.len() - 1] {
            candidate.push(segment);
        }
        candidate.push(file_name);

        // ErrorModuleNotFound は Rhai 本体が握り潰して素のパスに差し替えるため、
        // import 元と解決先を残すには Runtime エラーで返す
        let canonical = candidate.canonicalize().map_err(|_| {
            self.error(
                format!(
                    "module not found: `{path}` imported from `{importer_label}` (resolved to `{}`)",
                    self.display_path(&candidate)
                ),
                pos,
            )
        })?;
        // symlink 経由の脱出も実パスで判定
        if !canonical.starts_with(&self.inner.root) {
            return Err(self.error(
                format!(
                    "import `{path}` in `{importer_label}` resolves outside the plugin directory"
                ),
                pos,
            ));
        }
        if !canonical.is_file() {
            return Err(invalid("not a file"));
        }
        Ok(canonical)
    }

    fn resolve_inner(
        &self,
        engine: &rhai::Engine,
        importer: Option<&Path>,
        path: &str,
        pos: Position,
    ) -> Result<SharedModule, Box<EvalAltResult>> {
        let canonical = self.resolve_path(importer, path, pos)?;

        if let Some(module) = self
            .inner
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&canonical)
        {
            return Ok(module.clone());
        }

        // 循環検出。連鎖はプラグイン相対で出す
        let cycle = RESOLVING.with(|stack| {
            let stack = stack.borrow();
            stack.contains(&canonical).then(|| {
                let mut chain: Vec<String> = stack.iter().map(|p| self.display_path(p)).collect();
                chain.push(self.display_path(&canonical));
                chain.join(" -> ")
            })
        });
        if let Some(chain) = cycle {
            return Err(self.error(format!("circular import: {chain}"), pos));
        }

        let mut ast = engine.compile_file(canonical.clone()).map_err(|err| {
            Box::new(EvalAltResult::ErrorInModule(
                self.display_path(&canonical),
                err,
                pos,
            ))
        })?;
        // ネストした相対 import の基準はこのファイル自身
        ast.set_source(canonical.to_string_lossy().as_ref());

        RESOLVING.with(|stack| stack.borrow_mut().push(canonical.clone()));
        let evaluated = Module::eval_ast_as_new(Scope::new(), &ast, engine);
        RESOLVING.with(|stack| {
            stack.borrow_mut().pop();
        });
        let module: SharedModule = evaluated
            .map_err(|err| {
                Box::new(EvalAltResult::ErrorInModule(
                    self.display_path(&canonical),
                    err,
                    pos,
                ))
            })?
            .into();

        self.inner
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(canonical, module.clone());
        Ok(module)
    }
}

impl rhai::module_resolvers::ModuleResolver for PluginModuleResolver {
    fn resolve(
        &self,
        engine: &rhai::Engine,
        source: Option<&str>,
        path: &str,
        pos: Position,
    ) -> Result<SharedModule, Box<EvalAltResult>> {
        // 最外側の解決だけ評価ロックを保持（再入は同一スレッドの連鎖内）
        let outermost = RESOLVE_DEPTH.with(|depth| {
            let mut depth = depth.borrow_mut();
            let outermost = *depth == 0;
            *depth += 1;
            outermost
        });
        let _guard = outermost.then(|| {
            self.inner
                .eval_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner())
        });
        let importer = source.map(Path::new);
        let result = self.resolve_inner(engine, importer, path, pos);
        RESOLVE_DEPTH.with(|depth| *depth.borrow_mut() -= 1);
        result
    }
}

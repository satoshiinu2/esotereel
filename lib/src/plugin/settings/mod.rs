//! 統一された設定ストアです。
//!
//! 組み込みキー（`declared_keys`）とプラグインの設定スキーマを1つの
//! レジストリに載せ、ユーザー層・プロジェクト層の2層で解決します。
//! 値の型は `FieldValue` で、層ファイルは `settings.toml` です。
//! ドットキー（`chunk.unload_after_secs`）は `[section]`＋`leaf`、
//! 名前空間付きキー（`core:clip.canvas_width`）は引用符付きフラットキー
//! として読み書きします。
//!
//! `core:log.level`／`core:log.filters` は起動前に要るため、層ファイル
//! ではなく PreBootstrapSettings で永続化します（`core_backed`）。
//! このストアはメモリ上の値を保持し、FFI 側が prebootstrap ファイルへの
//! 保存を行います。

mod declared;
mod layer_file;
mod registry;

pub use declared::{BuiltinSetting, declared_keys};
pub use layer_file::{
    LayerValues, check_value_against_kind, field_value_to_toml, read_layer_file, resolve_effective,
    write_layer_value,
};
pub use registry::{Layer, SettingKeyInfo, SettingScope};

use std::{collections::HashMap, path::Path};

use anyhow::Context;

use crate::plugin::{
    NamespacedID,
    property::{PropertySchema, value::FieldValue},
};

/// 設定ストアです。
///
/// レジストリ（宣言済みキー）と、ユーザー層・プロジェクト層の値を保持します。
/// 実効値は既定値の上にスコープが許す層の値を重ねて解決します。
#[derive(Debug)]
pub struct SettingsStore {
    registry: Vec<SettingKeyInfo>,
    user: LayerValues,
    project: LayerValues,
    /// `project` がどのプロジェクトフォルダから読んだものか。
    /// フォルダが変わったら `sync_project_layer` で読み直します。
    loaded_project_folder: Option<String>,
}

impl SettingsStore {
    /// 組み込みキーだけのレジストリでストアを作ります。
    pub fn new() -> Self {
        Self {
            registry: declared_keys(),
            user: LayerValues::default(),
            project: LayerValues::default(),
            loaded_project_folder: None,
        }
    }

    /// レジストリへの参照を返します。
    pub fn registry(&self) -> &[SettingKeyInfo] {
        &self.registry
    }

    /// 組み込み設定のIDをレジストリから取得します。
    pub fn builtin_key(&self, setting: BuiltinSetting) -> Option<&NamespacedID> {
        self.registry
            .iter()
            .find(|info| {
                info.key.plugin_id() == "core" && info.key.local_id() == setting.local_id()
            })
            .map(|info| &info.key)
    }

    pub fn effective_builtin_value(&self, setting: BuiltinSetting) -> Option<FieldValue> {
        self.builtin_key(setting)
            .and_then(|key| self.effective_value(key))
    }

    pub fn effective_builtin_int(&self, setting: BuiltinSetting, fallback: i64) -> i64 {
        self.builtin_key(setting)
            .map_or(fallback, |key| self.effective_int(key, fallback))
    }

    pub fn effective_builtin_bool(&self, setting: BuiltinSetting, fallback: bool) -> bool {
        self.builtin_key(setting)
            .map_or(fallback, |key| self.effective_bool(key, fallback))
    }

    pub fn set_builtin_memory_value(
        &mut self,
        setting: BuiltinSetting,
        value: FieldValue,
    ) -> anyhow::Result<()> {
        let key = self
            .builtin_key(setting)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("built-in setting {:?} is not registered", setting))?;
        self.set_memory_value(&key, value)
    }

    pub fn reset_builtin_memory_value(&mut self, setting: BuiltinSetting) -> anyhow::Result<()> {
        let key = self
            .builtin_key(setting)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("built-in setting {:?} is not registered", setting))?;
        self.reset_memory_value(&key)
    }

    /// プラグインの設定スキーマをレジストリへ追加します。
    ///
    /// スキーマはスコープを明示的に宣言しなければならず、未宣言はエラーです。
    /// 重複するキーがある場合もエラーを返します。
    ///
    /// 検証と登録を分け、途中で失敗してもレジストリが半分だけ変わった
    /// 状態にならないようにします。
    pub fn merge_fields(&mut self, fields: Vec<PropertySchema>) -> anyhow::Result<()> {
        let mut infos = Vec::with_capacity(fields.len());
        for field in fields {
            let scope = field.settings_scope.ok_or_else(|| {
                anyhow::anyhow!(
                    "setting key {} must declare a scope explicitly (user_only, project_only or overridable)",
                    field.key
                )
            })?;
            let key =
                field.key.as_namespaced().cloned().ok_or_else(|| {
                    anyhow::anyhow!("setting key {} must be namespaced", field.key)
                })?;
            if self.registry.iter().any(|info| info.key == key)
                || infos.iter().any(|info: &SettingKeyInfo| info.key == key)
            {
                anyhow::bail!("duplicate settings key: {}", key);
            }
            infos.push(SettingKeyInfo {
                key: key.clone(),
                scope,
                kind: field.kind.clone(),
                default_value: Some(field.default.clone()),
                category: field.category.clone(),
                label: field.label.clone(),
                prebootstraped: false,
            });
        }
        for info in infos {
            let key = info.key.clone();
            self.registry.push(info);
            // ファイルに先に書かれていた保留中の値を適用します。
            self.apply_pending_for_key(&key);
        }
        Ok(())
    }

    /// 保留中の生値を、レジストリにあるキーへ適用します。
    fn apply_pending_for_key(&mut self, key: &NamespacedID) {
        let Some(info) = self.registry.iter().find(|info| info.key == *key) else {
            return;
        };
        for layer_values in [&mut self.user, &mut self.project] {
            let Some(raw) = layer_values.pending.remove(key) else {
                continue;
            };
            match info.kind.parse_toml_to(&raw) {
                Ok(value) => {
                    layer_values.values.insert(key.clone(), value);
                }
                Err(error) => {
                    log::warn!("Ignoring invalid setting {key}: {error}");
                }
            }
        }
    }

    /// レジストリからキー情報を引きます。
    pub fn info(&self, key: &NamespacedID) -> Option<&SettingKeyInfo> {
        self.registry.iter().find(|info| info.key == *key)
    }

    /// ユーザー層ファイルを読み込みます。
    ///
    /// `core:` で始まるキー（prebootstrap 永続化）のメモリ上の値は
    /// 層ファイルには無いため、読み直しで消えないよう保持します。
    pub fn load_user_layer(&mut self, path: &Path) -> anyhow::Result<()> {
        let fresh = read_layer_file(path, &self.registry)
            .with_context(|| format!("failed to load user settings from {}", path.display()))?;
        let mut user = fresh;
        for (key, value) in std::mem::take(&mut self.user.values) {
            if self
                .registry
                .iter()
                .any(|info| info.key == key && info.prebootstraped)
            {
                user.values.insert(key, value);
            }
        }
        self.user = user;
        Ok(())
    }

    /// プロジェクトフォルダが変わっていたら、プロジェクト層ファイルを
    /// 読み直します。フォルダが無ければプロジェクト層は空になります。
    pub fn sync_project_layer(&mut self, project_dir: Option<&Path>) -> anyhow::Result<()> {
        let folder = project_dir.map(|dir| dir.to_string_lossy().into_owned());
        if folder == self.loaded_project_folder {
            return Ok(());
        }
        self.loaded_project_folder = folder;
        self.project = match project_dir {
            Some(dir) => {
                read_layer_file(&dir.join("settings.toml"), &self.registry).with_context(|| {
                    format!(
                        "failed to load project settings from {}",
                        dir.join("settings.toml").display()
                    )
                })?
            }
            None => LayerValues::default(),
        };
        Ok(())
    }

    /// 解決済みの実効値をすべて返します。
    pub fn effective_values(&self) -> HashMap<NamespacedID, FieldValue> {
        resolve_effective(
            &self.registry,
            &[(Layer::User, &self.user), (Layer::Project, &self.project)],
        )
    }

    /// 指定キーの実効値を返します。未宣言のキーは `None` です。
    pub fn effective_value(&self, key: &NamespacedID) -> Option<FieldValue> {
        self.effective_values().get(key).cloned()
    }

    /// 指定キーの実効値を `i64` として返します。未宣言・未設定・型違いの
    /// キーはフォールバックを返します。サーバー側など、解決済みの
    /// 組み込みキーを読む場合に使います。
    pub fn effective_int(&self, key: &NamespacedID, fallback: i64) -> i64 {
        match self.effective_value(key) {
            Some(FieldValue::Int(value)) => value,
            _ => fallback,
        }
    }

    /// 指定キーの実効値を `bool` として返します。未宣言・未設定・型違いの
    /// キーはフォールバックを返します。
    pub fn effective_bool(&self, key: &NamespacedID, fallback: bool) -> bool {
        match self.effective_value(key) {
            Some(FieldValue::Bool(value)) => value,
            _ => fallback,
        }
    }

    /// 指定した層の生値を返します。未設定・未宣言のキーは `None` です。
    pub fn layer_value(&self, layer: Layer, key: &NamespacedID) -> Option<FieldValue> {
        match layer {
            Layer::User => self.user.values.get(key).cloned(),
            Layer::Project => self.project.values.get(key).cloned(),
        }
    }

    /// ある層から見た全エントリを返します（FFI の一覧表示用）。
    pub fn list_for_layer(&self, layer: Layer) -> Vec<ListedSetting> {
        let effective = self.effective_values();
        // プロジェクトを開いていないとき、プロジェクト層は編集できない。
        let project_open = self.loaded_project_folder.is_some();
        self.registry
            .iter()
            .map(|info| {
                let editable_here =
                    info.scope.allows(layer) && (layer == Layer::User || project_open);
                // スコープ外の層に書かれた値は実効値解決で無視されるため、
                // 「設定済み」としても表示しない。
                let is_set = info.scope.allows(layer)
                    && match layer {
                        Layer::User => self.user.values.contains_key(&info.key),
                        Layer::Project => self.project.values.contains_key(&info.key),
                    };
                ListedSetting {
                    key: info.key.clone(),
                    scope: info.scope,
                    editable_here,
                    is_set,
                    layer_value: if is_set {
                        self.layer_value(layer, &info.key)
                    } else {
                        None
                    },
                    effective_value: effective.get(&info.key).cloned(),
                    default_value: info.default_value.clone(),
                    category: info.category.clone(),
                    label: info.label.clone(),
                    kind: info.kind.clone(),
                }
            })
            .collect()
    }

    /// 層に値を設定します。層ファイルへ書き込み、メモリ上の層値も更新します。
    ///
    /// スコープ外の層・未宣言のキー・型に合わない値はエラーです。
    /// `core:` で始まるキー（prebootstrap 永続化）はここでは扱わず、
    /// `set_memory_value` を使ってください。
    pub fn set_layer_value(
        &mut self,
        layer: Layer,
        key: &NamespacedID,
        value: FieldValue,
        file: &Path,
    ) -> anyhow::Result<()> {
        let info = self
            .registry
            .iter()
            .find(|info| info.key == *key)
            .ok_or_else(|| anyhow::anyhow!("unknown setting key `{key}`"))?;
        if info.prebootstraped {
            anyhow::bail!(
                "setting `{key}` is stored in the prebootstrap file, not in a layer file"
            );
        }
        if !info.scope.allows(layer) {
            anyhow::bail!("setting `{key}` cannot be set in this layer (scope)");
        }
        check_value_against_kind(&info.kind, &value)?;
        write_layer_value(file, key, &info.kind, Some(&value))?;
        match layer {
            Layer::User => {
                self.user.values.insert(info.key.clone(), value);
            }
            Layer::Project => {
                self.project.values.insert(info.key.clone(), value);
            }
        }
        Ok(())
    }

    /// 層からキーを削除します（＝既定値へリセット）。層ファイルとメモリ上の
    /// 層値の両方から消します。
    pub fn reset_layer_value(
        &mut self,
        layer: Layer,
        key: &NamespacedID,
        file: &Path,
    ) -> anyhow::Result<()> {
        let info = self
            .registry
            .iter()
            .find(|info| info.key == *key)
            .ok_or_else(|| anyhow::anyhow!("unknown setting key `{key}`"))?;
        if info.prebootstraped {
            anyhow::bail!(
                "setting `{key}` is stored in the prebootstrap file, not in a layer file"
            );
        }
        if !info.scope.allows(layer) {
            anyhow::bail!("setting `{key}` cannot be set in this layer (scope)");
        }
        write_layer_value(file, key, &info.kind, None)?;
        match layer {
            Layer::User => {
                self.user.values.remove(&info.key);
            }
            Layer::Project => {
                self.project.values.remove(&info.key);
            }
        }
        Ok(())
    }

    /// メモリ上のユーザー層の値を直接設定します（ファイルには書きません）。
    ///
    /// 起動時に PreBootstrapSettings から `core:log.*` の初期値を入れる場合と、
    /// FFI が `core:` キーを prebootstrap ファイルへ保存する場合に使います。
    pub fn set_memory_value(
        &mut self,
        key: &NamespacedID,
        value: FieldValue,
    ) -> anyhow::Result<()> {
        let info = self
            .registry
            .iter()
            .find(|info| info.key == *key)
            .ok_or_else(|| anyhow::anyhow!("unknown setting key `{key}`"))?;
        check_value_against_kind(&info.kind, &value)?;
        self.user.values.insert(info.key.clone(), value);
        Ok(())
    }

    /// メモリ上のユーザー層の値を消します（実効値は既定値に戻ります）。
    ///
    /// `core:` キーのリセットに使います（prebootstrap ファイルへの保存は
    /// 呼び出し側が行います）。
    pub fn reset_memory_value(&mut self, key: &NamespacedID) -> anyhow::Result<()> {
        if self.registry.iter().all(|info| info.key != *key) {
            anyhow::bail!("unknown setting key `{key}`");
        }
        self.user.values.remove(key);
        Ok(())
    }

    /// 登録されているカテゴリ（` > ` で連結したもの）の一覧を返します。
    pub fn get_categories(&self) -> Vec<String> {
        let mut categories = std::collections::HashSet::new();
        for info in &self.registry {
            if !info.category.is_empty() {
                categories.insert(info.category.join(" > "));
            }
        }
        let mut cats: Vec<_> = categories.into_iter().collect();
        cats.sort();
        cats
    }
}

/// ある層から見た設定エントリ1件です。FFI の `CSetting` に対応します。
#[derive(Debug, Clone)]
pub struct ListedSetting {
    pub key: NamespacedID,
    pub scope: SettingScope,
    pub editable_here: bool,
    pub is_set: bool,
    pub layer_value: Option<FieldValue>,
    pub effective_value: Option<FieldValue>,
    pub default_value: Option<FieldValue>,
    pub category: Vec<String>,
    pub label: String,
    pub kind: crate::plugin::property::value::FieldTypeKind,
}

#[cfg(test)]
#[path = "../../../tests/unit/settings_tests.rs"]
mod tests;

impl Default for SettingsStore {
    fn default() -> Self {
        Self::new()
    }
}

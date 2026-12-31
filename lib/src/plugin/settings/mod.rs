//! 統一設定ストア
//!
//! 組み込みキーとプラグインスキーマを1レジストリへ、ユーザー層・プロジェクト層
//! で解決。値は `FieldValue`、層ファイルは `settings.toml`（キー表記は
//! `layer_file` 参照）。`core:log.*` は起動前に要るため PreBootstrapSettings で
//! 永続化（`core_backed`、保存は FFI 側）。ここはメモリ上の値のみ保持

pub mod declared;
mod layer_file;
mod registry;

pub use declared::declared_keys;
pub use layer_file::{LayerValues, read_layer_file, resolve_effective, write_layer_value};
pub use registry::{Layer, SettingKeyInfo, SettingScope};

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use anyhow::Context;

use crate::{
    plugin::{
        NamespacedID,
        property::{PropertySchema, value::FieldValue},
    },
    project::ids::AssetRef,
    util::color::RgbaColor,
};

/// 設定ストア。レジストリとユーザー層・プロジェクト層の値を保持。
/// 実効値は既定値＋スコープ許可層で解決
#[derive(Debug)]
pub struct SettingsStore {
    registry: Vec<SettingKeyInfo>,
    /// キー → `registry` 内の位置。表示順は `registry` の順序が正で、
    /// こちらはキー引きを線形探索にしないための副索引です。
    registry_index: HashMap<NamespacedID, usize>,
    user: LayerValues,
    project: LayerValues,
    /// `project` がどのプロジェクトフォルダから読んだものか。
    /// フォルダが変わったら `sync_project_layer` で読み直します。
    loaded_project_folder: Option<String>,
}

impl SettingsStore {
    /// 組み込みキーだけのレジストリでストアを作ります。
    pub fn new() -> Self {
        let registry = declared_keys();
        let registry_index = registry
            .iter()
            .enumerate()
            .map(|(index, info)| (info.key.clone(), index))
            .collect();
        Self {
            registry,
            registry_index,
            user: LayerValues::default(),
            project: LayerValues::default(),
            loaded_project_folder: None,
        }
    }

    /// レジストリへの参照を返します。
    pub fn registry(&self) -> &[SettingKeyInfo] {
        &self.registry
    }

    /// プラグイン設定スキーマ追加。スコープ未宣言・キー重複はエラー。
    /// 検証と登録を分け、途中失敗で半端に変わらない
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
            if self.registry_index.contains_key(&key)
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
            self.registry_index.insert(key.clone(), self.registry.len());
            self.registry.push(info);
            // ファイルに先に書かれていた保留中の値を適用します。
            self.apply_pending_for_key(&key);
        }
        Ok(())
    }

    /// 保留中の生値を、レジストリにあるキーへ適用します。
    fn apply_pending_for_key(&mut self, key: &NamespacedID) {
        let Some(&index) = self.registry_index.get(key) else {
            return;
        };
        let info = &self.registry[index];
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
        self.registry_index
            .get(key)
            .map(|&index| &self.registry[index])
    }

    /// ユーザー層読み込み。`core:` キーのメモリ値は層ファイルに無いため
    /// 読み直しで消えないよう保持
    pub fn load_user_layer(&mut self, path: &Path) -> anyhow::Result<()> {
        let fresh = read_layer_file(path, &self.registry)
            .with_context(|| format!("failed to load user settings from {}", path.display()))?;
        let mut user = fresh;
        for (key, value) in std::mem::take(&mut self.user.values) {
            if self.info(&key).is_some_and(|info| info.prebootstraped) {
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
    /// ユーザー上書き設定（`core:media.kind_overrides`）を式→kind ID の列にします。
    pub fn kind_overrides(&self) -> Vec<(String, String)> {
        match self.effective_value(&declared::MEDIA_KIND_OVERRIDES) {
            Some(FieldValue::Map(entries)) => entries
                .into_iter()
                .filter_map(|(expression, value)| match value {
                    FieldValue::String(kind_id) => Some((expression, kind_id)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// 判別同点時の並び順設定（`core:media.kind_order`）を kind ID の列にします。
    pub fn kind_order(&self) -> Vec<String> {
        match self.effective_value(&declared::MEDIA_KIND_ORDER) {
            Some(FieldValue::Array(items)) => items
                .into_iter()
                .filter_map(|item| match item {
                    FieldValue::String(kind_id) => Some(kind_id),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn effective_values(&self) -> HashMap<NamespacedID, FieldValue> {
        resolve_effective(
            &self.registry,
            &[(Layer::User, &self.user), (Layer::Project, &self.project)],
        )
    }

    /// 指定キーの実効値を返します。未宣言のキーは `None` です。
    pub fn effective_value(&self, key: &NamespacedID) -> Option<FieldValue> {
        let info = self.info(key)?;
        let mut value = info.default_value.clone();
        for (layer, values) in [(Layer::User, &self.user), (Layer::Project, &self.project)] {
            if info.scope.allows(layer) {
                if let Some(layer_value) = values.values.get(key) {
                    value = Some(layer_value.clone());
                }
            }
        }
        value
    }

    /// 指定キーの実効値を返します。未宣言・未設定・型違いは `None` です。
    pub fn effective<T: FromFieldValue>(&self, key: &NamespacedID) -> Option<T> {
        self.effective_value(key).and_then(T::from_field_value)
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

    /// 層へ値設定（ファイル＋メモリ更新）。スコープ外・未宣言・型不一致は
    /// エラー。`core:` キーは対象外（`set_memory_value` を使う）
    pub fn set_layer_value(
        &mut self,
        layer: Layer,
        key: &NamespacedID,
        value: FieldValue,
        file: &Path,
    ) -> anyhow::Result<()> {
        let info = self
            .info(key)
            .ok_or_else(|| anyhow::anyhow!("unknown setting key `{key}`"))?;
        if info.prebootstraped {
            anyhow::bail!(
                "setting `{key}` is stored in the prebootstrap file, not in a layer file"
            );
        }
        if !info.scope.allows(layer) {
            anyhow::bail!("setting `{key}` cannot be set in this layer (scope)");
        }
        info.kind.check_value(&value)?;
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
            .info(key)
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
                self.user.values.remove(key);
            }
            Layer::Project => {
                self.project.values.remove(key);
            }
        }
        Ok(())
    }

    /// メモリ上のユーザー層値設定（ファイル書き込みなし）。
    /// PreBootstrapSettings 初期値投入と FFI の `core:` 保存用
    pub fn set_memory_value(
        &mut self,
        key: &NamespacedID,
        value: FieldValue,
    ) -> anyhow::Result<()> {
        let info = self
            .info(key)
            .ok_or_else(|| anyhow::anyhow!("unknown setting key `{key}`"))?;
        info.kind.check_value(&value)?;
        self.user.values.insert(info.key.clone(), value);
        Ok(())
    }

    /// メモリ上のユーザー層値削除（実効値は既定へ）。`core:` リセット用、
    /// prebootstrap 保存は呼び出し側
    pub fn reset_memory_value(&mut self, key: &NamespacedID) -> anyhow::Result<()> {
        if self.info(key).is_none() {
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

impl Default for SettingsStore {
    fn default() -> Self {
        Self::new()
    }
}

pub trait FromFieldValue: Sized {
    fn from_field_value(value: FieldValue) -> Option<Self>;
}

macro_rules! impl_from_field_value {
    ($($ty:ty => $($variant:ident)|+),+ $(,)?) => {$(
        impl FromFieldValue for $ty {
            fn from_field_value(value: FieldValue) -> Option<Self> {
                match value {
                    $(FieldValue::$variant(v))|+ => Some(v),
                    _ => None,
                }
            }
        }
    )+};
}

impl_from_field_value! {
    bool => Bool,
    i64 => Int,
    f64 => Float,
    String => String | Enum,
    Vec<PathBuf> => Path,
    RgbaColor => Color,
    AssetRef => AssetRef,
    Vec<FieldValue> => Array,
    BTreeMap<String, FieldValue> => Map,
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

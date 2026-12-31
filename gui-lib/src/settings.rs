use esotereel_lib::util::result::EsotereelError;
use std::path::PathBuf;

use esotereel_lib::{
    plugin::{
        NamespacedID,
        property::value::{FieldTypeKind, FieldValue},
        settings::declared,
    },
    project::{NewTimelineDefaults, ProjectSettings, Resolution},
    util::result::LockExt,
};

use crate::{error::TypedResult, state::ClientState};

/// C ABI 側が変換に使う設定型の再エクスポートです。
pub use esotereel_lib::plugin::settings::{Layer, ListedSetting, SettingScope};

/// Int/Float kind 宣言の min/max
/// Int/Float 以外／bound 未宣言は `None`。C ABI 構造体への展開は `esotereel_gui_lib_c` 側
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct NumericRange {
    pub min_int: Option<i64>,
    pub max_int: Option<i64>,
    pub min_float: Option<f64>,
    pub max_float: Option<f64>,
}

impl NumericRange {
    pub fn from_kind(kind: &FieldTypeKind) -> Self {
        match kind {
            FieldTypeKind::Int { min, max } => Self {
                min_int: *min,
                max_int: *max,
                ..Self::default()
            },
            FieldTypeKind::Float { min, max, .. } => Self {
                min_float: *min,
                max_float: *max,
                ..Self::default()
            },
            _ => Self::default(),
        }
    }
}

impl ClientState {
    /// 宣言済みキーの、指定層から見た状態一覧を返します。
    pub fn settings_list(&self, layer: Layer) -> Result<Vec<ListedSetting>, EsotereelError> {
        self.sync_project_layer().typed()?;
        let settings = self.settings_arc();
        let settings = settings.read_or_err().typed()?;
        Ok(settings.list_for_layer(layer))
    }

    /// 指定キーの実効値を返します。未宣言・未設定のキーは `None` です。
    pub fn settings_get_value(
        &self,
        key: &NamespacedID,
    ) -> Result<Option<FieldValue>, EsotereelError> {
        self.sync_project_layer().typed()?;
        let settings = self.settings_arc();
        let settings = settings.read_or_err().typed()?;
        Ok(settings.effective_value(key))
    }

    /// 指定層へ値を設定し、層ファイル（prebootstrap キーは
    /// PreBootstrapSettings）へ永続化します。
    pub fn settings_set(
        &self,
        layer: Layer,
        key: &NamespacedID,
        value: FieldValue,
    ) -> Result<(), EsotereelError> {
        self.sync_project_layer().typed()?;
        if self.is_prebootstraped(key).typed()? {
            if layer != Layer::User {
                return Err(EsotereelError::SettingScopeViolation(format!(
                    "setting `{key}` cannot be set in this layer (scope)"
                )));
            }
            // core:log.* は prebootstrap ファイルへ。メモリ上の値は先に更新する。
            // 保存に失敗したらメモリ上の値を戻し、ファイルと乖離させない。
            let previous = {
                let settings = self.settings_arc();
                let settings = settings.read_or_err().typed()?;
                settings.layer_value(Layer::User, key)
            };
            {
                let settings = self.settings_arc();
                let mut settings = settings.write_or_err().typed()?;
                settings.set_memory_value(key, value).typed()?;
            }
            if let Err(error) = self.save_prebootstrap_settings() {
                let settings = self.settings_arc();
                if let Ok(mut settings) = settings.write_or_err() {
                    match previous {
                        Some(value) => {
                            let _ = settings.set_memory_value(key, value);
                        }
                        None => {
                            let _ = settings.reset_memory_value(key);
                        }
                    }
                }
                return Err(error);
            }
        } else {
            let file = self.layer_file(layer).typed()?;
            let settings = self.settings_arc();
            let mut settings = settings.write_or_err().typed()?;
            settings.set_layer_value(layer, key, value, &file).typed()?;
        }
        self.apply_logging_settings();
        Ok(())
    }

    /// 指定層の値をリセットし、永続化します。
    pub fn settings_reset(&self, layer: Layer, key: &NamespacedID) -> Result<(), EsotereelError> {
        self.sync_project_layer().typed()?;
        if self.is_prebootstraped(key).typed()? {
            if layer != Layer::User {
                return Err(EsotereelError::SettingScopeViolation(format!(
                    "setting `{key}` cannot be set in this layer (scope)"
                )));
            }
            // 保存に失敗したらメモリ上の値を戻し、ファイルと乖離させない。
            let previous = {
                let settings = self.settings_arc();
                let settings = settings.read_or_err().typed()?;
                settings.layer_value(Layer::User, key)
            };
            {
                let settings = self.settings_arc();
                let mut settings = settings.write_or_err().typed()?;
                settings.reset_memory_value(key).typed()?;
            }
            if let Err(error) = self.save_prebootstrap_settings() {
                if let Some(value) = previous {
                    let settings = self.settings_arc();
                    if let Ok(mut settings) = settings.write_or_err() {
                        let _ = settings.set_memory_value(key, value);
                    }
                }
                return Err(error);
            }
        } else {
            let file = self.layer_file(layer).typed()?;
            let settings = self.settings_arc();
            let mut settings = settings.write_or_err().typed()?;
            settings.reset_layer_value(layer, key, &file).typed()?;
        }
        self.apply_logging_settings();
        Ok(())
    }

    fn is_prebootstraped(&self, key: &NamespacedID) -> anyhow::Result<bool> {
        let settings = self.settings_arc();
        let settings = settings.read_or_err()?;
        Ok(settings
            .info(key)
            .map(|info| info.prebootstraped)
            .unwrap_or(false))
    }

    /// 新規タイムライン初期値。クライアント設定の実効値を1つにまとめる。
    pub(crate) fn new_timeline_defaults(&self) -> NewTimelineDefaults {
        if let Err(error) = self.sync_project_layer() {
            log::warn!("failed to sync project layer settings: {error:#}");
        }
        let settings = self.settings_arc();
        let Ok(settings) = settings.read_or_err() else {
            return NewTimelineDefaults::default();
        };
        let defaults = NewTimelineDefaults::default();
        NewTimelineDefaults {
            fps: settings.effective(&declared::TIMELINE_FPS).unwrap_or(defaults.fps),
            resolution: Resolution::new(
                u32::try_from(
                    settings
                        .effective(&declared::CLIP_CANVAS_WIDTH)
                        .unwrap_or(i64::from(defaults.resolution.width)),
                )
                .unwrap_or(0),
                u32::try_from(
                    settings
                        .effective(&declared::CLIP_CANVAS_HEIGHT)
                        .unwrap_or(i64::from(defaults.resolution.height)),
                )
                .unwrap_or(0),
            )
            .valid_or(defaults.resolution),
            chunk_ticks: settings
                .effective(&declared::CHUNK_DEFAULT_WIDTH_TICKS)
                .unwrap_or(defaults.chunk_ticks),
        }
    }

    /// クリップ追加時のクライアント設定実効値。
    pub(crate) fn clip_drop_preferences(&self) -> (bool, Vec<(String, String)>, Vec<String>) {
        if let Err(error) = self.sync_project_layer() {
            log::warn!("failed to sync project layer settings: {error:#}");
        }
        let settings = self.settings_arc();
        let Ok(settings) = settings.read_or_err() else {
            return (false, Vec::new(), Vec::new());
        };
        (
            settings.effective(&declared::CLIP_DROP_FIT_TO_SCREEN).unwrap_or(false),
            settings.kind_overrides(),
            settings.kind_order(),
        )
    }

    /// サーバー権威のプロジェクト設定の同期コピー。
    pub fn project_settings(&self) -> Option<ProjectSettings> {
        self.project_settings
            .read_or_err()
            .ok()
            .and_then(|guard| *guard)
    }

    /// 層の設定ファイルのパスを返します。
    fn layer_file(&self, layer: Layer) -> anyhow::Result<PathBuf> {
        match layer {
            Layer::User => Ok(self.dir.client_settings_path()?),
            Layer::Project => {
                let project_id = self
                    .current_project_id
                    .read_or_err()?
                    .clone()
                    .ok_or_else(|| {
                        anyhow::anyhow!(EsotereelError::InvalidInput(
                            "no project is open".to_string()
                        ))
                    })?;
                self.dir.project_settings_path(&project_id)
            }
        }
    }

    /// 現在のプロジェクト識別子に合わせて、クライアント側 project 層を
    /// 読み直します（識別子が変わっていなければ何もしません）。
    pub(crate) fn sync_project_layer(&self) -> anyhow::Result<()> {
        let layer_file = match self.current_project_id.read_or_err()?.clone() {
            Some(project_id) => Some(self.dir.project_settings_path(&project_id)?),
            None => None,
        };
        let settings_arc = self.settings_arc();
        let mut settings = settings_arc.write_or_err()?;
        settings.sync_project_layer(layer_file.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_range_int_with_bounds() {
        let range = NumericRange::from_kind(&FieldTypeKind::Int {
            min: Some(0),
            max: Some(100),
        });
        assert_eq!(range.min_int, Some(0));
        assert_eq!(range.max_int, Some(100));
        assert_eq!(range.min_float, None);
        assert_eq!(range.max_float, None);
    }

    #[test]
    fn numeric_range_int_without_bounds_is_none() {
        let range = NumericRange::from_kind(&FieldTypeKind::Int {
            min: None,
            max: None,
        });
        assert_eq!(range, NumericRange::default());
    }

    #[test]
    fn numeric_range_float_with_bounds() {
        let range = NumericRange::from_kind(&FieldTypeKind::Float {
            min: Some(0.0),
            max: Some(1.0),
            step: 0.01,
        });
        assert_eq!(range.min_int, None);
        assert_eq!(range.max_int, None);
        assert_eq!(range.min_float, Some(0.0));
        assert_eq!(range.max_float, Some(1.0));
    }

    #[test]
    fn numeric_range_non_numeric_kind_is_none() {
        let range = NumericRange::from_kind(&FieldTypeKind::Bool);
        assert_eq!(range, NumericRange::default());
    }
}

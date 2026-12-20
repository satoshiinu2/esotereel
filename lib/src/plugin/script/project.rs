use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

use rhai::{Array, Dynamic, Map};

use crate::{
    plugin::{
        NamespacedID, PluginManifest, PluginPermission,
        property::{PropertyKey, PropertyPath, value::FieldValue},
        script::action::PluginActionContext,
    },
    project::{
        clip::{ClipBindingValue, ShaderStackEntry},
        command::{ClipMoveCtx, ClipResizeCtx, ClipSplitCtx, CommandRequest},
        ids::TimelineId,
    },
    requests::Request,
    util::{result::MutexExt, rhai_type::dynamic_to_field_value},
};

/// プラグインスクリプトからプロジェクトへの書き込みリクエストを発行する
/// ためのコンテキスト。`ctx.project` で渡される。
///
/// 書き込みそのものは行わない。ホストが回収した `Request` をサーバーへ
/// 送り、サーバー側でコマンド実行と履歴記録を行う。読み取りは
/// `ctx.get_property` など直接の API を使う。
#[derive(Clone)]
pub struct PluginProjectContext {
    timeline_id: TimelineId,
    packets: Arc<Mutex<Vec<Request>>>,
    plugin_id: String,
    allow_cross_plugin: bool,
}

impl PluginProjectContext {
    pub(crate) fn new(
        timeline_id: TimelineId,
        packets: Arc<Mutex<Vec<Request>>>,
        plugin_id: String,
        allow_cross_plugin: bool,
    ) -> Self {
        Self {
            timeline_id,
            packets,
            plugin_id,
            allow_cross_plugin,
        }
    }

    fn push(&self, request: Request) -> Result<(), Box<rhai::EvalAltResult>> {
        match self.packets.lock_or_err() {
            Ok(mut guard) => {
                guard.push(request);
                Ok(())
            }
            Err(_) => Err("packets lock poisoned".into()),
        }
    }

    fn timeline_id_from(&self, timeline_id: i64) -> Result<TimelineId, Box<rhai::EvalAltResult>> {
        TimelineId::try_from(timeline_id)
            .map_err(|_| Box::<rhai::EvalAltResult>::from("timeline_id must not be negative"))
    }

    /// 対象タイムラインの Undo リクエストを発行します。
    pub fn request_undo(&self) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::Undo {
            timeline_id: self.timeline_id,
        })
    }

    /// タイムライン ID を明示して Undo リクエストを発行します。
    pub fn request_undo_on(
        &self,
        timeline_id: i64,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let timeline_id = self.timeline_id_from(timeline_id)?;
        self.push(Request::Undo { timeline_id })
    }

    /// 対象タイムラインの Redo リクエストを発行します。
    pub fn request_redo(&self) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::Redo {
            timeline_id: self.timeline_id,
        })
    }

    /// タイムライン ID を明示して Redo リクエストを発行します。
    pub fn request_redo_on(
        &self,
        timeline_id: i64,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let timeline_id = self.timeline_id_from(timeline_id)?;
        self.push(Request::Redo { timeline_id })
    }

    /// クリッププロパティの値を設定するリクエストを発行します。
    ///
    /// 値の正規化規則は旧 `ctx.set_property` と同じです。クリップの
    /// 存在やスキーマの検証はサーバー側のコマンド実行で行うため、ここでは
    /// パスの構文と `cross_plugin` の所有者チェックだけを行います。
    pub fn request_set_clip_property_value(
        &self,
        clip_id: u64,
        path: &str,
        value: Dynamic,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let prop_path = PropertyPath::parse(path).map_err(|e| {
            Box::<rhai::EvalAltResult>::from(format!("invalid property path `{path}`: {e}"))
        })?;

        let owner_plugin = prop_path.root().owner().plugin_id();
        if owner_plugin != self.plugin_id && !self.allow_cross_plugin {
            return Err(Box::<rhai::EvalAltResult>::from(format!(
                "permission denied: writing properties of plugin `{owner_plugin}` requires the `cross_plugin` permission"
            )));
        }

        let normalized = dynamic_to_field_value(value).map_err(|e| {
            Box::<rhai::EvalAltResult>::from(format!("value normalization failed: {e}"))
        })?;

        self.push_command(CommandRequest::SetClipPropertyValue {
            clip_id,
            key: prop_path,
            value: ClipBindingValue::Static(normalized),
        })
    }

    /// 複数クリップの移動リクエストを発行します。
    ///
    /// 各要素は `#{clip_id, base_position, base_duration, new_position,
    /// new_duration, new_layer_id}` のマップです。`base_*` はクライアント
    /// が認識している現在値で、サーバー側のステールネス検出に使います。
    pub fn request_clips_move(&self, clips: Array) -> Result<(), Box<rhai::EvalAltResult>> {
        let mut entries = Vec::with_capacity(clips.len());
        for clip in clips {
            let map = clip
                .try_cast::<Map>()
                .ok_or_else(|| Box::<rhai::EvalAltResult>::from("each clip must be a map"))?;
            entries.push(ClipMoveCtx {
                clip_id: map_u64(&map, "clip_id")?,
                base_position: map_i64(&map, "base_position")?,
                base_duration: map_i64(&map, "base_duration")?,
                new_position: map_i64(&map, "new_position")?,
                new_duration: map_i64(&map, "new_duration")?,
                new_layer_id: map_u64(&map, "new_layer_id")?,
            });
        }
        self.push_command(CommandRequest::ClipsMove { clips: entries })
    }

    /// 複数クリップのリサイズリクエストを発行します。
    ///
    /// 各要素は `#{clip_id, left_edge, base_position, base_duration,
    /// new_position, new_duration}` のマップです。
    pub fn request_clips_resize(&self, clips: Array) -> Result<(), Box<rhai::EvalAltResult>> {
        let mut entries = Vec::with_capacity(clips.len());
        for clip in clips {
            let map = clip
                .try_cast::<Map>()
                .ok_or_else(|| Box::<rhai::EvalAltResult>::from("each clip must be a map"))?;
            entries.push(ClipResizeCtx {
                clip_id: map_u64(&map, "clip_id")?,
                left_edge: map_bool(&map, "left_edge")?,
                base_position: map_i64(&map, "base_position")?,
                base_duration: map_i64(&map, "base_duration")?,
                new_position: map_i64(&map, "new_position")?,
                new_duration: map_i64(&map, "new_duration")?,
            });
        }
        self.push_command(CommandRequest::ClipsResize { clips: entries })
    }

    /// 複数クリップの分割リクエストを発行します。
    ///
    /// 各要素は `#{clip_id, base_position, base_duration,
    /// split_position}` のマップです。`split_position` は分割位置
    /// （絶対ティック）で、クリップの内側でなければサーバー側で
    /// 拒否されます。
    pub fn request_clips_split(&self, clips: Array) -> Result<(), Box<rhai::EvalAltResult>> {
        let mut entries = Vec::with_capacity(clips.len());
        for clip in clips {
            let map = clip
                .try_cast::<Map>()
                .ok_or_else(|| Box::<rhai::EvalAltResult>::from("each clip must be a map"))?;
            entries.push(ClipSplitCtx {
                clip_id: map_u64(&map, "clip_id")?,
                base_position: map_i64(&map, "base_position")?,
                base_duration: map_i64(&map, "base_duration")?,
                split_position: map_i64(&map, "split_position")?,
            });
        }
        self.push_command(CommandRequest::ClipsSplit { clips: entries })
    }

    /// 新しいクリップの追加リクエストを発行します。
    ///
    /// `properties` はプロパティキー（`"std:media#media"` 形式）から値への
    /// マップです。`drop_source_path` は unit（なし）か文字列です。
    /// 各プロパティキーは所有者のチェックを受け、他プラグインのプロパティを
    /// 初期値に入れるには `cross_plugin` 権限が必要です。
    /// クリップ種別やレイヤーの存在はサーバー側で検証します。
    pub fn request_add_clip(
        &self,
        layer_id: i64,
        position: i64,
        duration: i64,
        kind_id: &str,
        properties: Map,
        drop_source_path: Dynamic,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let layer_id = u64_from(layer_id, "layer_id")?;
        let kind_id = NamespacedID::parse(kind_id).map_err(|e| {
            Box::<rhai::EvalAltResult>::from(format!("invalid kind_id `{kind_id}`: {e}"))
        })?;
        let mut props = HashMap::new();
        for (key, value) in properties {
            let key = PropertyKey::parse(&key).map_err(|e| {
                Box::<rhai::EvalAltResult>::from(format!("invalid property key `{key}`: {e}"))
            })?;
            let owner_plugin = key.owner().plugin_id();
            if owner_plugin != self.plugin_id && !self.allow_cross_plugin {
                return Err(Box::<rhai::EvalAltResult>::from(format!(
                    "permission denied: writing properties of plugin `{owner_plugin}` requires the `cross_plugin` permission"
                )));
            }
            let value = dynamic_to_field_value(value).map_err(|e| {
                Box::<rhai::EvalAltResult>::from(format!("value normalization failed: {e}"))
            })?;
            props.insert(key, ClipBindingValue::Static(value));
        }
        let drop_source_path = opt_string(&drop_source_path, "drop_source_path")?;
        self.push_command(CommandRequest::AddClip {
            layer_id,
            position,
            duration,
            kind_id,
            properties: props,
            shader_stack: Vec::new(),
            drop_source_path,
        })
    }

    /// 新しいレイヤーの追加リクエストを発行します。
    ///
    /// `parent_folder_id` と `insert_index` は unit（なし）か整数です。
    pub fn request_add_layer(
        &self,
        parent_folder_id: Dynamic,
        insert_index: Dynamic,
        name: &str,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push_command(CommandRequest::AddLayer {
            parent_folder_id: opt_u64(&parent_folder_id, "parent_folder_id")?,
            insert_index: opt_usize(&insert_index, "insert_index")?,
            name: name.to_owned(),
        })
    }

    /// 新しいフォルダーの追加リクエストを発行します。
    ///
    /// 引数は `request_add_layer` と同じです。
    pub fn request_add_folder(
        &self,
        parent_folder_id: Dynamic,
        insert_index: Dynamic,
        name: &str,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push_command(CommandRequest::AddFolder {
            parent_folder_id: opt_u64(&parent_folder_id, "parent_folder_id")?,
            insert_index: opt_usize(&insert_index, "insert_index")?,
            name: name.to_owned(),
        })
    }

    /// シェーダスタックエントリの固有プロパティの値を設定するリクエストを
    /// 発行します。`key` はシェーダ定義側で宣言されたローカルキーです。
    pub fn request_set_shader_stack_property_value(
        &self,
        clip_id: u64,
        stack_index: i64,
        key: &str,
        value: Dynamic,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let stack_index = u32_from(stack_index, "stack_index")?;
        let value = dynamic_to_field_value(value).map_err(|e| {
            Box::<rhai::EvalAltResult>::from(format!("value normalization failed: {e}"))
        })?;
        self.push_command(CommandRequest::SetShaderStackPropertyValue {
            clip_id,
            stack_index,
            key: key.to_owned(),
            value,
        })
    }

    /// クリップのシェーダスタックを丸ごと差し替えるリクエストを発行します。
    ///
    /// 各要素は `#{shader_id, properties}` のマップです。`properties` は
    /// 省略でき、その場合は空になります。
    pub fn request_set_clip_shader_stack(
        &self,
        clip_id: u64,
        stack: Array,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let mut entries = Vec::with_capacity(stack.len());
        for entry in stack {
            let map = entry
                .try_cast::<Map>()
                .ok_or_else(|| Box::<rhai::EvalAltResult>::from("each stack entry must be a map"))?;
            let shader_id = map_string(&map, "shader_id")?;
            let shader_id = NamespacedID::parse(&shader_id).map_err(|e| {
                Box::<rhai::EvalAltResult>::from(format!("invalid shader_id `{shader_id}`: {e}"))
            })?;
            let mut properties = HashMap::new();
            if let Some(props) = map.get("properties") {
                let props = props.clone().try_cast::<Map>().ok_or_else(|| {
                    Box::<rhai::EvalAltResult>::from("`properties` must be a map")
                })?;
                for (key, value) in props {
                    let value = dynamic_to_field_value(value).map_err(|e| {
                        Box::<rhai::EvalAltResult>::from(format!("value normalization failed: {e}"))
                    })?;
                    properties.insert(key.to_string(), value);
                }
            }
            entries.push(ShaderStackEntry {
                shader_id,
                properties,
            });
        }
        self.push_command(CommandRequest::SetClipShaderStack {
            clip_id,
            stack: entries,
        })
    }

    /// タイムラインの解像度を設定するリクエストを発行します。
    ///
    /// 幅・高さは両方とも 0 より大きい必要があります。
    pub fn request_set_timeline_resolution(
        &self,
        width: i64,
        height: i64,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let width = u32_from(width, "width")?;
        let height = u32_from(height, "height")?;
        if width == 0 || height == 0 {
            return Err(Box::<rhai::EvalAltResult>::from(
                "width and height must both be greater than 0",
            ));
        }
        self.push_command(CommandRequest::SetTimelineResolution { width, height })
    }

    /// `CommandRequest` を1件だけ含む `Request::Command` を積みます。
    fn push_command(&self, command: CommandRequest) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::Command {
            commands: VecDeque::from([(self.timeline_id, command)]),
        })
    }
}

fn map_field<'a>(map: &'a Map, key: &str) -> Result<&'a Dynamic, Box<rhai::EvalAltResult>> {
    map.get(key)
        .ok_or_else(|| Box::<rhai::EvalAltResult>::from(format!("missing field `{key}`")))
}

fn map_i64(map: &Map, key: &str) -> Result<i64, Box<rhai::EvalAltResult>> {
    let value = map_field(map, key)?;
    value
        .clone()
        .try_cast::<i64>()
        .ok_or_else(|| Box::<rhai::EvalAltResult>::from(format!("field `{key}` must be an integer")))
}

fn map_u64(map: &Map, key: &str) -> Result<u64, Box<rhai::EvalAltResult>> {
    let value = map_i64(map, key)?;
    u64::try_from(value)
        .map_err(|_| Box::<rhai::EvalAltResult>::from(format!("field `{key}` must not be negative")))
}

fn map_bool(map: &Map, key: &str) -> Result<bool, Box<rhai::EvalAltResult>> {
    let value = map_field(map, key)?;
    value
        .clone()
        .try_cast::<bool>()
        .ok_or_else(|| Box::<rhai::EvalAltResult>::from(format!("field `{key}` must be a boolean")))
}

fn map_string(map: &Map, key: &str) -> Result<String, Box<rhai::EvalAltResult>> {
    let value = map_field(map, key)?;
    value
        .clone()
        .try_cast::<String>()
        .ok_or_else(|| Box::<rhai::EvalAltResult>::from(format!("field `{key}` must be a string")))
}

fn u32_from(value: i64, field: &str) -> Result<u32, Box<rhai::EvalAltResult>> {
    u32::try_from(value)
        .map_err(|_| Box::<rhai::EvalAltResult>::from(format!("`{field}` must be between 0 and {}", u32::MAX)))
}

fn u64_from(value: i64, field: &str) -> Result<u64, Box<rhai::EvalAltResult>> {
    u64::try_from(value)
        .map_err(|_| Box::<rhai::EvalAltResult>::from(format!("`{field}` must not be negative")))
}

fn opt_u64(value: &Dynamic, field: &str) -> Result<Option<u64>, Box<rhai::EvalAltResult>> {
    if value.is_unit() {
        return Ok(None);
    }
    let value = value
        .clone()
        .try_cast::<i64>()
        .ok_or_else(|| Box::<rhai::EvalAltResult>::from(format!("`{field}` must be an integer or unit")))?;
    Ok(Some(u64_from(value, field)?))
}

fn opt_usize(value: &Dynamic, field: &str) -> Result<Option<usize>, Box<rhai::EvalAltResult>> {
    let value = opt_u64(value, field)?;
    value
        .map(|v| {
            usize::try_from(v).map_err(|_| {
                Box::<rhai::EvalAltResult>::from(format!("`{field}` is too large"))
            })
        })
        .transpose()
}

fn opt_string(value: &Dynamic, field: &str) -> Result<Option<String>, Box<rhai::EvalAltResult>> {
    if value.is_unit() {
        return Ok(None);
    }
    value
        .clone()
        .try_cast::<String>()
        .map(Some)
        .ok_or_else(|| Box::<rhai::EvalAltResult>::from(format!("`{field}` must be a string or unit")))
}

/// `ctx.project` のゲッターと `request_*` をエンジンへ登録する。
///
/// `ctx.project` 自体と読み取り API は常時登録する。`request_undo` /
/// `request_redo` は `history` 権限がある場合だけ、プロパティ書き込み系は
/// `property_write` 権限がある場合だけ、構造変更系（移動・リサイズ・分割・
/// 追加・解像度）は `edit` 権限がある場合だけ登録する。
pub fn register_project_api(engine: &mut rhai::Engine, manifest: &PluginManifest) {
    engine.register_type_with_name::<PluginProjectContext>("ProjectContext");
    engine.register_get(
        "project",
        |ctx: &mut PluginActionContext| ctx.project(),
    );

    if manifest.has_permission(PluginPermission::History) {
        engine.register_fn(
            "request_undo",
            |project: &mut PluginProjectContext| project.request_undo(),
        );
        engine.register_fn(
            "request_undo",
            |project: &mut PluginProjectContext, timeline_id: i64| {
                project.request_undo_on(timeline_id)
            },
        );
        engine.register_fn(
            "request_redo",
            |project: &mut PluginProjectContext| project.request_redo(),
        );
        engine.register_fn(
            "request_redo",
            |project: &mut PluginProjectContext, timeline_id: i64| {
                project.request_redo_on(timeline_id)
            },
        );
    }

    if manifest.has_permission(PluginPermission::PropertyWrite) {
        engine.register_fn(
            "request_set_clip_property_value",
            |project: &mut PluginProjectContext,
             clip_id: u64,
             path: &str,
             value: Dynamic| {
                project.request_set_clip_property_value(clip_id, path, value)
            },
        );
        engine.register_fn(
            "request_set_shader_stack_property_value",
            |project: &mut PluginProjectContext,
             clip_id: u64,
             stack_index: i64,
             key: &str,
             value: Dynamic| {
                project.request_set_shader_stack_property_value(clip_id, stack_index, key, value)
            },
        );
        engine.register_fn(
            "request_set_clip_shader_stack",
            |project: &mut PluginProjectContext, clip_id: u64, stack: Array| {
                project.request_set_clip_shader_stack(clip_id, stack)
            },
        );
    }

    // 構造変更（移動・リサイズ・分割・追加・解像度）は `edit` 権限がある
    // 場合だけ登録する。サーバー側のコマンド実行と履歴記録を通るとは
    // いえ、プロジェクトの形を変える操作なので無宣言では使えない。
    if manifest.has_permission(PluginPermission::Edit) {
        engine.register_fn(
            "request_clips_move",
            |project: &mut PluginProjectContext, clips: Array| project.request_clips_move(clips),
        );
        engine.register_fn(
            "request_clips_resize",
            |project: &mut PluginProjectContext, clips: Array| project.request_clips_resize(clips),
        );
        engine.register_fn(
            "request_clips_split",
            |project: &mut PluginProjectContext, clips: Array| project.request_clips_split(clips),
        );
        engine.register_fn(
            "request_add_clip",
            |project: &mut PluginProjectContext,
             layer_id: i64,
             position: i64,
             duration: i64,
             kind_id: &str,
             properties: Map,
             drop_source_path: Dynamic| {
                project.request_add_clip(
                    layer_id,
                    position,
                    duration,
                    kind_id,
                    properties,
                    drop_source_path,
                )
            },
        );
        engine.register_fn(
            "request_add_layer",
            |project: &mut PluginProjectContext,
             parent_folder_id: Dynamic,
             insert_index: Dynamic,
             name: &str| {
                project.request_add_layer(parent_folder_id, insert_index, name)
            },
        );
        engine.register_fn(
            "request_add_folder",
            |project: &mut PluginProjectContext,
             parent_folder_id: Dynamic,
             insert_index: Dynamic,
             name: &str| {
                project.request_add_folder(parent_folder_id, insert_index, name)
            },
        );
        engine.register_fn(
            "request_set_timeline_resolution",
            |project: &mut PluginProjectContext, width: i64, height: i64| {
                project.request_set_timeline_resolution(width, height)
            },
        );
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/script/project_tests.rs"]
mod tests;

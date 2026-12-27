use std::sync::{Arc, Mutex, RwLock};

use crate::{
    panel::{PanelOperation, PanelRequest},
    plugin::{NamespacedID, property::PropertyPath},
    project::{
        Project,
        ids::{AssetRef, TimelineId},
    },
    requests::Request,
    util::result::{EsotereelError, LockExt, MutexExt},
};

/// アクション実行時の文脈です。右クリック・キー・ツールバーの
/// どの経路でも同じ形で渡します。
#[derive(Debug, Clone, Default)]
pub struct ActionInvocation {
    pub timeline_id: TimelineId,
    /// 右クリック位置または再生位置（tick）。
    pub tick: Option<i64>,
    /// 対象クリップ（選択中、または右クリックしたもの）。
    pub clip_ids: Vec<u64>,
    /// 対象レイヤー。
    pub layer_id: Option<u64>,
    /// レイヤー/フォルダー追加先の親フォルダー。
    pub parent_folder_id: Option<u64>,
    /// レイヤー/フォルダーの挿入位置。
    pub insert_index: Option<u64>,
    /// GUI が入力を受け付けた名前（レイヤー追加等）。無ければ None。
    pub name: Option<String>,
    /// アセットパネルで対象になったアセット。スクリプトへは直接渡さず、
    /// `ctx.assets` の操作対象として使います。
    pub asset_id: Option<AssetRef>,
    /// アセットパネルで対象になったフォルダー（プロジェクト相対。
    /// 空文字列はルート）。
    pub asset_folder: Option<String>,
    /// GUI が選択を受け付けたファイルパス（relink 等）。
    pub path: Option<String>,
    /// GUI が選択を受け付けた移動先フォルダー（フォルダー移動等）。
    pub dest_folder: Option<String>,
    /// テンプレート保存で素材を含めるかどうか（GUI が選択）。
    pub include_assets: Option<bool>,
    /// 呼び出し経路。`toolbar` / `context_menu` / `keybinding` /
    /// `menu` / `drop` / `script`（`ctx.actions` 経由）。スクリプトからは
    /// `ctx.trigger` で読めます。未設定は空文字列です。
    pub trigger: String,
}

/// スクリプトがホスト（GUI）へ依頼する効果です。実行後に GUI が適用します。
#[derive(Debug, Clone, PartialEq)]
pub enum HostEffect {
    ZoomBy(f64),
    TogglePlayback,
    OpenPanel(NamespacedID),
    /// ファイル選択ダイアログを開き、選んだ素材をクリップとして追加します。
    /// 判別とアセット登録は素材あり追加経路（ドロップと同じ）に乗ります。
    AddClipFromFile {
        layer_id: u64,
        position: i64,
    },
    /// アセットパネルの表示移動（戻る・進む・上へ・表示切替）。
    /// 履歴は GUI ローカル状態なので、適用は GUI 側で行います。
    AssetPanelNav(AssetNavKind),
    /// GUI ローカルのホストコマンド（プロジェクトを開く、設定を開く、
    /// レイアウト リセット、新規ウィンドウ等）。型付き enum で運び、
    /// 未知の名前はスクリプト実行時にエラーになります。
    /// パネル操作は [`HostEffect::Panel`] を使います。
    HostCommand(HostCommand),
    /// 組み込みパネルの開く／閉じる／トグル要求（型付き）。
    Panel(PanelRequest),
}

/// GUI ローカルのホストコマンド種別です。スクリプトからは
/// `ctx.host_command("open_project")` の名前で指定し、境界で
/// この enum へ変換されます（未知の名前はエラー）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostCommand {
    OpenProject,
    SaveProject,
    SaveProjectAs,
    AutosaveRecovery,
    OpenSettings,
    ResetWindowLayout,
    NewWindow,
    About,
}

impl HostCommand {
    pub fn as_str(self) -> &'static str {
        match self {
            HostCommand::OpenProject => "open_project",
            HostCommand::SaveProject => "save_project",
            HostCommand::SaveProjectAs => "save_project_as",
            HostCommand::AutosaveRecovery => "autosave_recovery",
            HostCommand::OpenSettings => "open_settings",
            HostCommand::ResetWindowLayout => "reset_window_layout",
            HostCommand::NewWindow => "new_window",
            HostCommand::About => "about",
        }
    }
}

impl std::str::FromStr for HostCommand {
    type Err = EsotereelError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "open_project" => Ok(HostCommand::OpenProject),
            "save_project" => Ok(HostCommand::SaveProject),
            "save_project_as" => Ok(HostCommand::SaveProjectAs),
            "autosave_recovery" => Ok(HostCommand::AutosaveRecovery),
            "open_settings" => Ok(HostCommand::OpenSettings),
            "reset_window_layout" => Ok(HostCommand::ResetWindowLayout),
            "new_window" => Ok(HostCommand::NewWindow),
            "about" => Ok(HostCommand::About),
            other => Err(EsotereelError::InvalidInput(format!(
                "unknown host command `{other}`"
            ))),
        }
    }
}

/// アセットパネルの表示移動の種別です。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetNavKind {
    Back,
    Forward,
    Up,
    ToggleView,
}

impl AssetNavKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AssetNavKind::Back => "back",
            AssetNavKind::Forward => "forward",
            AssetNavKind::Up => "up",
            AssetNavKind::ToggleView => "toggle_view",
        }
    }

    pub fn parse(text: &str) -> anyhow::Result<Self> {
        match text {
            "back" => Ok(AssetNavKind::Back),
            "forward" => Ok(AssetNavKind::Forward),
            "up" => Ok(AssetNavKind::Up),
            "toggle_view" => Ok(AssetNavKind::ToggleView),
            other => anyhow::bail!(
                "unknown asset navigation `{other}`: expected back, forward, up or toggle_view"
            ),
        }
    }
}

/// `ctx.actions(id)` の呼び出し先です。実体は gui-lib のアクション
/// 実行器で、権限チェックと再帰深度の管理を含みます。
pub trait ActionInvoker: Send + Sync {
    fn invoke(
        &self,
        action_id: &str,
        ctx: &PluginActionContext,
    ) -> Result<rhai::Dynamic, Box<rhai::EvalAltResult>>;
}

/// `ctx.actions` の再帰深度上限です。
pub const MAX_ACTION_DEPTH: usize = 16;

use super::{assets::PluginAssetContext, project::PluginProjectContext};

/// プラグインスクリプトからアクションを呼び出すためのコンテキスト
pub struct PluginActionContext {
    project: Arc<RwLock<Option<Project>>>,
    pub timeline_id: TimelineId,
    invocation: ActionInvocation,
    packets: Arc<Mutex<Vec<Request>>>,
    effects: Arc<Mutex<Vec<HostEffect>>>,
    invoker: Option<Arc<dyn ActionInvoker>>,
    depth: usize,
    /// スクリプトを実行しているプラグインの ID（権限チェック用）。
    plugin_id: String,
    /// `cross_plugin` 権限の有無。他プラグイン所有のプロパティへの
    /// 書き込みを許可するか。
    allow_cross_plugin: bool,
    /// `property_read` 権限の有無。他プラグイン所有のプロパティの
    /// 読み取りを許可するか。
    allow_property_read: bool,
}

impl Clone for PluginActionContext {
    fn clone(&self) -> Self {
        Self {
            project: Arc::clone(&self.project),
            timeline_id: self.timeline_id,
            invocation: self.invocation.clone(),
            packets: Arc::clone(&self.packets),
            effects: Arc::clone(&self.effects),
            invoker: self.invoker.clone(),
            depth: self.depth,
            plugin_id: self.plugin_id.clone(),
            allow_cross_plugin: self.allow_cross_plugin,
            allow_property_read: self.allow_property_read,
        }
    }
}

impl PluginActionContext {
    pub fn new(
        project: Arc<RwLock<Option<Project>>>,
        timeline_id: TimelineId,
        plugin_id: String,
        allow_cross_plugin: bool,
        allow_property_read: bool,
    ) -> Self {
        Self {
            project,
            timeline_id,
            invocation: ActionInvocation {
                timeline_id,
                ..ActionInvocation::default()
            },
            packets: Arc::new(Mutex::new(Vec::new())),
            effects: Arc::new(Mutex::new(Vec::new())),
            invoker: None,
            depth: 0,
            plugin_id,
            allow_cross_plugin,
            allow_property_read,
        }
    }

    pub fn with_invocation(mut self, invocation: ActionInvocation) -> Self {
        self.timeline_id = invocation.timeline_id;
        self.invocation = invocation;
        self
    }

    pub fn with_trigger(mut self, trigger: &str) -> Self {
        self.invocation.trigger = trigger.to_string();
        self
    }

    pub fn with_invoker(mut self, invoker: Arc<dyn ActionInvoker>) -> Self {
        self.invoker = Some(invoker);
        self
    }

    pub fn invocation(&self) -> &ActionInvocation {
        &self.invocation
    }

    /// エントリ関数の第2引数 `arg` です。`arg.clip` のように読めます。
    ///
    /// 語彙は clip（対象クリップ ID）/ clips（対象クリップ ID の配列）/
    /// layer（レイヤー ID）/ asset（アセット参照、型のまま）/ folder
    /// （アセットフォルダーのプロジェクト相対パス）/ time（tick）です。
    /// 渡されなかった引数は unit になり、アクセスしても落ちません。
    /// キーバインド経由では全引数が unit です（選択状態から補完しません。
    /// 経路の判別は `ctx.trigger` で行います）。
    pub fn action_arg(&self) -> rhai::Dynamic {
        let mut map = rhai::Map::new();
        let empty = self.invocation.trigger == "keybinding";
        let invocation = &self.invocation;
        let clip = if empty {
            rhai::Dynamic::UNIT
        } else {
            invocation
                .clip_ids
                .first()
                .map(|id| rhai::Dynamic::from(*id as i64))
                .unwrap_or(rhai::Dynamic::UNIT)
        };
        map.insert("clip".into(), clip);
        let clips = if empty {
            rhai::Dynamic::UNIT
        } else {
            rhai::Dynamic::from_array(
                invocation
                    .clip_ids
                    .iter()
                    .map(|id| rhai::Dynamic::from(*id as i64))
                    .collect(),
            )
        };
        map.insert("clips".into(), clips);
        let layer = if empty {
            rhai::Dynamic::UNIT
        } else {
            invocation
                .layer_id
                .map(|id| rhai::Dynamic::from(id as i64))
                .unwrap_or(rhai::Dynamic::UNIT)
        };
        map.insert("layer".into(), layer);
        let asset = if empty {
            rhai::Dynamic::UNIT
        } else {
            invocation
                .asset_id
                .map(rhai::Dynamic::from)
                .unwrap_or(rhai::Dynamic::UNIT)
        };
        map.insert("asset".into(), asset);
        let folder = if empty {
            rhai::Dynamic::UNIT
        } else {
            invocation
                .asset_folder
                .clone()
                .map(rhai::Dynamic::from)
                .unwrap_or(rhai::Dynamic::UNIT)
        };
        map.insert("folder".into(), folder);
        let time = if empty {
            rhai::Dynamic::UNIT
        } else {
            invocation
                .tick
                .map(rhai::Dynamic::from)
                .unwrap_or(rhai::Dynamic::UNIT)
        };
        map.insert("time".into(), time);
        rhai::Dynamic::from_map(map)
    }

    pub fn depth(&self) -> usize {
        self.depth
    }

    /// `ctx.actions(id)` 用に、深度を1つ進めた子コンテキストを作ります。
    /// パケットとホスト効果の回収先は親と共有します。
    pub fn child_for_action(
        &self,
        plugin_id: String,
        allow_cross_plugin: bool,
        allow_property_read: bool,
    ) -> Self {
        Self {
            project: Arc::clone(&self.project),
            timeline_id: self.timeline_id,
            invocation: self.invocation.clone(),
            packets: Arc::clone(&self.packets),
            effects: Arc::clone(&self.effects),
            invoker: self.invoker.clone(),
            depth: self.depth + 1,
            plugin_id,
            allow_cross_plugin,
            allow_property_read,
        }
    }

    /// 積まれたホスト効果を回収します。effects ロックが poison した
    /// 場合は、panic で中途半端な状態の効果を適用しないよう
    /// fail-closed でエラーを返します（`LockExt` の回復方針は
    /// ここでは使いません。push 側も同じくエラーです）。
    pub fn take_effects(&self) -> Result<Vec<HostEffect>, EsotereelError> {
        match self.effects.lock() {
            Ok(mut guard) => Ok(std::mem::take(&mut *guard)),
            Err(_) => Err(EsotereelError::LockPoisoned("effects".to_string())),
        }
    }

    /// open_panel アクションの実行としてパネル表示効果を積みます。
    pub fn push_open_panel(&self, panel: NamespacedID) {
        if let Err(error) = self.push_effect(HostEffect::OpenPanel(panel)) {
            log::warn!("failed to queue open-panel effect: {error}");
        }
    }

    fn push_effect(&self, effect: HostEffect) -> Result<(), Box<rhai::EvalAltResult>> {
        // take_effects と同じく poison 時は fail-closed。
        match self.effects.lock() {
            Ok(mut guard) => {
                guard.push(effect);
                Ok(())
            }
            Err(_) => Err("effects lock poisoned".into()),
        }
    }

    /// 対象クリップの配置一覧を返します（分割の base 取得等）。
    pub fn invocation_clips(&self) -> Result<rhai::Array, Box<rhai::EvalAltResult>> {
        let project_guard = self
            .project
            .read_or_err()
            .map_err(|_| Box::<rhai::EvalAltResult>::from("project lock poisoned"))?;
        let project = project_guard
            .as_ref()
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from("project not found"))?;
        let timeline = project
            .timeline_ref(self.timeline_id)
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from("timeline not found"))?;
        let mut out = rhai::Array::new();
        for clip_id in &self.invocation.clip_ids {
            let Some(placement) = timeline.get_placement(*clip_id) else {
                continue;
            };
            let mut map = rhai::Map::new();
            map.insert("clip_id".into(), rhai::Dynamic::from(*clip_id as i64));
            map.insert("position".into(), rhai::Dynamic::from(placement.position));
            map.insert("duration".into(), rhai::Dynamic::from(placement.duration));
            map.insert(
                "layer_id".into(),
                rhai::Dynamic::from(placement.layer_id as i64),
            );
            out.push(rhai::Dynamic::from_map(map));
        }
        Ok(out)
    }

    /// 書き込みリクエスト発行用のサブコンテキストを返します。
    ///
    /// 共有のパケットベクタを使うため、ここで発行したリクエストは
    /// `take_packets` で回収されます。
    pub fn project(&self) -> PluginProjectContext {
        PluginProjectContext::new(
            self.timeline_id,
            Arc::clone(&self.packets),
            self.plugin_id.clone(),
            self.allow_cross_plugin,
        )
    }

    /// アセット操作リクエスト発行用のサブコンテキストを返します。
    /// 対象アセット・フォルダーは実行文脈から引き継ぎます。
    pub fn assets(&self) -> PluginAssetContext {
        PluginAssetContext::new(
            Arc::clone(&self.packets),
            self.timeline_id,
            self.invocation.clip_ids.clone(),
            self.invocation.asset_id,
            self.invocation.asset_folder.clone(),
        )
    }

    pub fn take_packets(&self) -> Vec<Request> {
        match self.packets.lock_or_err() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(_) => {
                log::warn!("packets lock poisoned");
                Vec::new()
            }
        }
    }

    /// クリップのプロパティをパス指定で取得します。
    ///
    /// Rhai スクリプトから `get_property(clip_id, "std:media#media/source_offset")` のように
    /// 呼び出し、`set_property` が受け付けるのと同じ表現の値を返します。
    /// パスが指す値が存在しない場合は unit を返します。
    ///
    /// 自プラグインが所有するプロパティの読み取りは無条件に許可し、
    /// 他プラグインが所有するプロパティは `property_read` 権限がなければ拒否します。
    pub fn get_clip_property(
        &self,
        clip_id: u64,
        path: &str,
    ) -> Result<rhai::Dynamic, Box<rhai::EvalAltResult>> {
        let prop_path = PropertyPath::parse(path).map_err(|e| {
            Box::<rhai::EvalAltResult>::from(format!("invalid property path `{path}`: {e}"))
        })?;

        let owner_plugin = prop_path.root().owner().plugin_id();
        if owner_plugin != self.plugin_id && !self.allow_property_read {
            return Err(Box::<rhai::EvalAltResult>::from(format!(
                "permission denied: reading properties of plugin `{owner_plugin}` requires the `property_read` permission"
            )));
        }

        let project_guard = self
            .project
            .read_or_err()
            .map_err(|_| Box::<rhai::EvalAltResult>::from("project lock poisoned"))?;
        let project = project_guard
            .as_ref()
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from("project not found"))?;

        let timeline = project
            .timeline_ref(self.timeline_id)
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from("timeline not found"))?;

        let clip = timeline
            .get_clip(clip_id)
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from(format!("clip {clip_id} not found")))?;

        Ok(clip
            .get_property_path(&prop_path)
            .map_or(rhai::Dynamic::UNIT, |v| v.to_dynamic()))
    }
}

/// ActionContext 型と読み取り API（`ctx.get_property`）を登録する。
///
/// 読み取りは直接行い、書き込みは `ctx.project.request_*` 経由で行う。
/// `get_property` は自プラグインの読み取りに権限が要らないため常時登録し、
/// 他プラグインの読み取りは実行時に `property_read` でゲートする。
pub(super) fn register_action_api(engine: &mut rhai::Engine) {
    engine.register_type_with_name::<PluginActionContext>("ActionContext");

    engine.register_fn(
        "get_property",
        |ctx: &mut PluginActionContext, clip_id: u64, path: &str| {
            ctx.get_clip_property(clip_id, path)
        },
    );

    // 呼び出し経路（"toolbar" / "context_menu" / "keybinding" /
    // "drop" / "script"）。
    engine.register_fn("trigger", |ctx: &mut PluginActionContext| {
        ctx.invocation.trigger.clone()
    });

    // 実行文脈の読み取り。無い値は unit を返します。
    engine.register_fn("timeline_id", |ctx: &mut PluginActionContext| {
        ctx.timeline_id as i64
    });
    engine.register_fn("tick", |ctx: &mut PluginActionContext| {
        ctx.invocation
            .tick
            .map(rhai::Dynamic::from)
            .unwrap_or(rhai::Dynamic::UNIT)
    });
    engine.register_fn("clip_ids", |ctx: &mut PluginActionContext| {
        ctx.invocation
            .clip_ids
            .iter()
            .map(|id| rhai::Dynamic::from(*id as i64))
            .collect::<rhai::Array>()
    });
    engine.register_fn("clips", |ctx: &mut PluginActionContext| {
        ctx.invocation_clips()
    });
    engine.register_fn("layer_id", |ctx: &mut PluginActionContext| {
        ctx.invocation
            .layer_id
            .map(|id| rhai::Dynamic::from(id as i64))
            .unwrap_or(rhai::Dynamic::UNIT)
    });
    engine.register_fn("parent_folder_id", |ctx: &mut PluginActionContext| {
        ctx.invocation
            .parent_folder_id
            .map(|id| rhai::Dynamic::from(id as i64))
            .unwrap_or(rhai::Dynamic::UNIT)
    });
    engine.register_fn("insert_index", |ctx: &mut PluginActionContext| {
        ctx.invocation
            .insert_index
            .map(|id| rhai::Dynamic::from(id as i64))
            .unwrap_or(rhai::Dynamic::UNIT)
    });
    engine.register_fn("name", |ctx: &mut PluginActionContext| {
        ctx.invocation
            .name
            .clone()
            .map(rhai::Dynamic::from)
            .unwrap_or(rhai::Dynamic::UNIT)
    });
    engine.register_fn("asset_folder", |ctx: &mut PluginActionContext| {
        ctx.invocation
            .asset_folder
            .clone()
            .map(rhai::Dynamic::from)
            .unwrap_or(rhai::Dynamic::UNIT)
    });
    engine.register_fn("path", |ctx: &mut PluginActionContext| {
        ctx.invocation
            .path
            .clone()
            .map(rhai::Dynamic::from)
            .unwrap_or(rhai::Dynamic::UNIT)
    });
    engine.register_fn("include_assets", |ctx: &mut PluginActionContext| {
        ctx.invocation
            .include_assets
            .map(rhai::Dynamic::from)
            .unwrap_or(rhai::Dynamic::UNIT)
    });
    engine.register_fn("dest_folder", |ctx: &mut PluginActionContext| {
        ctx.invocation
            .dest_folder
            .clone()
            .map(rhai::Dynamic::from)
            .unwrap_or(rhai::Dynamic::UNIT)
    });

    // 他アクションの呼び出し（呼び出し専用、動的登録はしません）。
    engine.register_fn(
        "actions",
        |ctx: &mut PluginActionContext, action_id: &str| {
            let invoker = ctx.invoker.clone().ok_or_else(|| {
                Box::<rhai::EvalAltResult>::from("ctx.actions is not available in this context")
            })?;
            if ctx.depth >= MAX_ACTION_DEPTH {
                return Err(Box::<rhai::EvalAltResult>::from(format!(
                    "ctx.actions recursion depth limit ({MAX_ACTION_DEPTH}) exceeded"
                )));
            }
            invoker.invoke(action_id, ctx)
        },
    );

    // ホスト（GUI）への効果依頼。適用は実行後に GUI 側で行います。
    engine.register_fn(
        "host_zoom_by",
        |ctx: &mut PluginActionContext, factor: f64| ctx.push_effect(HostEffect::ZoomBy(factor)),
    );
    engine.register_fn("host_toggle_playback", |ctx: &mut PluginActionContext| {
        ctx.push_effect(HostEffect::TogglePlayback)
    });
    engine.register_fn(
        "host_add_clip_from_file",
        |ctx: &mut PluginActionContext, layer_id: i64, position: i64| {
            let layer_id = u64::try_from(layer_id)
                .map_err(|_| Box::<rhai::EvalAltResult>::from("layer_id must not be negative"))?;
            ctx.push_effect(HostEffect::AddClipFromFile { layer_id, position })
        },
    );
    engine.register_fn(
        "host_asset_nav",
        |ctx: &mut PluginActionContext, kind: &str| {
            let kind = AssetNavKind::parse(kind).map_err(|e| {
                Box::<rhai::EvalAltResult>::from(format!("invalid asset navigation `{kind}`: {e}"))
            })?;
            ctx.push_effect(HostEffect::AssetPanelNav(kind))
        },
    );
    engine.register_fn(
        "host_command",
        |ctx: &mut PluginActionContext, command: &str| {
            let command = command.parse::<HostCommand>().map_err(|error| {
                Box::<rhai::EvalAltResult>::from(format!("{error}"))
            })?;
            ctx.push_effect(HostEffect::HostCommand(command))
        },
    );
    engine.register_fn(
        "host_open_panel",
        |ctx: &mut PluginActionContext, panel_id: &str| {
            let panel_id = NamespacedID::parse(panel_id).map_err(|e| {
                Box::<rhai::EvalAltResult>::from(format!("invalid panel id `{panel_id}`: {e}"))
            })?;
            ctx.push_effect(HostEffect::OpenPanel(panel_id))
        },
    );
    engine.register_fn(
        "host_panel",
        |ctx: &mut PluginActionContext, panel_id: &str, operation: &str| {
            let panel = NamespacedID::parse(panel_id).map_err(|e| {
                Box::<rhai::EvalAltResult>::from(format!("invalid panel id `{panel_id}`: {e}"))
            })?;
            let operation = PanelOperation::parse(operation).map_err(|e| {
                Box::<rhai::EvalAltResult>::from(format!("{e:#}"))
            })?;
            ctx.push_effect(HostEffect::Panel(PanelRequest { panel, operation }))
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poisoned_effects_lock_fails_closed_on_push_and_take() {
        let context = PluginActionContext::new(
            Arc::new(RwLock::new(None)),
            0,
            "std".to_string(),
            false,
            false,
        );
        // ロックを保持したまま panic させて poison させる。
        let effects = Arc::clone(&context.effects);
        let _ = std::thread::spawn(move || {
            let _guard = effects.lock().unwrap();
            panic!("poison effects lock");
        })
        .join();
        assert!(context.push_effect(HostEffect::TogglePlayback).is_err());
        assert!(matches!(
            context.take_effects(),
            Err(EsotereelError::LockPoisoned(_))
        ));
    }
}

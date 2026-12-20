use std::sync::{Arc, Mutex};

use crate::{
    plugin::{PluginManifest, PluginPermission, script::action::PluginActionContext},
    project::ids::{AssetRef, TimelineId},
    requests::Request,
    util::result::MutexExt,
};

/// プラグインスクリプトからアセット操作リクエストを発行するための
/// コンテキスト。`ctx.assets` で渡される。
///
/// 対象アセット・フォルダーは実行文脈（右クリック対象等）から引き継ぎ、
/// スクリプトへ ID そのものは渡しません。書き込みそのものは行わず、
/// ホストが回収した `Request` をサーバーへ送ります。
#[derive(Clone)]
pub struct PluginAssetContext {
    packets: Arc<Mutex<Vec<Request>>>,
    timeline_id: TimelineId,
    clip_ids: Vec<u64>,
    asset_id: Option<AssetRef>,
    asset_folder: Option<String>,
}

impl PluginAssetContext {
    pub(crate) fn new(
        packets: Arc<Mutex<Vec<Request>>>,
        timeline_id: TimelineId,
        clip_ids: Vec<u64>,
        asset_id: Option<AssetRef>,
        asset_folder: Option<String>,
    ) -> Self {
        Self {
            packets,
            timeline_id,
            clip_ids,
            asset_id,
            asset_folder,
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

    fn require_asset(&self) -> Result<AssetRef, Box<rhai::EvalAltResult>> {
        self.asset_id
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from("no asset in invocation"))
    }

    fn require_folder(&self) -> Result<String, Box<rhai::EvalAltResult>> {
        self.asset_folder
            .clone()
            .ok_or_else(|| Box::<rhai::EvalAltResult>::from("no asset folder in invocation"))
    }

    pub fn request_rename_asset(&self, name: &str) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::RenameAsset {
            asset_id: self.require_asset()?,
            name: name.to_string(),
        })
    }

    pub fn request_remove_asset(&self) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::RemoveAsset {
            asset_id: self.require_asset()?,
        })
    }

    pub fn request_relink_asset(&self, path: &str) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::RelinkAsset {
            asset_id: self.require_asset()?,
            path: path.to_string(),
        })
    }

    pub fn request_convert_asset_to_managed(&self) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::ConvertAssetToManaged {
            asset_id: self.require_asset()?,
        })
    }

    /// 欠落アセットの再発見検索です。対象アセットが文脈にあれば
    /// その1件、フォルダーがあれば配下、どちらも無ければ全体です。
    pub fn request_find_missing_assets(&self) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::SearchMissingAssets {
            asset_id: self.asset_id,
            folder: self.asset_folder.clone(),
        })
    }

    pub fn request_rescan_asset_tree(&self) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::RescanAssetTree)
    }

    /// 文脈のフォルダー配下に新しいフォルダーを作ります。
    pub fn request_create_asset_folder(&self, name: &str) -> Result<(), Box<rhai::EvalAltResult>> {
        let parent = self.require_folder()?;
        let folder = if parent.is_empty() {
            name.to_string()
        } else {
            format!("{parent}/{name}")
        };
        self.push(Request::CreateAssetFolder { folder })
    }

    pub fn request_rename_asset_folder(
        &self,
        new_name: &str,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::RenameAssetFolder {
            folder: self.require_folder()?,
            new_name: new_name.to_string(),
        })
    }

    pub fn request_move_asset_folder(
        &self,
        dest_parent: &str,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::MoveAssetFolder {
            folder: self.require_folder()?,
            dest_parent: dest_parent.to_string(),
        })
    }

    pub fn request_delete_asset_folder(&self) -> Result<(), Box<rhai::EvalAltResult>> {
        self.push(Request::DeleteAssetFolder {
            folder: self.require_folder()?,
        })
    }

    /// 選択クリップをテンプレートとして保存します。対象クリップと
    /// タイムラインは実行文脈から引き継ぎます。
    pub fn request_save_clip_template(
        &self,
        name: &str,
        folder: &str,
        include_assets: bool,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        if self.clip_ids.is_empty() {
            return Err("no clips in invocation".into());
        }
        self.push(Request::SaveClipTemplate {
            timeline_id: self.timeline_id,
            clip_ids: self.clip_ids.clone(),
            name: name.to_string(),
            folder: folder.to_string(),
            include_assets,
        })
    }

    /// 文脈のアセット（テンプレート）をタイムラインへ展開します。
    pub fn request_expand_clip_template(
        &self,
        layer_id: i64,
        position: i64,
    ) -> Result<(), Box<rhai::EvalAltResult>> {
        let layer_id = u64::try_from(layer_id)
            .map_err(|_| Box::<rhai::EvalAltResult>::from("layer_id must not be negative"))?;
        self.push(Request::ExpandClipTemplate {
            asset_id: self.require_asset()?,
            timeline_id: self.timeline_id,
            layer_id,
            position,
        })
    }
}

/// `ctx.assets` のゲッターと `request_*` をエンジンへ登録する。
///
/// アセット操作はプロジェクトの形を変えるため、`edit` 権限がある
/// 場合だけ登録する（構造変更系 `ctx.project.request_*` と同じ扱い）。
pub fn register_assets_api(engine: &mut rhai::Engine, manifest: &PluginManifest) {
    engine.register_type_with_name::<PluginAssetContext>("AssetContext");
    engine.register_get("assets", |ctx: &mut PluginActionContext| ctx.assets());

    if !manifest.has_permission(PluginPermission::Edit) {
        return;
    }
    engine.register_fn(
        "request_rename_asset",
        |assets: &mut PluginAssetContext, name: &str| assets.request_rename_asset(name),
    );
    engine.register_fn("request_remove_asset", |assets: &mut PluginAssetContext| {
        assets.request_remove_asset()
    });
    engine.register_fn(
        "request_relink_asset",
        |assets: &mut PluginAssetContext, path: &str| assets.request_relink_asset(path),
    );
    engine.register_fn(
        "request_convert_asset_to_managed",
        |assets: &mut PluginAssetContext| assets.request_convert_asset_to_managed(),
    );
    engine.register_fn(
        "request_find_missing_assets",
        |assets: &mut PluginAssetContext| assets.request_find_missing_assets(),
    );
    engine.register_fn(
        "request_rescan_asset_tree",
        |assets: &mut PluginAssetContext| assets.request_rescan_asset_tree(),
    );
    engine.register_fn(
        "request_create_asset_folder",
        |assets: &mut PluginAssetContext, name: &str| assets.request_create_asset_folder(name),
    );
    engine.register_fn(
        "request_rename_asset_folder",
        |assets: &mut PluginAssetContext, new_name: &str| {
            assets.request_rename_asset_folder(new_name)
        },
    );
    engine.register_fn(
        "request_move_asset_folder",
        |assets: &mut PluginAssetContext, dest_parent: &str| {
            assets.request_move_asset_folder(dest_parent)
        },
    );
    engine.register_fn(
        "request_delete_asset_folder",
        |assets: &mut PluginAssetContext| assets.request_delete_asset_folder(),
    );
    engine.register_fn(
        "request_save_clip_template",
        |assets: &mut PluginAssetContext, name: &str, folder: &str, include_assets: bool| {
            assets.request_save_clip_template(name, folder, include_assets)
        },
    );
    engine.register_fn(
        "request_expand_clip_template",
        |assets: &mut PluginAssetContext, layer_id: i64, position: i64| {
            assets.request_expand_clip_template(layer_id, position)
        },
    );
}

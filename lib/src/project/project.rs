use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;

use uuid::Uuid;

use crate::permissions::PermissionLevel;
use crate::plugin::{NamespacedID, property::PropertyKey};
use crate::project::asset::{AssetEntry, AssetRegistry, SharedAssetRegistry};
use crate::project::change::ChangeSet;
use crate::project::clip::ClipBindingValue;
use crate::project::ids::{AssetRef, ClipId, IdGenerator, LayerFolderId, LayerId, TimelineId};
use crate::project::kind_table::{KindTable, SharedKindTable, new_shared_kind_table};
use crate::project::settings::{NewTimelineDefaults, ProjectSettings};
use crate::project::size::Resolution;
use crate::project::template::{ClipTemplate, TemplateAsset, TemplateAssetMode, TemplateClip};
use crate::project::timeline::{Timeline, TimelineMeta};
use crate::util::result::EsotereelError;

/// プロジェクトのルート。タイムラインを `TimelineId` キーで保持
///
/// `id` は作成時採番の UUID で移動・リネームでも不変、オートセーブ紐付けにも
/// 使用。保存される（`IdGenerator` は保存されない）
#[derive(Debug)]
pub struct Project {
    id: Uuid,
    timelines: BTreeMap<TimelineId, Timeline>,
    ids: IdGenerator,
    /// アセットレジストリ。プロジェクトの借用を介さず登録できるよう
    /// 共有ハンドルで持つ。
    assets: SharedAssetRegistry,
    /// kind 連番の intern テーブル。全タイムラインで共有し、採番の
    /// 権威はプロジェクト（サーバー側では core）です。保存はしません。
    kind_table: SharedKindTable,
    /// 参加時デフォルトレベルの「希望」。認証設定そのものではなく、
    /// 開くときにホストが確認してセッション設定へ採用する。
    desired_default_level: Option<PermissionLevel>,
    /// サーバー権威のプロジェクト設定。
    settings: ProjectSettings,
}

impl Default for Project {
    fn default() -> Self {
        Self::new()
    }
}

impl Project {
    /// 新しい空のプロジェクトを作成します。プロジェクト ID を新規採番します。
    pub fn new() -> Self {
        Self {
            id: Uuid::new_v4(),
            timelines: BTreeMap::new(),
            ids: IdGenerator::default(),
            assets: SharedAssetRegistry::default(),
            kind_table: new_shared_kind_table(),
            desired_default_level: None,
            settings: ProjectSettings::default(),
        }
    }

    /// 参加時デフォルトレベルの「希望」。
    pub fn desired_default_level(&self) -> Option<PermissionLevel> {
        self.desired_default_level
    }

    pub fn set_desired_default_level(&mut self, level: Option<PermissionLevel>) {
        self.desired_default_level = level;
    }

    /// サーバー権威のプロジェクト設定。
    pub fn settings(&self) -> ProjectSettings {
        self.settings
    }

    pub fn set_settings(&mut self, settings: ProjectSettings) {
        self.settings = settings.normalized();
    }

    /// kind intern テーブルのスナップショットを返します。
    pub fn kind_table(&self) -> KindTable {
        self.kind_table
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// プロジェクト共有の intern テーブルへのハンドルを返します。
    pub fn shared_kind_table(&self) -> SharedKindTable {
        self.kind_table.clone()
    }

    /// 全クリップのプロパティが参照するアセット集合。値を再帰走査して
    /// `AssetRef` を全部拾う（種別定義解決は不要、nil UUID は対象外）
    ///
    /// 未読みチャンクのクリップは含まれない。正確な判定が要る呼び出し側は
    /// 事前に全チャンク読み込み（表示用近似は `asset_entries_with_in_use`）
    pub fn used_asset_refs(&self) -> HashSet<AssetRef> {
        let mut used = HashSet::new();
        for (_, timeline) in self.iter_timelines() {
            for (_, clip) in timeline.iter_clips() {
                for value in clip.properties.values() {
                    if let Some(value) = value.in_frame_of() {
                        value.collect_asset_refs(&mut used);
                    }
                }
            }
        }
        used
    }

    /// アセット表＋使用中フラグ。フラグは近似: 未読みチャンクがある間は
    /// 全アセット使用中扱い。削除チェックは全チャンク読み込みで正確に行う
    /// ため、この近似で使用中を消すことはない
    pub fn asset_entries_with_in_use(&self) -> Vec<(AssetEntry, bool)> {
        let used = self.used_asset_refs();
        let has_unloaded = self.has_unloaded_chunks();
        self.assets()
            .iter()
            .map(|entry| (entry.clone(), has_unloaded || used.contains(&entry.id)))
            .collect()
    }

    /// プロジェクト ID を返します。
    pub fn id(&self) -> Uuid {
        self.id
    }

    /// 保持するタイムラインを ID 順に反復します。
    pub fn iter_timelines(&self) -> impl Iterator<Item = (&TimelineId, &Timeline)> {
        self.timelines.iter()
    }

    /// 読み込み内容から組み立て。`IdGenerator` リセット＋全 ID を
    /// `observe_*` で引き上げ（新規発行との衝突回避）
    pub(crate) fn from_loaded(
        id: Uuid,
        timelines: BTreeMap<TimelineId, Timeline>,
        assets: AssetRegistry,
    ) -> Self {
        // 保存形式はタイムライン単位で kind を intern するため、ロード時は
        // 各タイムラインの表をプロジェクト表へ統合し、配置の連番を
        // 振り直してから全タイムラインで表を共有します。
        let shared = new_shared_kind_table();
        let mut timelines = timelines;
        for timeline in timelines.values_mut() {
            let local = timeline.kind_table();
            let mut remap = HashMap::new();
            {
                let mut table = shared
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                for (old_id, kind) in local.entries().iter().enumerate() {
                    let new_id = table.intern(kind);
                    remap.insert(old_id as u32, new_id);
                }
            }
            timeline.remap_kind_ids(&remap);
            timeline.set_shared_kind_table(shared.clone());
        }
        let mut project = Self {
            id,
            timelines,
            ids: IdGenerator::default(),
            assets: SharedAssetRegistry::new(assets),
            kind_table: shared,
            desired_default_level: None,
            settings: ProjectSettings::default(),
        };
        for (&timeline_id, timeline) in &project.timelines {
            project.ids.observe_timeline(timeline_id);
            for (&layer_id, _) in timeline.iter_layers() {
                project.ids.observe_layer(layer_id);
            }
            for folder_id in timeline.outline.folder_ids() {
                project.ids.observe_folder(folder_id);
            }
            // 実体は遅延読み込みで未読みのことがあるため、配置から
            // observe する。ファイルに残る削除済み実体の ID も、
            // 再利用すると削除フラグと衝突するため合わせて引き上げる。
            for (clip_id, _) in timeline.iter_placements() {
                project.ids.observe_clip(clip_id);
            }
            for clip_id in timeline.iter_deleted_clip_ids() {
                project.ids.observe_clip(clip_id);
            }
        }
        project
    }

    /// 指定 FPS と解像度で新しいタイムラインを追加し、その `TimelineId` を返します。
    pub fn insert_timeline(&mut self, fps: f64, resolution: Resolution) -> TimelineId {
        self.insert_timeline_with_defaults(NewTimelineDefaults {
            fps,
            resolution,
            ..NewTimelineDefaults::default()
        })
    }

    /// 初期値（fps・解像度・チャンク幅）で新しいタイムラインを追加します。
    pub fn insert_timeline_with_defaults(
        &mut self,
        defaults: NewTimelineDefaults,
    ) -> TimelineId {
        let id = self.ids.next_timeline_id();
        let mut timeline = Timeline::new_with_defaults(id, defaults, &mut self.ids);
        timeline.set_shared_kind_table(self.kind_table.clone());
        self.timelines.insert(id, timeline);
        id
    }

    /// 選択クリップを相対配置テンプレートへ直列化（ドラッグペイロード遅延
    /// 生成用）。アセットは参照形式＋絶対パス記録。基準は最上レイヤーと
    /// 最早開始位置
    pub fn clip_template(
        &mut self,
        timeline_id: TimelineId,
        clip_ids: &[u64],
        name: String,
    ) -> anyhow::Result<ClipTemplate> {
        if clip_ids.is_empty() {
            anyhow::bail!(EsotereelError::InvalidInput(
                "no clips selected for the template".to_string()
            ));
        }
        let (mut clips, referenced) = {
            let timeline = self
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
            let layer_order: HashMap<LayerId, usize> = timeline
                .iter_execution_order()
                .enumerate()
                .map(|(index, layer)| (layer.id, index))
                .collect();
            let mut placements = Vec::new();
            for clip_id in clip_ids {
                let placement = timeline
                    .get_placement(*clip_id)
                    .ok_or(EsotereelError::ClipNotFound(*clip_id))?;
                timeline.ensure_clip_loaded(*clip_id)?;
                placements.push((*clip_id, placement));
            }
            let base_layer = placements
                .iter()
                .map(|(_, placement)| layer_order[&placement.layer_id])
                .min()
                .unwrap_or(0);
            let base_position = placements
                .iter()
                .map(|(_, placement)| placement.position)
                .min()
                .unwrap_or(0);
            let mut clips = Vec::new();
            let mut referenced: HashSet<AssetRef> = HashSet::new();
            for (clip_id, placement) in placements {
                let clip = timeline
                    .get_clip(clip_id)
                    .ok_or(EsotereelError::ClipNotFound(clip_id))?;
                for value in clip.properties.values() {
                    if let Some(value) = value.in_frame_of() {
                        value.collect_asset_refs(&mut referenced);
                    }
                }
                clips.push(TemplateClip {
                    layer_offset: (layer_order[&placement.layer_id] - base_layer) as u32,
                    position: placement.position - base_position,
                    duration: placement.duration,
                    kind_id: clip.kind_id.clone(),
                    properties: clip.properties.clone(),
                    shader_stack: clip.shader_stack().to_vec(),
                });
            }
            clips.sort_by_key(|clip| (clip.layer_offset, clip.position));
            (clips, referenced)
        };
        let _ = &mut clips;
        let mut assets = Vec::new();
        {
            let registry = self.assets();
            let mut referenced: Vec<AssetRef> = referenced.into_iter().collect();
            referenced.sort();
            for asset_id in referenced {
                let entry = registry
                    .get(asset_id)
                    .cloned()
                    .ok_or(EsotereelError::AssetNotFound(asset_id))?;
                assets.push(TemplateAsset {
                    id: asset_id,
                    name: entry.name.clone(),
                    mode: TemplateAssetMode::Reference,
                    target: Some(entry.path().to_string_lossy().into_owned()),
                    relative: None,
                    file: None,
                    size: entry
                        .fingerprint
                        .as_ref()
                        .map(|fingerprint| fingerprint.size),
                    hash: entry.fingerprint.as_ref().and_then(|f| f.hash_hex()),
                });
            }
        }
        Ok(ClipTemplate::new(name, clips, assets))
    }

    /// 指定 ID のタイムラインへの不変参照を返します。存在しなければ `None`。
    pub fn timeline_ref(&self, id: TimelineId) -> Option<&Timeline> {
        self.timelines.get(&id)
    }

    /// 指定 ID のタイムラインへの可変参照を返します。存在しなければ `None`。
    pub fn timeline_mut(&mut self, id: TimelineId) -> Option<&mut Timeline> {
        self.timelines.get_mut(&id)
    }

    /// 保持するタイムラインの数を返します。
    pub fn timeline_count(&self) -> usize {
        self.timelines.len()
    }

    /// ID 生成器への可変参照を返します。
    pub fn id_generator_mut(&mut self) -> &mut IdGenerator {
        &mut self.ids
    }

    /// 保持するアセットレジストリへのガードを返す。
    pub fn assets(&self) -> MutexGuard<'_, AssetRegistry> {
        self.assets.lock()
    }

    /// 保持するアセットレジストリへのガードを返す。
    pub fn assets_mut(&mut self) -> MutexGuard<'_, AssetRegistry> {
        self.assets.lock()
    }

    /// アセットレジストリの共有ハンドルを返します。
    ///
    /// プロジェクトの借用を介さずに登録するために使います。
    pub fn shared_asset_registry(&self) -> SharedAssetRegistry {
        self.assets.clone()
    }

    /// 外部ファイルをプロジェクトのアセットとして登録し、その `AssetRef` を返す。
    ///
    /// 同一パスが既に登録済みなら既存の ID を返す。クリップが参照する動画リソース
    /// は、クリップ追加時にここで登録され、`Project.assets` がそのカタログとなる。
    pub fn register_asset(&mut self, path: &Path) -> anyhow::Result<AssetRef> {
        self.assets().get_or_add_external(path)
    }

    /// ID を指定して外部ファイル参照を登録します。
    pub fn register_external_asset(
        &mut self,
        id: AssetRef,
        path: &Path,
    ) -> anyhow::Result<AssetRef> {
        let mut assets = self.assets();
        if assets.get(id).is_some() {
            if let Ok(existing_path) = assets.resolve(id) {
                if existing_path == path {
                    return Ok(id);
                }
            }
            anyhow::bail!(EsotereelError::InvalidInput(format!(
                "asset ID `{id}` is already registered to another file"
            )));
        }
        assets.add_external(id, path)
    }

    /// ID を指定して管理対象ファイルを登録します。
    pub fn register_managed_asset(
        &mut self,
        id: AssetRef,
        name: String,
        path: PathBuf,
    ) -> anyhow::Result<AssetRef> {
        let mut assets = self.assets();
        if assets.get(id).is_some() {
            if let Ok(existing_path) = assets.resolve(id) {
                if existing_path == path.as_path() {
                    return Ok(id);
                }
            }
            anyhow::bail!(EsotereelError::InvalidInput(format!(
                "asset ID `{id}` is already registered to another file"
            )));
        }
        assets.add_managed(id, name, path)
    }

    /// レイヤー／フォルダー新規挿入。`parent` なしはルート直下、
    /// `index` 省略は末尾
    pub fn insert_layer_in_timeline(
        &mut self,
        timeline_id: TimelineId,
        parent: Option<LayerFolderId>,
        index: Option<usize>,
        name: String,
    ) -> anyhow::Result<LayerId> {
        let timeline = self
            .timelines
            .get_mut(&timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        timeline.insert_layer(&mut self.ids, name, parent, index)
    }

    /// ID を指定して指定タイムラインにレイヤーを新規挿入します。
    pub fn insert_layer_with_id_in_timeline(
        &mut self,
        timeline_id: TimelineId,
        layer_id: LayerId,
        parent: Option<LayerFolderId>,
        index: Option<usize>,
        name: String,
    ) -> anyhow::Result<LayerId> {
        let timeline = self
            .timelines
            .get_mut(&timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        Ok(timeline.insert_layer_with_id(&mut self.ids, layer_id, name, parent, index)?)
    }

    pub fn insert_folder_in_timeline(
        &mut self,
        timeline_id: TimelineId,
        parent: Option<LayerFolderId>,
        index: Option<usize>,
        name: String,
    ) -> anyhow::Result<LayerFolderId> {
        let timeline = self
            .timelines
            .get_mut(&timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        timeline.insert_folder(&mut self.ids, name, parent, index)
    }

    pub fn new_clip_in_timeline(
        &mut self,
        timeline_id: TimelineId,
        layer_id: LayerId,
        position: i64,
        duration: i64,
        kind_id: NamespacedID,
        properties: HashMap<PropertyKey, ClipBindingValue>,
    ) -> anyhow::Result<ClipId> {
        let timeline = self
            .timelines
            .get_mut(&timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

        timeline.new_clip_in(
            layer_id,
            &mut self.ids,
            position,
            duration,
            kind_id,
            properties,
        )
    }

    /// ミラー参照されているタイムラインを独立コピーし、新しい `TimelineId` を返します。
    ///
    /// 呼び出し側で `Clip` の `CompositionRef` を `Independent(new_id)` に差し替えること。
    pub fn make_independent(&mut self, source: TimelineId) -> anyhow::Result<TimelineId> {
        let new_id = self.ids.next_timeline_id();
        let cloned = self
            .timelines
            .get_mut(&source)
            .ok_or(EsotereelError::TimelineNotFound(source))?
            .deep_clone(&mut self.ids, new_id)?;
        let mut cloned = cloned;
        self.timelines.insert(new_id, cloned);
        Ok(new_id)
    }

    /// 全タイムラインの全チャンクが読み込み済みであることを保証します。
    ///
    /// 保存など、実体が全部必要な処理の前に呼びます。
    pub fn ensure_all_chunks_loaded(&mut self) -> crate::util::result::EsotereelResult<()> {
        for timeline in self.timelines.values_mut() {
            timeline.ensure_all_chunks_loaded()?;
        }
        Ok(())
    }

    /// 未読みのチャンクがあるかどうかを返します。
    pub fn has_unloaded_chunks(&self) -> bool {
        self.timelines
            .values()
            .any(|timeline| timeline.has_unloaded_chunks())
    }

    /// フォルダのチャンクストアを全タイムラインへ付ける。開いた・作った
    /// タイミングで呼ぶ。フォルダ移動時は付け直し必須
    pub fn attach_folder_chunk_stores(&mut self, project_dir: &Path) {
        for (timeline_id, timeline) in self.timelines.iter_mut() {
            let timeline_dir = project_dir.join("timelines").join(timeline_id.to_string());
            timeline.set_chunk_store(Some(Box::new(
                crate::project::chunk_store::FolderChunkStore::new(timeline_dir, timeline.chunk_ticks()),
            )));
        }
    }

    /// 対応する `Clip` が存在しなくなった Independent Timeline を掃除します。
    ///
    /// 厳密な参照カウントは行わず、呼び出し側（クリップ削除時）から明示的に呼び出します。
    pub fn remove_timeline(&mut self, id: TimelineId) -> Option<Timeline> {
        self.timelines.remove(&id)
    }

    pub fn drain_changes(&mut self) -> Vec<(TimelineId, ChangeSet)> {
        self.timelines
            .iter_mut()
            .filter_map(|(&id, tl)| {
                let cs = tl.drain_changes();
                (!cs.is_empty()).then_some((id, cs))
            })
            .collect()
    }

    /// `ProjectAll` 用の軽量メタ情報一覧を返します。クリップ本体は含みません。
    pub fn timelines_meta(&self) -> Vec<TimelineMeta> {
        self.timelines.values().map(TimelineMeta::from).collect()
    }

    /// メタ一覧から復元。各 ID を `IdGenerator` に記録して再構築
    pub fn from_meta(timelines: Vec<TimelineMeta>) -> Self {
        let mut project = Self::new();
        for meta in timelines {
            let timeline_id = meta.id;
            let mut timeline = Timeline::from_meta(&meta);
            timeline.set_shared_kind_table(project.kind_table.clone());
            project.timelines.insert(timeline_id, timeline);
            project.ids.observe_timeline(timeline_id);
            for lm in &meta.layers {
                project.ids.observe_layer(lm.id);
            }
        }
        project
    }

    /// 配信された kind 表でミラー置換（開始時の全表受信用）。
    /// 既存配置の連番が配信側採番と一致する前提
    pub fn replace_kind_table(&self, entries: Vec<NamespacedID>) {
        let table = KindTable::from_order(entries);
        let mut guard = self
            .kind_table
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = table;
    }

    /// 権威側から配信された続きの採番をミラーへ追加します。
    /// 整合しない追記は取り込まず `false` を返します。
    pub fn append_kind_entries(
        &self,
        start: crate::project::kind_table::KindId,
        entries: &[NamespacedID],
    ) -> bool {
        let mut guard = self
            .kind_table
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.append_entries(start, entries)
    }
}

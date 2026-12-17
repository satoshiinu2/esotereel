//! ツールバーの型付き API です。
//!
//! レイアウト解決・TOML パース・アクション実行はここに置き、C ABI 側は
//! ボタン定義を C 構造体へ詰めるだけにします。

use esotereel_lib::{
    plugin::{NamespacedID, PluginPermission, script::action::PluginActionContext},
    project::ids::TimelineId,
    util::result::LockExt,
};

use crate::state::ClientState;

/// C ABI 側が変換に使う型の再エクスポートです。
pub use esotereel_lib::plugin::toolbar::ToolbarButtonSpec;

impl ClientState {
    /// 指定ターゲットのレイアウト順にボタン定義を返します。
    /// レジストリに無い ID は省きます。
    pub fn toolbar_buttons(&self, target: &str) -> anyhow::Result<Vec<ToolbarButtonSpec>> {
        let toolbar = self.toolbar_arc();
        let toolbar = toolbar.read_or_err()?;
        let ids = toolbar.get_layout(target);
        Ok(ids
            .iter()
            .filter_map(|id| toolbar.registry.buttons().find(|b| &b.id == id))
            .cloned()
            .collect())
    }

    /// 指定ターゲットのレイアウトを設定します。
    pub fn toolbar_set_layout(
        &self,
        target: String,
        ids: Vec<NamespacedID>,
    ) -> anyhow::Result<()> {
        let toolbar = self.toolbar_arc();
        let mut toolbar = toolbar.write_or_err()?;
        toolbar.set_layout(target, ids);
        Ok(())
    }

    /// TOML 配列文字列（`["std:foo", ...]`）でレイアウトを設定します。
    ///
    /// TOML のパースと ID 検証は入力形式の検証として gui-lib 側で行い、
    /// C ABI 側は文字列を渡すだけにします。そのため `toml` 依存は
    /// gui-lib 側にあります。
    pub fn toolbar_set_layout_toml(&self, target: &str, ids_toml: &str) -> anyhow::Result<()> {
        let parsed_value: toml::Value =
            toml::from_str(ids_toml).map_err(|e| anyhow::anyhow!("Failed to parse ids: {}", e))?;
        let ids: Vec<String> = parsed_value
            .try_into()
            .map_err(|e| anyhow::anyhow!("ids must be an array of strings: {}", e))?;
        let ids = ids
            .into_iter()
            .map(|s| NamespacedID::parse(&s))
            .collect::<Result<Vec<NamespacedID>, _>>()
            .map_err(|e| anyhow::anyhow!("Failed to parse NamespacedID: {}", e))?;
        self.toolbar_set_layout(target.to_string(), ids)
    }

    /// ツールバーボタンのアクションをクライアント側で実行し、
    /// スクリプトが積んだリクエストをサーバーへ送ります。
    pub fn toolbar_handle_action(
        &self,
        button_id: &str,
        timeline_id: TimelineId,
    ) -> anyhow::Result<()> {
        let button_id = NamespacedID::parse(button_id)?;

        // ボタンの関数名だけを toolbar の read ロックで取り出し、
        // ガードは実行前に解放する。ツールバーアクションは常に
        // クライアント側で実行する（サーバー側実行は廃止）。
        let func_name = {
            let toolbar = self.toolbar_arc();
            let toolbar = toolbar.read_or_err()?;
            let button = toolbar
                .registry
                .get_button_by(&button_id)
                .ok_or_else(|| anyhow::anyhow!("ToolbarButton not found"))?;
            button.action.func_name.clone()
        };

        let network = self.network_arc();

        // ローカルで実行し、スクリプトが積んだリクエストをサーバーへ送る
        // PluginActionContextを作成
        let project = self.project_arc();
        let plugin_id = button_id.plugin_id();
        let (allow_cross_plugin, allow_property_read) = {
            let loader = self.common.plugin_loader.read_or_err()?;
            (
                loader.plugin_allows(plugin_id, PluginPermission::CrossPlugin),
                loader.plugin_allows(plugin_id, PluginPermission::PropertyRead),
            )
        };
        let context = PluginActionContext::new(
            project,
            timeline_id,
            plugin_id.to_owned(),
            allow_cross_plugin,
            allow_property_read,
        );

        // スクリプトはクローンして所有し、PluginLoader の read ガードは
        // 実行前に必ず drop する。スクリプトは request_* 経由でパケットを
        // 積むだけで、Project の write ロックは直接取らない
        // （docs/architecture/lock-order.md）。
        let script = {
            let loader = self.common.plugin_loader.read_or_err()?;
            loader
                .get_toolbar_button_script(&button_id)
                .cloned()
                .ok_or_else(|| {
                    anyhow::anyhow!("script for toolbar button `{}` not found", button_id.full())
                })?
        }; // loader ガードはここで drop される

        // script_engine は Arc なので、クローンを取り出しておけば
        // 他のロックを保持せずにスクリプトを実行できる。
        let script_engine = self.common.script_engine_for::<ClientState>(plugin_id)?;
        script
            .call::<()>(&script_engine, &func_name, (context.clone(),))
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;

        let packets = context.take_packets();
        for req in &packets {
            network.send(req);
        }

        Ok(())
    }
}

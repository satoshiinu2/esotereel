//! パネルレジストリです。
//!
//! GUI が起動時に使えるパネル定義を申告し（`panels_register`）、
//! Window メニュー生成やパネル解決はこのレジストリを見ます。
//! 変化通知はイベントバスを作らず、`on_panels_changed`
//! コールバック1本（`on_actions_changed` と同じ形）です。

use std::{collections::HashMap, sync::RwLock};

use esotereel_lib::{
    plugin::NamespacedID,
    util::result::{EsotereelError, LockExt},
};

/// C ABI 側が変換に使う型の再エクスポートです。
pub use esotereel_lib::panel::{PanelArea, PanelDefinition, PanelOperation};

use crate::{error::TypedResult, state::ClientState};

/// 登録済みパネル定義の集合です。登録順を保持し、同じ ID の
/// 再登録は定義を差し替えて順序は変えません。
#[derive(Debug, Default)]
pub struct PanelRegistry {
    definitions: Vec<PanelDefinition>,
    index: HashMap<NamespacedID, usize>,
}

impl PanelRegistry {
    pub fn register(&mut self, definitions: Vec<PanelDefinition>) {
        for definition in definitions {
            match self.index.get(&definition.id) {
                Some(&position) => self.definitions[position] = definition,
                None => {
                    self.index
                        .insert(definition.id.clone(), self.definitions.len());
                    self.definitions.push(definition);
                }
            }
        }
    }

    pub fn resolve(&self, id: &NamespacedID) -> Option<&PanelDefinition> {
        self.index
            .get(id)
            .map(|&position| &self.definitions[position])
    }

    pub fn list(&self) -> &[PanelDefinition] {
        &self.definitions
    }
}

impl ClientState {
    /// GUI が使えるパネル一覧を申告します（一方向の申告）。
    /// 登録後に `on_panels_changed` で通知します。
    pub fn panels_register(&self, definitions: Vec<PanelDefinition>) -> Result<(), EsotereelError> {
        {
            let mut registry = self.panels.write_or_err().typed()?;
            registry.register(definitions);
        }
        (self.gui_callbacks.on_panels_changed)();
        Ok(())
    }

    /// 登録済みパネル定義を登録順で返します。
    pub fn panels_list(&self) -> Result<Vec<PanelDefinition>, EsotereelError> {
        let registry = self.panels.read_or_err().typed()?;
        Ok(registry.list().to_vec())
    }

    /// 安定 ID でパネル定義を解決します。
    pub fn panels_resolve(
        &self,
        id: &NamespacedID,
    ) -> Result<Option<PanelDefinition>, EsotereelError> {
        let registry = self.panels.read_or_err().typed()?;
        Ok(registry.resolve(id).cloned())
    }
}

pub type SharedPanelRegistry = RwLock<PanelRegistry>;

#[cfg(test)]
mod tests {
    use super::*;
    use esotereel_lib::panel::PanelArea;

    fn definition(id: &str, label: &str) -> PanelDefinition {
        PanelDefinition {
            id: NamespacedID::parse(id).unwrap(),
            label: label.to_string(),
            icon: None,
            default_area: PanelArea::Right,
            closable: true,
            default_visible: true,
        }
    }

    #[test]
    fn registry_registers_resolves_and_replaces_in_place() {
        let mut registry = PanelRegistry::default();
        registry.register(vec![
            definition("core:preview", "Preview"),
            definition("core:assets", "Assets"),
        ]);
        // 同じ ID の再登録は差し替えで、順序は変わらない。
        registry.register(vec![definition("core:preview", "Preview 2")]);

        let ids: Vec<String> = registry
            .list()
            .iter()
            .map(|definition| definition.id.full().to_string())
            .collect();
        assert_eq!(ids, ["core:preview", "core:assets"]);
        let preview = NamespacedID::parse("core:preview").unwrap();
        assert_eq!(registry.resolve(&preview).unwrap().label, "Preview 2");
        let missing = NamespacedID::parse("core:missing").unwrap();
        assert!(registry.resolve(&missing).is_none());
    }
}

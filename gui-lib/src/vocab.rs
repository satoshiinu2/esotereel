//! タグ／arg 語彙レジストリです。
//!
//! GUI が起動時に「自分が出せるタグ」と「渡せる arg」を申告し
//! （`vocab_register`）、診断や表示フィルタはこのレジストリを見て
//! 判定します。パネルレジストリと同じくクライアントだけの概念で、
//! サーバーには持ちません。将来プラグインが独自のタグ／arg を
//! 申告する入り口も同じ登録 API です（申告元は定義の `source`）。
//!
//! 変化通知は持ちません。診断は開いたときに読み、表示フィルタは
//! 列挙のたびに読むため、キャッシュした表示を更新する必要が
//! ないからです。

use std::{collections::HashMap, sync::RwLock};

use esotereel_lib::util::result::{EsotereelError, LockExt};

/// C ABI 側が変換に使う型の再エクスポートです。
pub use esotereel_lib::vocab::{ActionArgDefinition, ContextTagDefinition};

use crate::{error::TypedResult, state::ClientState};

/// 登録済み語彙の集合です。登録順を保持し、同じ名前の再登録は
/// 定義を差し替えて順序は変えません。
#[derive(Debug, Default)]
pub struct VocabRegistry {
    tags: Vec<ContextTagDefinition>,
    tag_index: HashMap<String, usize>,
    args: Vec<ActionArgDefinition>,
    arg_index: HashMap<String, usize>,
}

impl VocabRegistry {
    pub fn register(&mut self, tags: Vec<ContextTagDefinition>, args: Vec<ActionArgDefinition>) {
        for tag in tags {
            match self.tag_index.get(&tag.name) {
                Some(&position) => self.tags[position] = tag,
                None => {
                    self.tag_index.insert(tag.name.clone(), self.tags.len());
                    self.tags.push(tag);
                }
            }
        }
        for arg in args {
            match self.arg_index.get(&arg.name) {
                Some(&position) => self.args[position] = arg,
                None => {
                    self.arg_index.insert(arg.name.clone(), self.args.len());
                    self.args.push(arg);
                }
            }
        }
    }

    /// 出す側が申告しているタグかです。
    pub fn has_tag(&self, name: &str) -> bool {
        self.tag_index.contains_key(name)
    }

    pub fn tags(&self) -> &[ContextTagDefinition] {
        &self.tags
    }

    /// 引数名から定義を解決します。出す側に無ければ `None` です。
    pub fn resolve_arg(&self, name: &str) -> Option<&ActionArgDefinition> {
        self.arg_index
            .get(name)
            .map(|&position| &self.args[position])
    }

    pub fn args(&self) -> &[ActionArgDefinition] {
        &self.args
    }
}

impl ClientState {
    /// GUI が出せるタグと渡せる arg を申告します（一方向の申告）。
    pub fn vocab_register(
        &self,
        tags: Vec<ContextTagDefinition>,
        args: Vec<ActionArgDefinition>,
    ) -> Result<(), EsotereelError> {
        let mut registry = self.vocab.write_or_err().typed()?;
        registry.register(tags, args);
        Ok(())
    }

    /// 登録済みタグ定義を登録順で返します。
    pub fn vocab_tags(&self) -> Result<Vec<ContextTagDefinition>, EsotereelError> {
        let registry = self.vocab.read_or_err().typed()?;
        Ok(registry.tags().to_vec())
    }

    /// 登録済み arg 定義を登録順で返します。
    pub fn vocab_args(&self) -> Result<Vec<ActionArgDefinition>, EsotereelError> {
        let registry = self.vocab.read_or_err().typed()?;
        Ok(registry.args().to_vec())
    }
}

pub type SharedVocabRegistry = RwLock<VocabRegistry>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn tag(name: &str) -> ContextTagDefinition {
        ContextTagDefinition {
            name: name.to_string(),
            source: "gui".to_string(),
        }
    }

    fn arg(name: &str, tags: &[&str]) -> ActionArgDefinition {
        ActionArgDefinition {
            name: name.to_string(),
            source: "gui".to_string(),
            supplied_when_tags: tags.iter().map(|tag| tag.to_string()).collect(),
            supplied_in_placements: Vec::new(),
        }
    }

    #[test]
    fn registry_registers_and_replaces_in_place() {
        let mut registry = VocabRegistry::default();
        registry.register(
            vec![tag("clip"), tag("empty")],
            vec![arg("clip", &["clip"])],
        );
        // 同じ名前の再登録は差し替えで、順序は変わらない。
        registry.register(vec![tag("clip")], vec![arg("clip", &["clip", "layer"])]);

        let names: Vec<&str> = registry
            .tags()
            .iter()
            .map(|tag| tag.name.as_str())
            .collect();
        assert_eq!(names, ["clip", "empty"]);
        assert!(registry.has_tag("clip"));
        assert!(!registry.has_tag("clpi"));
        let clip = registry.resolve_arg("clip").unwrap();
        assert_eq!(clip.supplied_when_tags, ["clip", "layer"]);
        assert!(registry.resolve_arg("nope").is_none());
    }

    #[test]
    fn arg_suppliable_follows_declared_tags_and_placements() {
        let clip = arg("clip", &["clip"]);
        let tags: HashSet<String> = ["clip".to_string()].into();
        assert!(clip.is_suppliable(&tags, "timeline_context"));
        assert!(!clip.is_suppliable(&HashSet::new(), "timeline_context"));

        let mut time = arg("time", &[]);
        time.supplied_in_placements = vec!["timeline_context".to_string()];
        assert!(time.is_suppliable(&HashSet::new(), "timeline_context"));
        assert!(!time.is_suppliable(&HashSet::new(), "assets_context"));
    }
}

//! タグ／arg 語彙レジストリ（クライアントのみ、サーバーなし）
//! GUI 起動時に出せるタグ／渡せる arg を `vocab_register` で申告、診断・表示フィルタはこれを見て判定
//! プラグイン申告も同じ登録 API（申告元は定義の `source`）
//! 変化通知なし: 診断は開くとき、表示フィルタは列挙のたびに読むため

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
#[path = "../tests/unit/vocab_tests.rs"]
mod tests;

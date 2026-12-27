//! プラグインスコープ下の識別子（`NamespacedID`）です。

use std::borrow::Cow;

use rkyv::{Archive, CheckBytes, with::AsOwned};

use crate::util::result::EsotereelError;

/// プラグインスコープ下の識別子を表す名前空間付き ID です。
///
/// 形式は `plugin_id:local_id`（例: `std:video`）。プラグイン間で ID が衝突しないよう、
/// プラグイン ID とローカル ID の組み合わせで一意性を保証します。
///
/// プロパティ ID やコンポーネント ID など、システム内の識別子はすべてこの型を介して
/// 表現し、ハードコードされたリテラル ID を使用しないこと（AGENTS.md 第9条）。
#[derive(Archive, rkyv::Deserialize, rkyv::Serialize, serde::Serialize, Debug, Clone)]
pub struct NamespacedID {
    /// "plugin_id:local_id"
    #[with(AsOwned)]
    full: Cow<'static, str>,
    /// byte length of plugin_id（full[split] == ':'）
    split: u16,
}

impl NamespacedID {
    /// `plugin_id:local_id` 形式の新しい `NamespacedID` を作成します。
    ///
    /// case は Rust のクレート名の慣習に合わせます。`plugin_id` は
    /// パッケージ名相当で kebab-case（小文字・数字・`-`）、`local_id` は
    /// モジュールパス相当で snake_case（小文字・数字・`_`、階層は `.` と
    /// `:`）です。大文字は使えません。
    /// 不正な場合は panicになります
    pub const fn from_static(full: &'static str, split: usize) -> Self {
        if !Self::is_valid_full(full, split) {
            panic!("invalid NamespacedID");
        }
        Self {
            full: Cow::Borrowed(full),
            split: split as u16,
        }
    }

    /// `plugin_id:local_id` 形式の新しい `NamespacedID` を作成します。
    ///
    /// case の規則は `from_static` と同じです（`plugin_id` は kebab-case、
    /// `local_id` は snake_case、大文字不可）。
    /// 不正な場合は `InvalidInput` エラーを返します。
    pub fn new(plugin_id: &str, local_id: &str) -> Result<Self, EsotereelError> {
        let full = format!("{plugin_id}:{local_id}");
        if !Self::is_valid_full(&full, plugin_id.len()) {
            return Err(EsotereelError::InvalidInput(format!(
                "invalid id: {plugin_id}:{local_id} (plugin_id must be kebab-case, \
                 local_id must be snake_case, lowercase only)"
            )));
        }
        Ok(Self {
            full: Cow::Owned(full),
            split: plugin_id.len() as u16,
        })
    }

    /// パッケージ名相当の kebab-case（小文字・数字・`-`）。
    const fn is_valid_plugin_id(b: &[u8]) -> bool {
        const_regex::match_regex!(r"^[a-z0-9-]+$", b)
    }

    /// モジュールパス相当の snake_case（小文字・数字・`_`、階層は `.` と `:`）。
    const fn is_valid_local_id(b: &[u8]) -> bool {
        const_regex::match_regex!(r"^[a-z0-9_.:]+$", b)
    }

    const fn is_valid_full(full: &str, split: usize) -> bool {
        let b = full.as_bytes();
        if split > u16::MAX as usize || split >= b.len() || b[split] != b':' {
            return false;
        }
        let (plugin, rest) = b.split_at(split);
        let (_colon, local) = rest.split_at(1);
        Self::is_valid_plugin_id(plugin) && Self::is_valid_local_id(local)
    }

    /// `plugin_id:local_id` 形式の文字列をパースして `NamespacedID` を作成します。
    ///
    /// `:` 区切りがなければエラーとなります。各節は `new` と同じ検証を通る
    /// 必要があり、空の節や不正な文字を含む ID はエラーとなります。
    pub fn parse(full: &str) -> Result<Self, EsotereelError> {
        let (plugin_id, local_id) = full.split_once(':').ok_or_else(|| {
            EsotereelError::InvalidInput(format!("invalid namespaced id (missing ':'): {full}"))
        })?;
        Self::new(plugin_id, local_id).map_err(|error| {
            EsotereelError::InvalidInput(format!("invalid namespaced id: {full}: {error}"))
        })
    }

    /// `plugin:local` 形式、またはプラグイン下のローカル ID を解決します。
    pub fn resolve(value: &str, plugin_id: &str) -> Result<Self, EsotereelError> {
        if value.contains(':') {
            Self::parse(value)
        } else {
            Self::new(plugin_id, value)
        }
    }

    /// フル ID 文字列（`plugin_id:local_id`）を返します。
    pub fn full(&self) -> &str {
        &self.full
    }

    /// プラグイン識別子を返します。
    pub fn plugin_id(&self) -> &str {
        &self.full[..self.split as usize]
    }

    /// プラグイン内部のローカル識別子を返します。
    pub fn local_id(&self) -> &str {
        &self.full[self.split as usize + 1..]
    }
}

#[macro_export]
macro_rules! namespaced_id {
    ($namespace:expr, $local:expr) => {
        $crate::plugin::NamespacedID::from_static(
            const_format::concatcp!($namespace, ":", $local),
            $namespace.len(),
        )
    };
}

impl PartialEq for NamespacedID {
    fn eq(&self, other: &Self) -> bool {
        self.full == other.full
    }
}
impl Eq for NamespacedID {}
impl std::hash::Hash for NamespacedID {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.full.hash(state);
    }
}

// rkyv builds hash-map indices using the original key, then validates and looks up
// entries using the archived key. Both types must hash and compare the same fields.
impl PartialEq for ArchivedNamespacedID {
    fn eq(&self, other: &Self) -> bool {
        self.full == other.full
    }
}
impl Eq for ArchivedNamespacedID {}
impl std::hash::Hash for ArchivedNamespacedID {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.full.hash(state);
    }
}

impl std::fmt::Display for NamespacedID {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(&self.full)
    }
}

/// serde の保存形式（`full` + `split` の構造体）は変えず、
/// デシリアライズ時に case 規則を検証します。
impl<'de> serde::Deserialize<'de> for NamespacedID {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Repr {
            full: String,
            split: u16,
        }

        let repr = Repr::deserialize(deserializer)?;
        if !Self::is_valid_full(&repr.full, repr.split as usize) {
            return Err(serde::de::Error::custom(format!(
                "invalid namespaced id `{}` (plugin_id must be kebab-case, \
                 local_id must be snake_case, lowercase only)",
                repr.full
            )));
        }
        Ok(Self {
            full: Cow::Owned(repr.full),
            split: repr.split,
        })
    }
}

/// rkyv の検証で case 規則に反したときのエラーです。
#[derive(Debug)]
pub enum NamespacedIDCheckError<E> {
    /// `full` フィールド自体の検証エラーです。
    Full(E),
    /// case 規則（plugin は kebab、local は snake、小文字のみ）に反しています。
    InvalidCase,
}

impl<E: std::fmt::Display> std::fmt::Display for NamespacedIDCheckError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full(error) => write!(f, "{error}"),
            Self::InvalidCase => write!(
                f,
                "invalid namespaced id (plugin_id must be kebab-case, \
                 local_id must be snake_case, lowercase only)"
            ),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for NamespacedIDCheckError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Full(error) => Some(error),
            Self::InvalidCase => None,
        }
    }
}

/// derive の代わりに手書きし、フィールド検証の後に case 規則も強制します。
impl<C> CheckBytes<C> for ArchivedNamespacedID
where
    C: rkyv::validation::ArchiveContext + ?Sized,
    <C as rkyv::Fallible>::Error: std::error::Error,
{
    type Error = NamespacedIDCheckError<<rkyv::string::ArchivedString as CheckBytes<C>>::Error>;

    unsafe fn check_bytes<'a>(
        value: *const Self,
        context: &mut C,
    ) -> Result<&'a Self, Self::Error> {
        let full = unsafe {
            rkyv::string::ArchivedString::check_bytes(std::ptr::addr_of!((*value).full), context)
        }
        .map_err(NamespacedIDCheckError::Full)?;
        let split = unsafe { (*value).split } as usize;
        if !NamespacedID::is_valid_full(full.as_str(), split) {
            return Err(NamespacedIDCheckError::InvalidCase);
        }
        Ok(unsafe { &*value })
    }
}

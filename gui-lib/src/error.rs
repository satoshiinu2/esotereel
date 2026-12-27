//! 層境界でのエラー変換です。
//!
//! gui-lib の内部では `anyhow` の柔軟さを使い、FFI へ渡る公開 API の
//! 戻り値では `EsotereelError` へ変換して詳細を型のまま運びます。
//! 変換はこの境界でだけ行い、逆向き（型付き → anyhow）はしません。

use esotereel_lib::util::result::EsotereelError;

/// 内部の `anyhow::Result` を境界の型付き結果へ変換します。
pub(crate) trait TypedResult<T> {
    fn typed(self) -> Result<T, EsotereelError>;
}

impl<T> TypedResult<T> for anyhow::Result<T> {
    fn typed(self) -> Result<T, EsotereelError> {
        self.map_err(|error| EsotereelError::from_anyhow(&error))
    }
}

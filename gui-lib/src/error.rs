//! 層境界エラー変換。内部は `anyhow`、FFI へ渡る公開 API 戻り値は `EsotereelError` へ
//! 変換し詳細を型のまま保持
//! 変換はこの境界のみ、逆向き（型付き → anyhow）なし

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

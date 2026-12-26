use std::any::Any;

use esotereel_gui_lib::{EsotereelError, format_any_error};

use crate::ffi::{field_value::CFieldValue, option::FfiOption, stringview::FfiOwnedString};

#[repr(C)]
pub union FfiResultUnion<T: Copy> {
    pub ok: T,
    pub err: FfiOwnedString,
}

#[repr(C)]
pub struct FfiResult<T: Copy> {
    pub is_ok: bool,
    /// 失敗時のエラー種別コード（`EsotereelError::code`）。成功時は 0。
    /// 表示文字列をパースせずに種別で分岐するためのもの。
    pub error_kind: u32,
    /// 失敗時の扱い分類コード（`ErrorHandling::code`）。成功時は 0。
    pub error_handling: u32,
    pub value: FfiResultUnion<T>,
}

/// 内部の `anyhow::Result` を FFI 境界の型付き結果へ変換します。
/// 変換は境界でだけ行い、逆向き（型付き → anyhow）はしません。
pub trait TypedResult<T> {
    fn typed(self) -> Result<T, EsotereelError>;
}

impl<T> TypedResult<T> for anyhow::Result<T> {
    fn typed(self) -> Result<T, EsotereelError> {
        self.map_err(|error| EsotereelError::from_anyhow(&error))
    }
}

impl<T: Copy> FfiResult<T> {
    pub fn ok(val: T) -> Self {
        Self {
            is_ok: true,
            error_kind: 0,
            error_handling: 0,
            value: FfiResultUnion { ok: val },
        }
    }

    /// 型付きエラーをそのまま受けます。種別・分類は型から直接取り、
    /// 表示文字列は最後の段で生成します。
    pub fn err(e: EsotereelError) -> Self {
        let str = FfiOwnedString::from_string(e.to_string());
        Self {
            is_ok: false,
            error_kind: e.code(),
            error_handling: e.handling().code(),
            value: FfiResultUnion { err: str },
        }
    }

    pub fn err_panic(msg: Box<dyn Any + Send>) -> Self {
        let panic = EsotereelError::Panic(format_any_error(msg));
        let str = FfiOwnedString::from_string(panic.to_string());

        Self {
            is_ok: false,
            error_kind: panic.code(),
            error_handling: panic.handling().code(),
            value: FfiResultUnion { err: str },
        }
    }

    pub fn from_result(r: Result<T, EsotereelError>) -> Self {
        match r {
            Ok(v) => Self::ok(v),
            Err(e) => Self::err(e),
        }
    }

    pub fn from_panic_result_result(
        r: Result<Result<T, EsotereelError>, Box<dyn Any + Send>>,
    ) -> Self {
        match r {
            Ok(r) => Self::from_result(r),
            Err(e) => Self::err_panic(e),
        }
    }

    pub fn from_panic_result(r: Result<T, Box<dyn Any + Send>>) -> Self {
        match r {
            Ok(v) => Self::ok(v),
            Err(e) => Self::err_panic(e),
        }
    }
}

impl<T: Copy> FfiResult<FfiOption<T>> {
    pub fn from_panic_result_result_option<F>(
        r: Result<Result<Option<F>, EsotereelError>, Box<dyn Any + Send>>,
        mapper: impl FnOnce(Option<F>) -> FfiOption<T>,
    ) -> Self {
        match r {
            Ok(r) => Self::from_result(r.map(mapper)),
            Err(e) => Self::err_panic(e),
        }
    }
}

#[repr(C)]
pub struct FfiResultVoid {
    pub is_ok: bool,
    /// 失敗時のエラー種別コード（`EsotereelError::code`）。成功時は 0。
    pub error_kind: u32,
    /// 失敗時の扱い分類コード（`ErrorHandling::code`）。成功時は 0。
    pub error_handling: u32,
    pub err: FfiOwnedString,
}

impl FfiResultVoid {
    pub fn ok() -> Self {
        Self {
            is_ok: true,
            error_kind: 0,
            error_handling: 0,
            err: FfiOwnedString::zero(),
        }
    }

    pub fn err(e: EsotereelError) -> Self {
        let str = FfiOwnedString::from_string(e.to_string());
        Self {
            is_ok: false,
            error_kind: e.code(),
            error_handling: e.handling().code(),
            err: str,
        }
    }

    pub fn err_panic(msg: Box<dyn Any + Send>) -> Self {
        let panic = EsotereelError::Panic(format_any_error(msg));
        let str = FfiOwnedString::from_string(panic.to_string());

        Self {
            is_ok: false,
            error_kind: panic.code(),
            error_handling: panic.handling().code(),
            err: str,
        }
    }

    pub fn from_result(r: Result<(), EsotereelError>) -> Self {
        match r {
            Ok(_) => Self::ok(),
            Err(e) => Self::err(e),
        }
    }

    pub fn from_panic_result_result(
        r: Result<Result<(), EsotereelError>, Box<dyn Any + Send>>,
    ) -> Self {
        match r {
            Ok(r) => Self::from_result(r),
            Err(e) => Self::err_panic(e),
        }
    }

    pub fn from_panic_result(r: Result<(), Box<dyn Any + Send>>) -> Self {
        match r {
            Ok(_) => Self::ok(),
            Err(e) => Self::err_panic(e),
        }
    }
}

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

/// anyhow の原因チェーンから型付きエラーの種別・分類コードを取り出します。
/// 型付きエラーが無ければ Unclassified / StatusBar のコードになります。
fn error_codes(error: &anyhow::Error) -> (u32, u32) {
    let typed = EsotereelError::from_anyhow(error);
    (typed.code(), typed.handling().code())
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

    pub fn err(e: anyhow::Error) -> Self {
        let (error_kind, error_handling) = error_codes(&e);
        // {:#} で原因チェーンも含めて整形する（表示用文字列は最後の段で生成）
        let str = FfiOwnedString::from_string(format!("{:#}", e));
        Self {
            is_ok: false,
            error_kind,
            error_handling,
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

    pub fn from_result(r: anyhow::Result<T>) -> Self {
        match r {
            Ok(v) => Self::ok(v),
            Err(e) => Self::err(e),
        }
    }

    pub fn from_panic_result(r: Result<T, Box<dyn Any + Send>>) -> Self {
        match r {
            Ok(v) => Self::ok(v),
            Err(e) => Self::err_panic(e),
        }
    }

    pub fn from_panic_result_result(r: Result<anyhow::Result<T>, Box<dyn Any + Send>>) -> Self {
        match r {
            Ok(r) => Self::from_result(r),
            Err(e) => Self::err_panic(e),
        }
    }
}

impl<T: Copy> FfiResult<FfiOption<T>> {
    pub fn from_panic_result_result_option<F>(
        r: Result<anyhow::Result<Option<F>>, Box<dyn Any + Send>>,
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

    pub fn err(e: anyhow::Error) -> Self {
        let (error_kind, error_handling) = error_codes(&e);
        // {:#} で原因チェーンも含めて整形する（表示用文字列は最後の段で生成）
        let str = FfiOwnedString::from_string(format!("{:#}", e));
        Self {
            is_ok: false,
            error_kind,
            error_handling,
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

    pub fn from_result(r: anyhow::Result<()>) -> Self {
        match r {
            Ok(_) => Self::ok(),
            Err(e) => Self::err(e),
        }
    }

    pub fn from_panic_result(r: Result<(), Box<dyn Any + Send>>) -> Self {
        match r {
            Ok(_) => Self::ok(),
            Err(e) => Self::err_panic(e),
        }
    }

    pub fn from_panic_result_result(r: Result<anyhow::Result<()>, Box<dyn Any + Send>>) -> Self {
        match r {
            Ok(r) => Self::from_result(r),
            Err(e) => Self::err_panic(e),
        }
    }
}

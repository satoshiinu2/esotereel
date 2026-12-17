//! Theme file parsing FFI.
//!
//! The GUI has no TOML parser, so it hands the theme file text to
//! `theme_parse_toml` and gets back structured token/value pairs (nested
//! `[colors.timeline]` tables already flattened to dotted token names).
//! Color resolution stays in the GUI. Ownership follows the usual rules:
//! every `FfiOwnedString` must be freed with `owned_string_free`, and the
//! arrays with their `free_fn`, after the strings inside them.

use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::{
    ffi::{
        array::FfiArray,
        result::FfiResult,
        stringview::{FfiOwnedString, FfiStringView},
    },
    theme::ThemeDefinition,
};

/// One flattened color token: `timeline.clip` -> `"auto"` / `"#rrggbb"`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CThemeColor {
    pub token: FfiOwnedString,
    pub value: FfiOwnedString,
}

/// A parsed theme file. `name` / `theme_type` are empty when the file does
/// not declare them (the GUI applies its defaults then).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CTheme {
    pub name: FfiOwnedString,
    pub theme_type: FfiOwnedString,
    pub colors: FfiArray<CThemeColor>,
    /// Non-fatal parse problems for the GUI to log as warnings.
    pub warnings: FfiArray<FfiOwnedString>,
}

pub type CThemeResult = FfiResult<CTheme>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn theme_parse_toml(text: FfiStringView) -> CThemeResult {
    fn inner(text: FfiStringView) -> anyhow::Result<CTheme> {
        let definition = ThemeDefinition::parse(text.as_str()?)?;
        Ok(CTheme {
            name: FfiOwnedString::from_string(definition.name.unwrap_or_default()),
            theme_type: FfiOwnedString::from_string(definition.theme_type.unwrap_or_default()),
            colors: FfiArray::from_vec(
                definition
                    .colors
                    .into_iter()
                    .map(|(token, value)| CThemeColor {
                        token: FfiOwnedString::from_string(token),
                        value: FfiOwnedString::from_string(value),
                    })
                    .collect(),
            ),
            warnings: FfiArray::from_vec(
                definition
                    .warnings
                    .into_iter()
                    .map(FfiOwnedString::from_string)
                    .collect(),
            ),
        })
    }
    match catch_unwind(AssertUnwindSafe(|| inner(text))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

//! タグ／arg 語彙レジストリの FFI です。実装は
//! `esotereel_gui_lib::vocab` にあり、ここは C 構造体からの
//! 詰め替えだけを行います。

use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{
    EsotereelError,
    vocab::{ActionArgDefinition, ContextTagDefinition},
};

use crate::ffi::{result::FfiResultVoid, state::ClientStateHandle, stringview::FfiStringView};

/// GUI が申告する文脈タグ定義（入力用、文字列は借用）。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiContextTagDefinitionView {
    pub name: FfiStringView,
    pub source: FfiStringView,
}

/// GUI が申告するアクション引数定義（入力用、文字列は借用）。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiActionArgDefinitionView {
    pub name: FfiStringView,
    pub source: FfiStringView,
    pub supplied_when_tags: *const FfiStringView,
    pub supplied_when_tags_len: usize,
    pub supplied_in_placements: *const FfiStringView,
    pub supplied_in_placements_len: usize,
}

fn string_list(ptr: *const FfiStringView, len: usize) -> Result<Vec<String>, EsotereelError> {
    let views: &[FfiStringView] = if ptr.is_null() || len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    };
    views
        .iter()
        .map(|view| view.as_str().map(str::to_string))
        .collect()
}

/// GUI が出せるタグと渡せる arg をレジストリへ申告します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vocab_register(
    ptr_state: *const ClientStateHandle,
    tags: *const FfiContextTagDefinitionView,
    tags_len: usize,
    args: *const FfiActionArgDefinitionView,
    args_len: usize,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        tags: *const FfiContextTagDefinitionView,
        tags_len: usize,
        args: *const FfiActionArgDefinitionView,
        args_len: usize,
    ) -> Result<(), EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let state = &*state;
        let tag_views: &[FfiContextTagDefinitionView] = if tags.is_null() || tags_len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(tags, tags_len) }
        };
        let mut parsed_tags = Vec::new();
        for view in tag_views {
            parsed_tags.push(ContextTagDefinition {
                name: view.name.as_str()?.to_string(),
                source: view.source.as_str()?.to_string(),
            });
        }
        let arg_views: &[FfiActionArgDefinitionView] = if args.is_null() || args_len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(args, args_len) }
        };
        let mut parsed_args = Vec::new();
        for view in arg_views {
            parsed_args.push(ActionArgDefinition {
                name: view.name.as_str()?.to_string(),
                source: view.source.as_str()?.to_string(),
                supplied_when_tags: string_list(
                    view.supplied_when_tags,
                    view.supplied_when_tags_len,
                )?,
                supplied_in_placements: string_list(
                    view.supplied_in_placements,
                    view.supplied_in_placements_len,
                )?,
            });
        }
        state.vocab_register(parsed_tags, parsed_args)
    }
    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, tags, tags_len, args, args_len)
    })) {
        Ok(Ok(())) => FfiResultVoid::ok(),
        Ok(Err(e)) => FfiResultVoid::err(e),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

use esotereel_gui_lib::Project;

pub(crate) use esotereel_gui_lib::logger::log_if_panicked;

pub mod actions;
pub mod array;
pub mod arrayview;
pub mod clip_drag;
pub mod commands;
pub mod debug_streams;
pub mod field_value;
pub mod internalserver;
pub mod logger;
pub mod option;
pub mod panels;
pub mod permissions;
pub mod project;
pub mod project_files;
pub mod render;
pub mod requests;
pub mod result;
pub mod settings;
pub mod state;
pub mod stringview;
pub mod vocab;
pub mod wgpuutil;

pub type OnServerReadyFn = extern "C" fn(bool);

pub type ProjectGuard<'a> = std::sync::RwLockReadGuard<'a, Option<Project>>;

#[macro_export]
macro_rules! ffi_fn {
    // Option版のアームを先に書く(マッチ優先順位のため)
    (
        $(#[$meta:meta])*
        fn $name:ident($($arg:ident: $arg_ty:ty),* $(,)?) -> Result<Option<$ret:ty>, EsotereelError> $body:block
    ) => {
        $(#[$meta])*
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name($($arg: $arg_ty),*) -> FfiResult<FfiOption<$ret>> {
            fn inner($($arg: $arg_ty),*) -> Result<Option<$ret>, EsotereelError> {
                $body
            }
            FfiResult::from_result(unsafe { inner($($arg),*) }.map(FfiOption::from))
        }
    };

    // vec
    (
        $(#[$meta:meta])*
        fn $name:ident($($arg:ident: $arg_ty:ty),* $(,)?) -> Result<Vec<$ret:ty>, EsotereelError> $body:block
    ) => {
        $(#[$meta])*
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name($($arg: $arg_ty),*) -> FfiResult<FfiArray<$ret>> {
            fn inner($($arg: $arg_ty),*) -> Result<Vec<$ret>, EsotereelError> {
                $body
            }
            FfiResult::from_result(unsafe { inner($($arg),*) }.map(FfiArray::from))
        }
    };

    // 通常版
    (
        $(#[$meta:meta])*
        fn $name:ident($($arg:ident: $arg_ty:ty),* $(,)?) -> Result<$ret:ty, EsotereelError> $body:block
    ) => {
        $(#[$meta])*
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name($($arg: $arg_ty),*) -> FfiResult<$ret> {
            fn inner($($arg: $arg_ty),*) -> Result<$ret, EsotereelError> {
                $body
            }
            FfiResult::from_result(unsafe { inner($($arg),*) })
        }
    };
}

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::Arc,
};

use esotereel_gui_lib::EsotereelError;

use crate::ffi::{result::FfiResultVoid, state::ClientStateHandle, stringview::FfiStringView};

pub type OnServerReadyCFn = extern "C" fn(bool, FfiStringView); // 起動成功したか

#[unsafe(no_mangle)]
pub extern "C" fn internal_server_start(
    ptr_state: *const ClientStateHandle,
    addr: FfiStringView,
    on_server_ready: OnServerReadyCFn,
    std_plugin_dir: FfiStringView,
    working_dir: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        addr: FfiStringView,
        on_server_ready: OnServerReadyCFn,
        std_plugin_dir: FfiStringView,
        working_dir: FfiStringView,
    ) -> Result<(), EsotereelError> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()));
        }

        let state = ClientStateHandle::from_ptr(ptr_state);
        let addr = addr.as_str()?.to_string();
        let std_plugin_dir = std_plugin_dir
            .as_str()
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let working_dir = working_dir
            .as_str()
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let on_server_ready = Arc::new(move |result: bool, addr: &str| {
            on_server_ready(result, FfiStringView::from_str(addr));
        });

        state.start_internal_server(addr, on_server_ready, std_plugin_dir, working_dir);
        Ok(())
    }

    FfiResultVoid::from_panic_result_result(catch_unwind(AssertUnwindSafe(|| {
        inner(
            ptr_state,
            addr,
            on_server_ready,
            std_plugin_dir,
            working_dir,
        )
    })))
}

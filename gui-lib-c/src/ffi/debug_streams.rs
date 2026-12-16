use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::ResourceId;

use crate::ffi::{log_if_panicked, state::ClientStateHandle};

#[unsafe(no_mangle)]
pub extern "C" fn debug_streams_get_resources_arr_size(
    ptr_state: *const ClientStateHandle,
) -> usize {
    match catch_unwind(AssertUnwindSafe(|| {
        if ptr_state.is_null() {
            return 0;
        }
        ClientStateHandle::from_ptr(ptr_state)
            .debug_stream_resource_ids()
            .len()
    })) {
        Ok(size) => size,
        Err(panic) => {
            log_if_panicked(Err::<(), _>(panic), "debug_streams_get_resources_arr_size");
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn debug_streams_write_resources_arr(
    ptr_state: *const ClientStateHandle,
    ptr_out_arr: *mut u32,
    safety_size: usize,
) -> bool {
    match catch_unwind(AssertUnwindSafe(|| {
        if ptr_state.is_null() {
            return false;
        }
        let ids = ClientStateHandle::from_ptr(ptr_state).debug_stream_resource_ids();
        if ptr_out_arr.is_null() && safety_size != 0 {
            return false;
        }
        if safety_size < ids.len() {
            return false;
        }
        for (i, key) in ids.into_iter().enumerate() {
            unsafe {
                *ptr_out_arr.add(i) = key;
            }
        }
        true
    })) {
        Ok(written) => written,
        Err(panic) => {
            log_if_panicked(Err::<(), _>(panic), "debug_streams_write_resources_arr");
            false
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn debug_streams_get_loaded_streams_sec_arr_size(
    ptr_state: *const ClientStateHandle,
    resource_id: ResourceId,
) -> usize {
    match catch_unwind(AssertUnwindSafe(|| {
        if ptr_state.is_null() {
            return 0;
        }
        ClientStateHandle::from_ptr(ptr_state)
            .debug_loaded_stream_secs(resource_id)
            .map_or(0, |secs| secs.len())
    })) {
        Ok(size) => size,
        Err(panic) => {
            log_if_panicked(
                Err::<(), _>(panic),
                "debug_streams_get_loaded_streams_sec_arr_size",
            );
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn debug_streams_write_loaded_streams_sec_arr(
    ptr_state: *const ClientStateHandle,
    resource_id: ResourceId,
    ptr_out_arr: *mut f64,
    safety_size: usize,
) -> bool {
    match catch_unwind(AssertUnwindSafe(|| {
        if ptr_state.is_null() {
            return false;
        }
        let Some(secs) =
            ClientStateHandle::from_ptr(ptr_state).debug_loaded_stream_secs(resource_id)
        else {
            return false;
        };
        if ptr_out_arr.is_null() && safety_size != 0 {
            return false;
        }
        if safety_size < secs.len() {
            return false;
        }
        for (i, sec) in secs.into_iter().enumerate() {
            unsafe {
                *ptr_out_arr.add(i) = sec;
            }
        }
        true
    })) {
        Ok(written) => written,
        Err(panic) => {
            log_if_panicked(
                Err::<(), _>(panic),
                "debug_streams_write_loaded_streams_sec_arr",
            );
            false
        }
    }
}

use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{
    Clip, ClipId, TimelineTick,
    project_query::{clip_duration, clip_id, clip_position},
};

use crate::ffi::log_if_panicked;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_id(ptr: *const Clip) -> ClipId {
    match catch_unwind(AssertUnwindSafe(|| {
        if ptr.is_null() {
            return 0;
        }
        clip_id(unsafe { &*ptr })
    })) {
        Ok(id) => id,
        Err(panic) => {
            log_if_panicked(Err::<(), _>(panic), "clip_get_id");
            0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_position(ptr: *const Clip) -> TimelineTick {
    match catch_unwind(AssertUnwindSafe(|| {
        if ptr.is_null() {
            return 0;
        }
        clip_position(unsafe { &*ptr })
    })) {
        Ok(position) => position,
        Err(panic) => {
            log_if_panicked(Err::<(), _>(panic), "clip_get_position");
            0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_duration(ptr: *const Clip) -> TimelineTick {
    match catch_unwind(AssertUnwindSafe(|| {
        if ptr.is_null() {
            return 0;
        }
        clip_duration(unsafe { &*ptr })
    })) {
        Ok(duration) => duration,
        Err(panic) => {
            log_if_panicked(Err::<(), _>(panic), "clip_get_duration");
            0
        }
    }
}

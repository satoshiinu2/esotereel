use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_lib::project::{Clip, TimelineTick, ids::ClipId};

use crate::ffi::log_if_panicked;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clip_get_id(ptr: *const Clip) -> ClipId {
    match catch_unwind(AssertUnwindSafe(|| {
        if ptr.is_null() {
            return 0;
        }
        let clip = unsafe { &*ptr };
        clip.id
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
        let clip = unsafe { &*ptr };
        clip.position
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
        let clip = unsafe { &*ptr };
        clip.duration
    })) {
        Ok(duration) => duration,
        Err(panic) => {
            log_if_panicked(Err::<(), _>(panic), "clip_get_duration");
            0
        }
    }
}

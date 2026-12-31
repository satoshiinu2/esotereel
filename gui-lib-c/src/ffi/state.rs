use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, RwLock, RwLockReadGuard},
};

use esotereel_gui_lib::{EsotereelError, Project, state::ClientState};

use crate::{
    GuiCallbacks,
    ffi::{
        result::{FfiResult, FfiResultVoid},
        stringview::FfiStringView,
    },
};

pub struct ClientStateHandle(pub Arc<ClientState>);
pub type OptionProject = Option<Project>;

impl ClientStateHandle {
    pub fn checked_from_ptr(
        ptr_state: *const ClientStateHandle,
    ) -> Result<Arc<ClientState>, EsotereelError> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        Ok(Self::from_ptr(ptr_state))
    }

    pub fn from_ptr(ptr_state: *const ClientStateHandle) -> Arc<ClientState> {
        let raw = ptr_state as *const ClientState;
        unsafe {
            Arc::increment_strong_count(raw);
            Arc::from_raw(raw)
        }
    }
}

impl std::ops::Deref for ClientStateHandle {
    type Target = Arc<ClientState>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// out_state 出力パラメータを廃止し、生成したポインタ自体を戻り値として返す形に変更。
pub type ClientStateNewResult = FfiResult<*const ClientStateHandle>;

#[unsafe(no_mangle)]
pub extern "C" fn client_state_new(
    callbacks: GuiCallbacks,
    std_plugin_dir: FfiStringView,
    working_dir: FfiStringView,
) -> ClientStateNewResult {
    fn inner(
        callbacks: GuiCallbacks,
        std_plugin_dir: FfiStringView,
        working_dir: FfiStringView,
    ) -> Result<*const ClientStateHandle, EsotereelError> {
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

        let state = ClientState::create(callbacks.into(), std_plugin_dir, working_dir);
        Ok(Arc::into_raw(state) as *const ClientStateHandle)
    }

    match catch_unwind(AssertUnwindSafe(|| {
        inner(callbacks, std_plugin_dir, working_dir)
    })) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn client_state_bootstrap(ptr_state: *const ClientStateHandle) -> FfiResultVoid {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<(), EsotereelError> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        ClientStateHandle::from_ptr(ptr_state).bootstrap();
        Ok(())
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn client_state_network_run(
    ptr_state: *const ClientStateHandle,
    addr: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        addr: FfiStringView,
    ) -> Result<(), EsotereelError> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        let addr = addr.as_str()?.to_string();
        ClientStateHandle::from_ptr(ptr_state).network_run(addr);
        Ok(())
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, addr))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn client_state_disconnect(
    ptr_state: *const ClientStateHandle,
    clear_local_token: bool,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        clear_local_token: bool,
    ) -> Result<(), EsotereelError> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        ClientStateHandle::from_ptr(ptr_state).disconnect(clear_local_token);
        Ok(())
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, clear_local_token))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn client_state_drop(ptr_state: *const ClientStateHandle) -> FfiResultVoid {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<(), EsotereelError> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        let raw = ptr_state as *const ClientState;
        let _ = unsafe { Arc::from_raw(raw) };
        Ok(())
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// バックグラウンドスレッドで発生した非同期エラーを取得・クリアする。
/// C++ 側は bootstrap / network_run の後でこれを呼び出し、初期化失敗を検知できる。
pub type ClientStateTakeErrorResult = FfiResultVoid;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn client_state_take_error(
    ptr_state: *const ClientStateHandle,
) -> ClientStateTakeErrorResult {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<(), EsotereelError> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        ClientStateHandle::from_ptr(ptr_state).take_async_error()
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(())) => FfiResultVoid::ok(),
        Ok(Err(e)) => FfiResultVoid::err(e),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// プレビュー変化世代（再描画判定用、null は 0）
#[unsafe(no_mangle)]
pub unsafe extern "C" fn client_state_preview_generation(
    ptr_state: *const ClientStateHandle,
) -> u64 {
    if ptr_state.is_null() {
        return 0;
    }
    ClientStateHandle::from_ptr(ptr_state).preview_generation()
}

// Opaque pointer for C++ - hides the actual guard type
#[repr(C)]
pub struct ProjectReadGuard {
    _private: [u8; 0], // opaque - size and alignment are flexible
}

struct ProjectReadGuardInner {
    // フィールドの宣言順に drop される。先にガードを解放し、その後で
    // RwLock 本体への最後の参照を手放すため、この順序にすること。
    _guard: RwLockReadGuard<'static, OptionProject>,
    // ガードが指す RwLock 自体を生かし続けるための所有権。
    // これが無いと、ClientState が先に破棄された場合に RwLock が解放され、
    // C++ 側が保持中のガード経由で use-after-free になる（ISSUES.md 1.1）。
    _project_arc: Arc<RwLock<OptionProject>>,
    project_ptr: *const OptionProject,
}

/// out_guard 出力パラメータを廃止し、ガードの生ポインタ自体を戻り値として返す形に変更。
pub type ProjectLockReadResult = FfiResult<*const c_void>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn client_state_project_lock_read(
    ptr_state: *const ClientStateHandle,
) -> ProjectLockReadResult {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<*const c_void, EsotereelError> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }

        // project の Arc を取り出してから Project の read ロックを取得する。
        // 他のメンバー（settings 等）のロックを保持したまま Project を
        // 待たないこと（docs/architecture/lock-order.md）。
        let state = ClientStateHandle::from_ptr(ptr_state);
        let (project_arc, project_guard) = state.project_read_lock()?;

        let project_ptr: *const Option<Project> = &*project_guard;

        // 'static へ寿命延長が健全な理由: ガードは Box 所有で unlock 時のみ解放
        // Box が RwLock の Arc クローン（`_project_arc`）も所有し、ClientState が
        // 先に落ちても RwLock がガードより長生き
        // unlock 呼び出しは C++ 側責任
        let extended_guard = unsafe {
            std::mem::transmute::<
                RwLockReadGuard<'_, Option<Project>>,
                RwLockReadGuard<'static, Option<Project>>,
            >(project_guard)
        };

        let inner = ProjectReadGuardInner {
            _guard: extended_guard,
            _project_arc: project_arc,
            project_ptr,
        };

        let boxed_inner = Box::new(inner);
        Ok(Box::into_raw(boxed_inner) as *const c_void)
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

/// ガードをドロップ（アンロック）する関数
#[unsafe(no_mangle)]
pub unsafe extern "C" fn client_state_project_unlock_read(
    guard_ptr: *const c_void,
) -> FfiResultVoid {
    fn inner(guard_ptr: *const c_void) -> Result<(), EsotereelError> {
        if guard_ptr.is_null() {
            return Err(EsotereelError::NullPointer("guard_ptr".to_string()).into());
        }
        unsafe {
            // Cast back to inner type and drop
            let inner_ptr = guard_ptr as *mut ProjectReadGuardInner;
            drop(Box::from_raw(inner_ptr));
        }
        Ok(())
    }

    match catch_unwind(AssertUnwindSafe(|| inner(guard_ptr))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// ガードからprojectポインタを取得する関数
/// out_project 出力パラメータを廃止し、ポインタ自体を戻り値として返す形に変更。
pub type ProjectFromGuardResult = FfiResult<*const OptionProject>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn project_guard_get_project_from_guard(
    guard_ptr: *const c_void,
) -> ProjectFromGuardResult {
    fn inner(guard_ptr: *const c_void) -> Result<*const OptionProject, EsotereelError> {
        if guard_ptr.is_null() {
            return Err(EsotereelError::NullPointer("guard_ptr".to_string()).into());
        }

        let inner = unsafe { &*(guard_ptr as *const ProjectReadGuardInner) };
        Ok(inner.project_ptr)
    }

    match catch_unwind(AssertUnwindSafe(|| inner(guard_ptr))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn client_state_log_directories_info(
    ptr_state: *const ClientStateHandle,
) -> FfiResultVoid {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<(), EsotereelError> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        ClientStateHandle::from_ptr(ptr_state).log_directories_info();
        Ok(())
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

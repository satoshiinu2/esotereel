//! 接続権限の FFI。型のまま運ぶ（parseless）。

use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{ClientId, EsotereelError, PermissionLevel};

use crate::ffi::{
    array::FfiArray,
    option::FfiOption,
    result::{FfiResult, FfiResultVoid},
    state::ClientStateHandle,
};

/// `PermissionLevel` の C 表現。
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CPermissionLevel {
    Visitor = 0,
    Member = 1,
    Operator = 2,
    Host = 3,
}

impl From<PermissionLevel> for CPermissionLevel {
    fn from(level: PermissionLevel) -> Self {
        match level {
            PermissionLevel::Visitor => CPermissionLevel::Visitor,
            PermissionLevel::Member => CPermissionLevel::Member,
            PermissionLevel::Operator => CPermissionLevel::Operator,
            PermissionLevel::Host => CPermissionLevel::Host,
        }
    }
}

impl From<CPermissionLevel> for PermissionLevel {
    fn from(level: CPermissionLevel) -> Self {
        match level {
            CPermissionLevel::Visitor => PermissionLevel::Visitor,
            CPermissionLevel::Member => PermissionLevel::Member,
            CPermissionLevel::Operator => PermissionLevel::Operator,
            CPermissionLevel::Host => PermissionLevel::Host,
        }
    }
}

/// 自分の接続情報。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CConnectionInfo {
    pub client_id: FfiOption<ClientId>,
    pub level: CPermissionLevel,
    pub is_local: bool,
}

/// 接続1件分。昇格 UI 用。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CClientInfo {
    pub client_id: ClientId,
    pub level: CPermissionLevel,
    pub is_local: bool,
}

pub type CConnectionInfoResult = FfiResult<CConnectionInfo>;
pub type CClientInfoArrayResult = FfiResult<FfiArray<CClientInfo>>;

#[unsafe(no_mangle)]
pub extern "C" fn req_project_all(ptr_state: *const ClientStateHandle) -> FfiResultVoid {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.req_project_all();
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn req_set_client_level(
    ptr_state: *const ClientStateHandle,
    client_id: ClientId,
    level: CPermissionLevel,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        client_id: ClientId,
        level: CPermissionLevel,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .req_set_client_level(client_id, level.into());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, client_id, level))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn req_set_default_level(
    ptr_state: *const ClientStateHandle,
    level: CPermissionLevel,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        level: CPermissionLevel,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.req_set_default_level(level.into());
        Ok(())
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, level))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn client_connection_info(
    ptr_state: *const ClientStateHandle,
) -> CConnectionInfoResult {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<CConnectionInfo, EsotereelError> {
        let info = ClientStateHandle::checked_from_ptr(ptr_state)?.connection_info();
        Ok(CConnectionInfo {
            client_id: FfiOption::from(info.client_id),
            level: info.level.into(),
            is_local: info.is_local,
        })
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn client_list(ptr_state: *const ClientStateHandle) -> CClientInfoArrayResult {
    fn inner(ptr_state: *const ClientStateHandle) -> Result<FfiArray<CClientInfo>, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let clients = state
            .client_list
            .lock()
            .map(|list| list.clone())
            .unwrap_or_default();
        Ok(FfiArray::from(
            clients
                .into_iter()
                .map(|info| CClientInfo {
                    client_id: info.client_id,
                    level: info.level.into(),
                    is_local: info.is_local,
                })
                .collect::<Vec<_>>(),
        ))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

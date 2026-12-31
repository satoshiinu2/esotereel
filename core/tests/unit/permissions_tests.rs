use super::*;

use std::sync::Arc;

use esotereel_lib::dirs::Directories;
use esotereel_lib::requests::Request;

fn state_with_config(tag: &str, config: SessionConfig) -> Arc<ServerState> {
    let working_dir = std::env::temp_dir().join(format!(
        "esotereel-permissions-test-{}-{tag}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&working_dir);
    Arc::new(
        ServerState::new(Directories::new(None, Some(working_dir)), None)
            .with_session_config(config),
    )
}

fn authorize_request(
    state: &ServerState,
    client_id: ClientId,
    request: &Request,
) -> Result<ClientSession, EsotereelError> {
    let bytes = rkyv::to_bytes::<_, 1024>(request).unwrap();
    let archived = rkyv::check_archived_root::<Request>(&bytes).unwrap();
    authorize(state, client_id, archived)
}

/// 挨拶の契約: トークン一致だけが Local＋Host、無しは参加時デフォルト、
/// 合わないトークンは切断（Remote へ落とさない）。
#[test]
fn greet_grants_local_only_with_matching_token() {
    let state = state_with_config(
        "greet",
        SessionConfig {
            local_token: Some("secret".to_string()),
            ..SessionConfig::default()
        },
    );

    state.register_pending_client(1);
    let session = greet(&state, 1, Some("secret")).unwrap();
    assert!(session.is_local);
    assert_eq!(session.level, PermissionLevel::Host);

    state.register_pending_client(2);
    let session = greet(&state, 2, None).unwrap();
    assert!(!session.is_local);
    assert_eq!(session.level, PermissionLevel::Visitor);

    state.register_pending_client(3);
    assert!(matches!(
        greet(&state, 3, Some("wrong")),
        Err(EsotereelError::AuthFailed(_))
    ));

    // Hello 前のリクエストと二重 Hello は認証失敗
    state.register_pending_client(4);
    assert!(matches!(
        authorize_request(&state, 4, &Request::ProjectAll),
        Err(EsotereelError::AuthFailed(_))
    ));
    assert!(matches!(
        greet(&state, 1, Some("secret")),
        Err(EsotereelError::AuthFailed(_))
    ));
}

/// 信頼 LAN 留保: 参加時デフォルトはメンバーにできるが、
/// Host にはならない（Local 専用）。
#[test]
fn remote_default_level_is_clamped_below_host() {
    let state = state_with_config(
        "default-member",
        SessionConfig {
            default_level: PermissionLevel::Member,
            ..SessionConfig::default()
        },
    );
    state.register_pending_client(1);
    assert_eq!(
        greet(&state, 1, None).unwrap().level,
        PermissionLevel::Member
    );

    let state = state_with_config(
        "default-host",
        SessionConfig {
            default_level: PermissionLevel::Host,
            ..SessionConfig::default()
        },
    );
    state.register_pending_client(1);
    assert_eq!(
        greet(&state, 1, None).unwrap().level,
        PermissionLevel::Operator
    );
}

/// 両軸検査の契約: パス系は Operator でも Local でなければ拒否され、
/// 現在のプロジェクトを捨てる操作は ADMIN のみ、閲覧は Visitor でも通る。
#[test]
fn authorize_checks_both_axes() {
    let state = state_with_config("axes", SessionConfig::default());
    state.admit_client(1, PermissionLevel::Visitor, false);
    state.admit_client(2, PermissionLevel::Member, false);
    state.admit_client(3, PermissionLevel::Operator, false);
    state.admit_client(4, PermissionLevel::Host, true);

    // 閲覧は全員可
    for client_id in [1, 2, 3, 4] {
        assert!(authorize_request(&state, client_id, &Request::ProjectAll).is_ok());
    }
    // 編集はメンバー以上
    let undo = Request::Undo { timeline_id: 0 };
    assert!(matches!(
        authorize_request(&state, 1, &undo),
        Err(EsotereelError::PermissionDenied { missing }) if missing.contains(Capability::EDIT)
    ));
    assert!(authorize_request(&state, 2, &undo).is_ok());
    // プロジェクト保存（パス無し）はオペレーター以上
    let save = Request::SaveProject { overwrite: false };
    assert!(authorize_request(&state, 2, &save).is_err());
    assert!(authorize_request(&state, 3, &save).is_ok());
    // 現在のプロジェクトを捨てる操作は ADMIN（Host）のみ。
    // オペレーターでも拒否される
    for discard in [
        Request::NewProject {
            defaults: esotereel_lib::project::NewTimelineDefaults::default(),
        },
        Request::RestoreAutosaveGeneration {
            generation_id: "generation".to_string(),
        },
    ] {
        assert!(matches!(
            authorize_request(&state, 3, &discard),
            Err(EsotereelError::PermissionDenied { missing })
                if missing.contains(Capability::ADMIN)
        ));
        assert!(authorize_request(&state, 4, &discard).is_ok());
    }
    // パス系はオペレーターでも Local でなければ拒否。
    // 開く操作は捨てる操作でもあるので ADMIN も不足する
    let open = Request::OpenProject {
        path: "/tmp/project".to_string(),
        backup: false,
    };
    assert!(matches!(
        authorize_request(&state, 3, &open),
        Err(EsotereelError::PermissionDenied { missing })
            if missing.contains(Capability::LOCAL_FS)
                && missing.contains(Capability::ADMIN)
    ));
    assert!(authorize_request(&state, 4, &open).is_ok());
    // 昇格は ADMIN（Host）のみ
    let promote = Request::SetClientLevel {
        client_id: 1,
        level: PermissionLevel::Member,
    };
    assert!(authorize_request(&state, 3, &promote).is_err());
    assert!(authorize_request(&state, 4, &promote).is_ok());
}

/// 昇格の契約: ADMIN の SetClientLevel でレベルが変わり、
/// Host 化と Local 接続の降格はできない。
#[test]
fn set_client_level_promotes_remote_client() {
    let state = state_with_config("promote", SessionConfig::default());
    state.admit_client(1, PermissionLevel::Host, true);
    state.admit_client(2, PermissionLevel::Visitor, false);

    let send = |client_id: ClientId, request: Request| {
        let bytes = rkyv::to_bytes::<_, 1024>(&request).unwrap();
        let archived = rkyv::check_archived_root::<Request>(&bytes).unwrap();
        crate::requests::on_request_receive(archived, client_id, &state).unwrap();
    };

    // Visitor 自身の昇格要求は拒否され、レベルは変わらない
    send(
        2,
        Request::SetClientLevel {
            client_id: 2,
            level: PermissionLevel::Operator,
        },
    );
    assert_eq!(
        state.client_session(2).unwrap().level,
        PermissionLevel::Visitor
    );

    send(
        1,
        Request::SetClientLevel {
            client_id: 2,
            level: PermissionLevel::Member,
        },
    );
    assert_eq!(
        state.client_session(2).unwrap().level,
        PermissionLevel::Member
    );

    // Host 化は不可、Local の降格も不可
    send(
        1,
        Request::SetClientLevel {
            client_id: 2,
            level: PermissionLevel::Host,
        },
    );
    assert_eq!(
        state.client_session(2).unwrap().level,
        PermissionLevel::Member
    );
    send(
        1,
        Request::SetClientLevel {
            client_id: 1,
            level: PermissionLevel::Visitor,
        },
    );
    assert_eq!(
        state.client_session(1).unwrap().level,
        PermissionLevel::Host
    );
}

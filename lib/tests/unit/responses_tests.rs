use super::*;
use crate::util::result::{ErrorHandling, EsotereelError, FailedOperation, IoFailureKind};
use anyhow::Context as _;

#[test]
fn failed_response_round_trips_error_variants() {
    let asset_id = uuid::Uuid::new_v4();
    let responses = [
        Response::Failed {
            error: EsotereelError::AssetImportFailed {
                asset_id,
                reason: Box::new(EsotereelError::Unclassified("upload rejected".to_string())),
            },
        },
        Response::Failed {
            error: EsotereelError::OperationFailed {
                operation: FailedOperation::RenameAsset,
                reason: Box::new(EsotereelError::AssetNotFound(asset_id)),
            },
        },
        Response::Failed {
            error: EsotereelError::AssetNotFound(asset_id),
        },
        Response::Failed {
            error: EsotereelError::InvalidAssetId("not-a-uuid".to_string()),
        },
        Response::Failed {
            error: EsotereelError::ClipKindSelectionRequired {
                asset_id,
                path: "/tmp/song.mp3".to_string(),
                add_clip: crate::requests::AddClipFromAsset {
                    timeline_id: 1,
                    layer_id: 2,
                    position: 30,
                    duration: 50,
                    kind_id: None,
                    fit_to_screen: false,
                    kind_overrides: Vec::new(),
                    kind_order: Vec::new(),
                },
                candidates: vec![
                    crate::plugin::NamespacedID::parse("std:video").unwrap(),
                    crate::plugin::NamespacedID::parse("std:image").unwrap(),
                ],
            },
        },
    ];

    for response in responses {
        let bytes = rkyv::to_bytes::<_, 1024>(&response).unwrap();
        let archived = rkyv::check_archived_root::<Response>(&bytes).unwrap();
        let decoded: Response = archived.deserialize(&mut rkyv::Infallible).unwrap();

        match decoded {
            Response::Failed {
                error:
                    EsotereelError::AssetImportFailed {
                        asset_id: id,
                        reason,
                    },
            } => {
                assert_eq!(id, asset_id);
                assert!(matches!(
                    *reason,
                    EsotereelError::Unclassified(ref message) if message == "upload rejected"
                ));
            }
            Response::Failed {
                error: EsotereelError::OperationFailed { operation, reason },
            } => {
                assert_eq!(operation, FailedOperation::RenameAsset);
                assert!(matches!(*reason, EsotereelError::AssetNotFound(id) if id == asset_id));
            }
            Response::Failed {
                error: EsotereelError::AssetNotFound(id),
            } => assert_eq!(id, asset_id),
            Response::Failed {
                error: EsotereelError::InvalidAssetId(id),
            } => assert_eq!(id, "not-a-uuid"),
            Response::Failed {
                error:
                    EsotereelError::ClipKindSelectionRequired {
                        asset_id: id,
                        add_clip,
                        candidates,
                        ..
                    },
            } => {
                assert_eq!(id, asset_id);
                assert_eq!(add_clip.position, 30);
                assert_eq!(candidates.len(), 2);
                assert_eq!(candidates[0].full(), "std:video");
            }
            _ => panic!("unexpected response variant"),
        }
    }
}

#[test]
fn asset_imported_response_round_trips_asset_id() {
    let asset_id = uuid::Uuid::new_v4();
    let response = Response::AssetImported { asset_id };

    let bytes = rkyv::to_bytes::<_, 1024>(&response).unwrap();
    let archived = rkyv::check_archived_root::<Response>(&bytes).unwrap();
    let ArchivedResponse::AssetImported {
        asset_id: archived_id,
    } = archived
    else {
        panic!("unexpected response variant")
    };
    assert_eq!(AssetRef::from_bytes(*archived_id), asset_id);

    let decoded: Response = archived.deserialize(&mut rkyv::Infallible).unwrap();
    let Response::AssetImported {
        asset_id: decoded_id,
    } = decoded
    else {
        panic!("unexpected response variant")
    };
    assert_eq!(decoded_id, asset_id);
}

#[test]
fn from_anyhow_preserves_typed_error_in_chain() {
    let asset_id = uuid::Uuid::new_v4();
    let error = anyhow::Error::new(EsotereelError::AssetNotFound(asset_id)).context("rename asset");
    assert!(matches!(
        EsotereelError::from_anyhow(&error),
        EsotereelError::AssetNotFound(id) if id == asset_id
    ));
}

#[test]
fn from_anyhow_keeps_io_error_kind() {
    let error = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::NotFound))
        .context("open project");
    assert!(matches!(
        EsotereelError::from_anyhow(&error),
        EsotereelError::IoError {
            kind: IoFailureKind::NotFound,
            ..
        }
    ));
}

#[test]
fn operation_failed_wraps_reason_and_inherits_handling() {
    let error = anyhow::Error::new(EsotereelError::ClipOverlap);
    let wrapped = EsotereelError::operation_failed(FailedOperation::Command, &error);
    assert_eq!(wrapped.handling(), ErrorHandling::StatusBar);
    assert_eq!(wrapped.to_string(), "command: Clip overlap");
    // 同じ操作で二重に包まない。
    let rewrapped =
        EsotereelError::operation_failed(FailedOperation::Command, &anyhow::Error::new(wrapped));
    assert_eq!(rewrapped.to_string(), "command: Clip overlap");
}

/// 5段階分類の割り当て契約: 不整合は再同期、定義の食い違いは
/// セッション終了、操作失敗は下部表示、パニックはクライアント終了。
#[test]
fn error_handling_classification_matches_five_stages() {
    assert_eq!(
        EsotereelError::ClipNotFound(1).handling(),
        ErrorHandling::Resync
    );
    assert_eq!(
        EsotereelError::LayerNotFound(1).handling(),
        ErrorHandling::Resync
    );
    assert_eq!(
        EsotereelError::ProjectNotFound.handling(),
        ErrorHandling::EndSession
    );
    assert_eq!(
        EsotereelError::SessionEnded {
            reason: Box::new(EsotereelError::ProjectNotFound),
        }
        .handling(),
        ErrorHandling::EndSession
    );
    assert_eq!(
        EsotereelError::ClipOverlap.handling(),
        ErrorHandling::StatusBar
    );
    assert_eq!(
        EsotereelError::Panic("boom".into()).handling(),
        ErrorHandling::EndClient
    );
}

/// セッション終了応答が型付き理由のまま往復すること。
#[test]
fn session_ended_response_round_trips_typed_reason() {
    let response = Response::SessionEnded {
        error: EsotereelError::SessionEnded {
            reason: Box::new(EsotereelError::ProjectNotFound),
        },
    };
    let bytes = rkyv::to_bytes::<_, 1024>(&response).unwrap();
    let archived = rkyv::check_archived_root::<Response>(&bytes).unwrap();
    let decoded: Response = archived.deserialize(&mut rkyv::Infallible).unwrap();
    let Response::SessionEnded { error } = decoded else {
        panic!("unexpected response variant")
    };
    assert_eq!(error.handling(), ErrorHandling::EndSession);
    assert_eq!(error.to_string(), "session ended: Project not found");
}

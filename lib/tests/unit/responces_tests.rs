use super::*;
use crate::util::result::EsotereelError;

#[test]
fn failed_response_round_trips_error_variants() {
    let asset_id = uuid::Uuid::new_v4();
    let responses = [
        Response::Failed {
            error: EsotereelError::UploadFailed("upload rejected".to_string()),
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
                error: EsotereelError::UploadFailed(message),
            } => assert_eq!(message, "upload rejected"),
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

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
    let Response::AssetImported { asset_id: decoded_id } = decoded else {
        panic!("unexpected response variant")
    };
    assert_eq!(decoded_id, asset_id);
}

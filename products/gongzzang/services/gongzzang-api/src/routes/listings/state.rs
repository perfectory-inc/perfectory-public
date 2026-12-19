use std::sync::Arc;

use foundation_platform_client::ListingApiClient;

use listing_domain::repository::ListingRepository;
use listing_photo_domain::repository::ListingPhotoRepository;

use crate::photo_upload::{
    ListingPhotoDownloadUrlIssuer, ListingPhotoObjectVerifier, ListingPhotoUploadUrlIssuer,
};
use crate::routes::members::Members;

/// 핸들러 공유 상태.
#[derive(Clone)]
pub struct ListingsState {
    /// 플랫폼 매물 API — 매물 쓰기는 회원 토큰 그대로 여기로 가요. dev 서버에는 없을 수 있어요.
    pub listing_api: Option<Arc<ListingApiClient>>,
    /// `Listing` 저장소.
    pub listing_repo: Arc<dyn ListingRepository>,
    /// `ListingPhoto` 저장소.
    pub photo_repo: Arc<dyn ListingPhotoRepository>,
    /// Listing photo binary upload URL issuer.
    pub photo_upload_issuer: Arc<dyn ListingPhotoUploadUrlIssuer>,
    /// Listing photo binary download URL issuer.
    pub photo_download_issuer: Arc<dyn ListingPhotoDownloadUrlIssuer>,
    /// Listing photo binary object verifier.
    pub photo_object_verifier: Arc<dyn ListingPhotoObjectVerifier>,
    /// 회원 서비스 — 중개사무소 소속을 물어요.
    pub members: Members,
}

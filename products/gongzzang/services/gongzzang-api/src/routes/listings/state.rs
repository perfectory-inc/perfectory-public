use std::sync::Arc;

use foundation_platform_client::ListingApiClient;

/// 핸들러 공유 상태.
#[derive(Clone)]
pub struct ListingsState {
    /// 플랫폼 매물 API — 매물 쓰기는 회원 토큰 그대로 여기로 가요. dev 서버에는 없을 수 있어요.
    pub listing_api: Option<Arc<ListingApiClient>>,
}

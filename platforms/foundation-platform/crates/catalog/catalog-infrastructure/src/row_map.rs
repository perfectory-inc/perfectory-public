//! 카탈로그 저장소가 함께 쓰는 sqlx 오류와 숫자 변환.

use catalog_domain::CatalogError;

#[allow(clippy::needless_pass_by_value)]
pub fn map_sqlx(e: sqlx::Error) -> CatalogError {
    CatalogError::Infrastructure(e.to_string())
}

pub fn u64_to_i64(value: u64) -> Result<i64, CatalogError> {
    i64::try_from(value).map_err(|_| {
        CatalogError::Infrastructure(format!("{value} overflows i64 (Postgres BIGINT)"))
    })
}

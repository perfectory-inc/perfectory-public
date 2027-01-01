//! A member's papers: kept painted, read behind the upload, compared when looked at.

pub mod addresses;
mod cells;
pub mod compare;
pub mod corporation;
pub mod fields;
pub mod forms;
pub mod http;
pub mod mask;
pub mod read;
pub mod store;
pub mod upload;
pub mod values;

use std::fmt::Write as _;

use aws_lc_rs::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// 서류의 갈래.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DocumentKind)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// 사업자등록증.
    BusinessCertificate,
    /// 등기부.
    TitleDeed,
    /// 위임장.
    PowerOfAttorney,
    /// 인감증명서.
    SealCertificate,
    /// 옛 공짱에서 옮긴 그 밖의 서류. 번호만 가리고 값은 읽지 않는다. 새로 올릴 수는 없다.
    Other,
}

impl Kind {
    /// Whether it says its member acts for another: they say it is genuine as they hand it in.
    #[must_use]
    pub const fn gives_power(self) -> bool {
        matches!(self, Self::PowerOfAttorney | Self::SealCertificate)
    }
}

/// 위임장이나 인감증명서를 내며 회원이 확인한 글의 판. 글을 바꾸면 새 판을 더한다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text")]
#[schema(as = PaperStatement)]
pub enum Statement {
    /// "진짜 서류이고, 서류에 적힌 분이 맡긴 일이 맞아요. 사실과 다르면 제가 법적 책임을 져요."
    #[serde(rename = "2026-12-24")]
    #[sqlx(rename = "2026-12-24")]
    Genuine,
}

/// 서류를 읽은 상태. 저장하지 않고 가장 새 읽기에서 정한다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DocumentState)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// 읽기를 기다린다.
    Waiting,
    /// 읽는 중이다.
    Reading,
    /// 읽어야 하는 칸을 모두 읽었다.
    Read,
    /// 읽어야 하는 칸이 하나라도 비었다.
    PartlyRead,
    /// 읽지 못했다. 까닭은 `reason`.
    Failed,
}

/// 읽지 못한 까닭.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum UnreadReason {
    /// 파일이 열리지 않는다.
    NotOpened,
    /// 글자가 없거나, 거의 다 흐리다.
    NoText,
    /// 기계가 받지 않았다.
    Refused,
    /// 한 시간 동안 답이 없다.
    NoAnswer,
}

/// 주민등록번호 뒤 여섯 자리를 가렸는지.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum Masking {
    /// 가리는 중이다.
    Running,
    /// 직원이 가려야 한다.
    Waiting,
    /// 가렸다.
    Done,
}

/// 직원이 가려야 하는 까닭.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum MaskingWait {
    /// 기계가 읽지 못했다.
    Unread,
    /// 가린 뒤에도 번호가 읽힌다.
    StillShown,
    /// 번호를 못 찾았거나 개인의 것인지 확실하지 않다.
    Unsure,
}

/// 서류에서 읽는 칸.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DocumentField)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    /// 사업자등록번호.
    RegistrationNumber,
    /// 상호.
    TradeName,
    /// 대표자.
    Representative,
    /// 개업일.
    OpenedOn,
    /// 소재지.
    Address,
    /// 업태.
    Sector,
    /// 종목.
    Item,
    /// 법인등록번호.
    CorporateRegistrationNumber,
    /// 소유자.
    Owner,
    /// 맡긴 사람.
    Principal,
    /// 맡은 사람.
    Agent,
    /// 쓴 날.
    WrittenOn,
    /// 이름.
    Name,
    /// 발급일.
    IssuedOn,
    /// 주민등록번호 앞 일곱 자리.
    ResidentNumberFront,
}

/// `body`'s SHA-256 in hexadecimal digits.
pub(crate) fn sha256(body: &[u8]) -> String {
    hex(digest(&SHA256, body).as_ref())
}

/// `bytes` in hexadecimal digits.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

//! Why the service refuses: the code a caller tells it by, and what a person is told.

use std::borrow::Cow;

use axum::http::StatusCode;
use service_shell::{Refused, Violation};

/// Why a question is refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reason {
    /// What a parcel is asked for by is neither a number nor an id.
    NotAParcel,
    /// No parcel has it, or none that stands.
    NoSuchParcel,
    /// No parcel has the id.
    NoSuchPlace,
    /// No place ever had the number: the one word every reader of the lookup records.
    NoPlaceId,
    /// No industrial complex has the id.
    NoSuchComplex,
    /// No region has the code, or the one that had it split into several.
    NoSuchRegion,
    /// No finished answer has the name.
    NoSuchAnswer,
    /// The edition asked for by its state is not open here: a run asks again until it is.
    NotOpenYet,
    /// This part of the query is not right, and what would be.
    Unfit(&'static str, Cow<'static, str>),
}

impl Refused for Reason {
    fn code(&self) -> &'static str {
        match self {
            Self::NotAParcel => "not_a_parcel",
            Self::NoSuchParcel => "no_such_parcel",
            Self::NoSuchPlace => "no_such_place",
            Self::NoPlaceId => "no_place_id",
            Self::NoSuchComplex => "no_such_complex",
            Self::NoSuchRegion => "no_such_region",
            Self::NoSuchAnswer => "no_such_answer",
            Self::NotOpenYet => "edition_not_open",
            Self::Unfit(..) => "bad_query",
        }
    }

    fn status(&self) -> StatusCode {
        match self {
            Self::NotAParcel | Self::Unfit(..) => StatusCode::BAD_REQUEST,
            Self::NoSuchParcel
            | Self::NoSuchPlace
            | Self::NoPlaceId
            | Self::NoSuchComplex
            | Self::NoSuchRegion
            | Self::NoSuchAnswer => StatusCode::NOT_FOUND,
            Self::NotOpenYet => StatusCode::CONFLICT,
        }
    }

    fn detail(&self) -> Cow<'static, str> {
        match self {
            Self::NotAParcel => "필지는 19자리 번호나 장소 번호로 묻습니다.",
            Self::NoSuchParcel => "그런 필지가 없습니다.",
            Self::NoSuchPlace => "그런 장소가 없습니다.",
            Self::NoPlaceId => "그 번호를 가졌던 장소가 없습니다.",
            Self::NoSuchComplex => "그런 산업단지가 없습니다.",
            Self::NoSuchRegion => "그런 지역이 없거나 여럿으로 나뉘었습니다.",
            Self::NoSuchAnswer => "그런 이름의 답이 없습니다.",
            Self::NotOpenYet => "그 판을 아직 열지 않았습니다.",
            Self::Unfit(..) => "주소의 물음이 맞지 않습니다.",
        }
        .into()
    }

    fn violations(&self) -> Vec<Violation> {
        match self {
            Self::Unfit(field, says) => vec![Violation {
                field: (*field).to_owned(),
                detail: says.clone().into_owned(),
            }],
            _ => Vec::new(),
        }
    }
}

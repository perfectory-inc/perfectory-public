//! What each kind of paper writes beside its values: all that differs between them. How a value is found and read is
//! one for all ([`super::fields`]).

use super::{Field, Kind};

/// How what stands beside a label is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reads {
    /// Not at all: the label only ends the value before it.
    Nothing,
    /// A business registration number, wherever the paper first writes one.
    BusinessNumber,
    /// A corporation's registration number.
    CorporateNumber,
    /// A day.
    Day,
    /// A name that may run over several rows.
    Name,
    /// The names of people on one row.
    People,
    /// One person's name, on its row or the one under it.
    Person,
    /// An address.
    Place,
    /// A column with a value a row.
    Column,
    /// Who entrusts or is entrusted: a name beside it, or the [`Reads::PartysName`] of its block.
    Party,
    /// The name in a party's block.
    PartysName,
    /// The column of a deed's summary with its owners' names.
    Owners,
    /// The one with their numbers.
    OwnersNumbers,
    /// The one with their shares.
    OwnersShares,
}

/// A label of a paper, as it may be written, spaces aside.
pub struct Label {
    /// Its spellings.
    pub says: &'static [&'static str],
    /// What stands beside it.
    pub field: Option<Field>,
    /// How that is read.
    pub reads: Reads,
}

/// A paper's labels.
pub struct Form {
    /// Its labels.
    pub labels: &'static [Label],
    /// What its last date is: a paper's own is under what it says.
    pub last_day: Option<Field>,
}

const fn label(field: Field, reads: Reads, says: &'static [&'static str]) -> Label {
    Label {
        says,
        field: Some(field),
        reads,
    }
}

const fn other(says: &'static [&'static str]) -> Label {
    Label {
        says,
        field: None,
        reads: Reads::Nothing,
    }
}

const fn part(reads: Reads, says: &'static [&'static str]) -> Label {
    Label {
        says,
        field: None,
        reads,
    }
}

/// 사업자등록증.
const CERTIFICATE: Form = Form {
    labels: &[
        label(
            Field::RegistrationNumber,
            Reads::BusinessNumber,
            &["등록번호"],
        ),
        label(
            Field::TradeName,
            Reads::Name,
            &["상호", "법인명(단체명)", "법인명", "단체명"],
        ),
        label(
            Field::CorporateRegistrationNumber,
            Reads::CorporateNumber,
            &["법인등록번호"],
        ),
        label(Field::Address, Reads::Place, &["사업장소재지"]),
        label(Field::OpenedOn, Reads::Day, &["개업연월일", "개업년월일"]),
        label(
            Field::Representative,
            Reads::People,
            &["대표자", "성명(대표자)", "성명"],
        ),
        label(Field::Sector, Reads::Column, &["업태"]),
        label(Field::Item, Reads::Column, &["종목"]),
        other(&["생년월일", "주민등록번호", "주민(법인)등록번호"]),
        other(&["본점소재지"]),
        other(&["사업자의주소"]),
        other(&["사업의종류"]),
        other(&["발급사유", "교부사유"]),
        other(&["공동사업자"]),
        other(&["주류판매신고번호"]),
        other(&["사업자단위과세", "사업자단위"]),
        other(&["전자세금계산서"]),
        other(&["사업자등록증"]),
        other(&["발급번호"]),
        other(&["처리기간"]),
    ],
    last_day: None,
};

/// 위임장, which has no set form.
const POWER_OF_ATTORNEY: Form = Form {
    labels: &[
        label(
            Field::Principal,
            Reads::Party,
            &["위임인", "위임자", "위임하는사람", "맡긴사람", "맡기는사람"],
        ),
        label(
            Field::Agent,
            Reads::Party,
            &[
                "수임인",
                "수임자",
                "대리인",
                "위임받는사람",
                "위임받은사람",
                "맡은사람",
                "맡는사람",
            ],
        ),
        part(Reads::PartysName, &["성명(법인명)", "성명", "이름", "상호"]),
        label(
            Field::Address,
            Reads::Place,
            &[
                "부동산의소재지",
                "부동산소재지",
                "물건소재지",
                "물건지",
                "소재지",
                "부동산의표시",
            ],
        ),
        other(&["주민등록번호", "생년월일", "법인등록번호", "사업자등록번호"]),
        other(&["주소"]),
        other(&["연락처", "전화번호", "전화"]),
        other(&["면적"]),
        other(&["지목"]),
        other(&["위임장"]),
    ],
    last_day: Some(Field::WrittenOn),
};

/// 인감증명서.
const SEAL_CERTIFICATE: Form = Form {
    labels: &[
        label(Field::Name, Reads::Person, &["성명(한자)", "성명"]),
        other(&["주민등록번호", "생년월일"]),
        other(&["인감"]),
        other(&["국적"]),
        other(&["주소"]),
        other(&["용도"]),
        other(&["비고"]),
        other(&["발급번호"]),
        other(&["인감증명서"]),
        other(&["본인"]),
        other(&["대리인"]),
    ],
    last_day: Some(Field::IssuedOn),
};

/// 등기부: where its land or building is heads each of its pages.
const TITLE_DEED: Form = Form {
    labels: &[
        label(
            Field::Address,
            Reads::Place,
            &["토지]", "건물]", "집합건물]"],
        ),
        label(Field::Owner, Reads::Owners, &["등기명의인"]),
        part(Reads::OwnersNumbers, &["(주민)등록번호", "주민)등록번호"]),
        part(Reads::OwnersShares, &["최종지분"]),
        other(&["고유번호"]),
        other(&["주소"]),
        other(&["순위번호"]),
        other(&["등기목적"]),
        other(&["접수정보"]),
        other(&["주요등기사항"]),
        other(&["대상소유자"]),
        other(&["표시번호"]),
    ],
    last_day: None,
};

/// What a paper of `kind` writes; none of a kind that is not read.
#[must_use]
pub const fn form_of(kind: Kind) -> Option<&'static Form> {
    match kind {
        Kind::BusinessCertificate => Some(&CERTIFICATE),
        Kind::TitleDeed => Some(&TITLE_DEED),
        Kind::PowerOfAttorney => Some(&POWER_OF_ATTORNEY),
        Kind::SealCertificate => Some(&SEAL_CERTIFICATE),
        Kind::Other => None,
    }
}

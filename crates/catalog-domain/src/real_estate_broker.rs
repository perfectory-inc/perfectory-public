//! Checking one person against the 부동산중개업 roster.
//!
//! A broker is identified by name and either the 자격증번호 of their licence or the 등록번호 of
//! the office they are registered to. The check answers whether that one person is on the roster;
//! it never lists people, and a name alone is not a question.

/// The comparable form of a person's name: every whitespace removed, so `홍 길동` and `홍길동` are one name.
///
/// Roster rows loaded before keep one space between the parts: a lookup compares their key without its spaces.
#[must_use]
pub fn name_key(name: &str) -> Option<String> {
    let key: String = name.split_whitespace().collect();
    (!key.is_empty()).then_some(key)
}

/// The name keys of a field that may name several people (공동대표: `홍길동, 김철수`).
///
/// Each name the field lists, split at a comma, a middle dot or a slash (as the business claim's roster lookup splits
/// it): a person matches the field when their key is one of them.
#[must_use]
pub fn name_keys(names: &str) -> Vec<String> {
    names.split([',', '·', '/']).filter_map(name_key).collect()
}

/// The comparable form of a 자격증번호 or 등록번호: every space and hyphen removed.
#[must_use]
pub fn number_key(number: &str) -> Option<String> {
    let key: String = number
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '-')
        .collect();
    (!key.is_empty()).then_some(key)
}

/// The comparable 동·층·호 of an address (`101동 2층 201호`), `None` when it names none.
///
/// The one form an office's roster address and a business's address are compared in. A 동 is a building's (ASCII digits or one letter, so the 법정동 `역삼동` and the
/// 행정동 `역삼1동` are not one), a 층 or 호 under ground is `B<n>층`/`B<n>호`, and a part already
/// found is not replaced by a later one. A space between a number and its 동·층·호, or after 지하 or 제, is read as
/// none (`3 층 301 호`): the tax office ignores spaces, so an address written so must not lose its unit.
#[must_use]
pub fn unit_key(address: &str) -> Option<String> {
    let (mut building, mut floor, mut room) = (None, None, None);
    for piece in tightened(address)
        .split(|character: char| character.is_whitespace() || ",()".contains(character))
        .flat_map(unit_pieces)
    {
        let piece = piece.strip_prefix('제').unwrap_or(piece);
        let digits = |body: &str| {
            (!body.is_empty() && body.len() <= 6 && body.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| body.trim_start_matches('0').to_owned())
                .map(|number| {
                    if number.is_empty() {
                        "0".to_owned()
                    } else {
                        number
                    }
                })
        };
        if let Some(body) = piece.strip_suffix('호') {
            let (mark, body) = under_ground(body);
            room = room.or_else(|| digits(body).map(|number| format!("{mark}{number}호")));
        } else if let Some(body) = piece.strip_suffix('층') {
            let (mark, body) = under_ground(body);
            floor = floor.or_else(|| digits(body).map(|number| format!("{mark}{number}층")));
        } else if let Some(body) = piece.strip_suffix('동') {
            let letter = body.len() == 1 && body.bytes().all(|byte| byte.is_ascii_alphabetic());
            building = building.or_else(|| {
                if letter {
                    Some(format!("{}동", body.to_ascii_uppercase()))
                } else {
                    digits(body)
                        .filter(|_| body.len() <= 4)
                        .map(|number| format!("{number}동"))
                }
            });
        }
    }
    let key = [building, floor, room]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    (!key.is_empty()).then_some(key)
}

/// `body`'s mark under ground (`B` for 지하 or B) and the rest.
fn under_ground(body: &str) -> (&'static str, &str) {
    body.strip_prefix("지하")
        .or_else(|| body.strip_prefix(['B', 'b']))
        .map_or(("", body), |under| ("B", under))
}

/// `address` without the spaces between a number and its 동·층·호 and after 지하 or 제 before a number.
fn tightened(address: &str) -> String {
    let characters: Vec<char> = address.chars().collect();
    let mut tight = String::with_capacity(address.len());
    for (at, character) in characters.iter().enumerate() {
        if character.is_whitespace() {
            let before = tight.chars().last();
            let after = characters[at + 1..]
                .iter()
                .find(|next| !next.is_whitespace());
            let joins = match (before, after) {
                (Some(before), Some(after)) => {
                    (before.is_ascii_alphanumeric() && "동층호".contains(*after))
                        || ((tight.ends_with("지하") || tight.ends_with('제'))
                            && after.is_ascii_digit())
                }
                _ => false,
            };
            if joins {
                continue;
            }
        }
        tight.push(*character);
    }
    tight
}

/// A word cut after each 동·층·호 that follows an ASCII letter or digit and is not followed by a
/// Hangul syllable (`1층101호` is two pieces, `1호점` one).
fn unit_pieces(word: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut previous: Option<char> = None;
    let mut characters = word.char_indices().peekable();
    while let Some((at, character)) = characters.next() {
        let next_is_syllable = characters
            .peek()
            .is_some_and(|(_, next)| ('가'..='힣').contains(next));
        if "동층호".contains(character)
            && previous.is_some_and(|before| before.is_ascii_alphanumeric())
            && !next_is_syllable
        {
            let end = at + character.len_utf8();
            pieces.push(&word[start..end]);
            start = end;
        }
        previous = Some(character);
    }
    if start < word.len() {
        pieces.push(&word[start..]);
    }
    pieces
}

/// The second half of the question, next to the name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BrokerCredential {
    /// The person's 자격증번호, as [`number_key`] compares it.
    License(String),
    /// The 등록번호 of an office the person is registered to, as [`number_key`] compares it.
    Registration(String),
}

/// One verification question: a name and exactly one credential.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BrokerVerifyQuery {
    /// The name, as [`name_key`] compares it.
    pub name_key: String,
    /// The credential the name must come with.
    pub credential: BrokerCredential,
}

/// Why a question is refused before it is asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum BrokerVerifyQueryError {
    /// The name is absent or blank.
    #[error("a name is required")]
    MissingName,
    /// Neither or both of 자격증번호 and 등록번호 were given.
    #[error("exactly one of license_no and registration_no is required")]
    CredentialCount,
    /// A field is longer than any roster value.
    #[error("a field is longer than {MAX_FIELD_CHARS} characters")]
    TooLong,
}

/// No roster name or number is near this long; a longer field is not a question.
pub const MAX_FIELD_CHARS: usize = 100;

impl BrokerVerifyQuery {
    /// Builds a question from the wire fields.
    ///
    /// # Errors
    /// A blank name, not exactly one non-blank credential, or a field over [`MAX_FIELD_CHARS`].
    pub fn parse(
        name: &str,
        license_no: Option<&str>,
        registration_no: Option<&str>,
    ) -> Result<Self, BrokerVerifyQueryError> {
        let too_long = |value: &str| value.chars().count() > MAX_FIELD_CHARS;
        if too_long(name)
            || license_no.is_some_and(too_long)
            || registration_no.is_some_and(too_long)
        {
            return Err(BrokerVerifyQueryError::TooLong);
        }
        let name_key = name_key(name).ok_or(BrokerVerifyQueryError::MissingName)?;
        let credential = match (
            license_no.and_then(number_key),
            registration_no.and_then(number_key),
        ) {
            (Some(license), None) => BrokerCredential::License(license),
            (None, Some(registration)) => BrokerCredential::Registration(registration),
            _ => return Err(BrokerVerifyQueryError::CredentialCount),
        };
        Ok(Self {
            name_key,
            credential,
        })
    }
}

/// What a match tells about the one person it found and their office.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BrokerMatch {
    /// 중개업자종별 (공인중개사, 중개보조원, 중개인, 법인).
    pub member_kind_name: Option<String>,
    /// 직위 (대표, 이사, 감사, 일반).
    pub position_name: Option<String>,
    /// The office's 등록번호, as the provider writes it.
    pub registration_no: String,
    /// The office's 상호.
    pub office_name: Option<String>,
    /// The office's 상태 (영업, 휴업 …), when the roster holds the office.
    pub office_status_name: Option<String>,
    /// The provider's 데이터기준일자 of the row that matched.
    pub data_reference_date: Option<String>,
    /// The office's 시군구 코드, the other half of its roster key; the live register does not give it.
    pub sigungu_code: Option<String>,
    /// The roster row that matched, when the roster answered: the roster is append-only, so the id
    /// names that row for good (what a member's place in an office was checked against).
    pub roster_member_id: Option<i64>,
}

/// Where a check looked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrokerSource {
    /// The roster loaded from Silver.
    Registry,
    /// `VWorld`'s live `getEBBrokerInfo`, asked on a roster miss.
    VworldLive,
}

impl BrokerSource {
    /// The wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Registry => "registry",
            Self::VworldLive => "vworld_live",
        }
    }
}

/// The answer to one question.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BrokerVerification {
    /// The person found, or none.
    pub found: Option<BrokerMatch>,
    /// Every source that answered, in the order asked. A miss without `VworldLive` is a miss the
    /// live register could not confirm.
    pub checked: Vec<BrokerSource>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_numbers_compare_without_layout() {
        assert_eq!(name_key("  홍  길동 ").as_deref(), Some("홍길동"));
        assert_eq!(name_key(" \t "), None);
        assert_eq!(
            name_keys("홍 길동, 김철수 / 이 영희·"),
            ["홍길동", "김철수", "이영희"]
        );
        assert!(name_keys(" , ").is_empty());
        assert_eq!(
            number_key(" 99999-2026 -00001 ").as_deref(),
            Some("99999202600001")
        );
        assert_eq!(number_key("--"), None);
    }

    #[test]
    fn an_address_compares_by_its_building_floor_and_room() {
        let road = "경기도 수원시 팔달구 인계로 99, 101동 2층 201호 (인계동)";
        assert_eq!(unit_key(road).as_deref(), Some("101동 2층 201호"));
        assert_eq!(
            unit_key("경기도 수원시 팔달구 인계동 99-1 가나빌딩 1층101호").as_deref(),
            Some("1층 101호")
        );
        assert_eq!(
            unit_key("서울특별시 강남구 역삼1동 99 지하1층 제003호").as_deref(),
            Some("B1층 3호")
        );
        assert_eq!(
            unit_key("서울특별시 강남구 역삼동 99 b동 B2층").as_deref(),
            Some("B동 B2층")
        );
        // Spaces the tax office ignores do not lose the unit.
        assert_eq!(
            unit_key("경기도 수원시 팔달구 인계로 99, 101 동 2 층 201 호").as_deref(),
            Some("101동 2층 201호")
        );
        assert_eq!(
            unit_key("서울특별시 강남구 역삼동 99 지하 1 층 제 3 호").as_deref(),
            Some("B1층 3호")
        );
        // The 법정동, the 행정동 and a shop's 호점 are no unit.
        assert_eq!(
            unit_key("서울특별시 강남구 역삼로 99 B115호(역삼동)").as_deref(),
            Some("B115호")
        );
        assert_eq!(unit_key("서울특별시 강남구 역삼동 99-9"), None);
        assert_eq!(unit_key("서울특별시 강남구 역삼1동 99 1호점"), None);
    }

    #[test]
    fn a_question_is_a_name_and_exactly_one_credential() {
        let by_license = BrokerVerifyQuery::parse("홍길동", Some("2026-99999"), None);
        assert_eq!(
            by_license.map(|query| query.credential),
            Ok(BrokerCredential::License("202699999".to_owned()))
        );
        let by_registration = BrokerVerifyQuery::parse("홍길동", Some(" "), Some("99999-1"));
        assert_eq!(
            by_registration.map(|query| query.credential),
            Ok(BrokerCredential::Registration("999991".to_owned()))
        );
        assert_eq!(
            BrokerVerifyQuery::parse("홍길동", None, None),
            Err(BrokerVerifyQueryError::CredentialCount)
        );
        assert_eq!(
            BrokerVerifyQuery::parse("홍길동", Some("1"), Some("2")),
            Err(BrokerVerifyQueryError::CredentialCount)
        );
        assert_eq!(
            BrokerVerifyQuery::parse(" ", Some("1"), None),
            Err(BrokerVerifyQueryError::MissingName)
        );
        assert_eq!(
            BrokerVerifyQuery::parse(&"가".repeat(101), Some("1"), None),
            Err(BrokerVerifyQueryError::TooLong)
        );
    }
}

//! Parcel Number Unit value object.
//!
//! A PNU is the canonical 19-digit parcel number its one contract defines
//! (`contracts/lakehouse/pnu.contract.json`, SSOT item 3): the kernel, every `DuckDB` engine
//! (`is_pnu`) and the Python jobs read that pattern, so no reader keeps a second meaning of PNU.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The PNU contract, compiled in.
const CONTRACT: &str = include_str!("../../../contracts/lakehouse/pnu.contract.json");

/// The contract's pattern, matched whole by every reader; empty if the compiled-in contract cannot
/// be read (then [`is_pnu`] refuses every value, and this crate's tests refuse the contract).
static PATTERN: LazyLock<String> = LazyLock::new(|| {
    serde_json::from_str::<serde_json::Value>(CONTRACT)
        .ok()
        .and_then(|contract| {
            contract
                .get("pattern")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default()
});

/// The pattern, anchored, for the kernel's own checks; none when the pattern is empty or does not
/// compile, so nothing is a PNU then (fail closed, as `map_edit`'s contract read).
static MATCHER: LazyLock<Option<regex::Regex>> = LazyLock::new(|| {
    if pattern().is_empty() {
        return None;
    }
    regex::Regex::new(&format!("^(?:{})$", pattern())).ok()
});

/// The canonical PNU pattern, unanchored, as `DuckDB`'s `regexp_full_match` and Python's
/// `re.fullmatch` take it.
#[must_use]
pub fn pattern() -> &'static str {
    &PATTERN
}

/// Whether `value` is a canonical PNU.
#[must_use]
pub fn is_pnu(value: &str) -> bool {
    MATCHER
        .as_ref()
        .is_some_and(|matcher| matcher.is_match(value))
}

/// The key range of the 시도 `sido` (two digits) on the text `column`, as SQL: a scan skips the files
/// and row groups outside it by their bounds. `substr(column, 1, 2) IN (…)` is not pushed into the
/// scan and reads the whole table (measured 2026-11-13: 10 min and more against 7 to 30 s); none when
/// `sido` is not two digits. `column` is the caller's own column name, never a value.
#[must_use]
pub fn sido_range(column: &str, sido: &str) -> Option<String> {
    let number: u8 = sido
        .parse()
        .ok()
        .filter(|_| sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit()))?;
    // `:` follows `9`, so 99's range is bounded too.
    let next = if number == 99 {
        "9:".to_owned()
    } else {
        format!("{:02}", number + 1)
    };
    Some(format!("({column} >= '{sido}' AND {column} < '{next}')"))
}

/// The ranges of several 시도 on `column` ([`sido_range`]), as one predicate; none when the list is
/// empty or names something that is not two digits.
#[must_use]
pub fn sidos_range<S: AsRef<str>>(column: &str, sidos: &[S]) -> Option<String> {
    let ranges = sidos
        .iter()
        .map(|sido| sido_range(column, sido.as_ref()))
        .collect::<Option<Vec<_>>>()?;
    (!ranges.is_empty()).then(|| format!("({})", ranges.join(" OR ")))
}

/// Validated 19-digit Parcel Number Unit.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Pnu(String);

/// Validation errors returned while parsing a PNU.
#[derive(Debug, Error)]
pub enum PnuError {
    /// Input length was not exactly 19 characters.
    #[error("PNU must be exactly 19 digits, got {0}")]
    InvalidLength(usize),
    /// Input contained a non-digit character.
    #[error("PNU allows only ASCII digits, got {0:?}")]
    NonDigit(char),
    /// Nineteen digits that are not the canonical form, such as a 대장구분 digit outside the
    /// standard cadastral code table. A provider's dialect (the hub register's 0=대지) is the
    /// resolver's to convert before it reaches a `Pnu`.
    #[error("PNU {0:?} is not the canonical form of pnu.contract.json")]
    NotCanonical(String),
}

impl Pnu {
    /// Parses and validates a PNU.
    ///
    /// # Errors
    /// The input is not the contract's canonical form; the error names the first visible cause
    /// (its length, a non-digit, or else the form itself).
    pub fn parse(input: impl Into<String>) -> Result<Self, PnuError> {
        let raw: String = input.into();
        if is_pnu(&raw) {
            return Ok(Self(raw));
        }
        if raw.len() != 19 {
            return Err(PnuError::InvalidLength(raw.len()));
        }
        if let Some(c) = raw.chars().find(|c| !c.is_ascii_digit()) {
            return Err(PnuError::NonDigit(c));
        }
        Err(PnuError::NotCanonical(raw))
    }

    /// Returns the canonical 19-digit PNU string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the two-digit province or metropolitan-city code.
    #[must_use]
    pub fn sido_code(&self) -> &str {
        &self.0[0..2]
    }

    /// Returns the five-digit city, county, or district code.
    #[must_use]
    pub fn sigungu_code(&self) -> &str {
        &self.0[0..5]
    }

    /// Returns the ten-digit legal-dong code.
    #[must_use]
    pub fn bjdong_code(&self) -> &str {
        &self.0[0..10]
    }

    /// Returns the zero-padded four-digit main lot number.
    #[must_use]
    pub fn bonbun(&self) -> &str {
        &self.0[11..15]
    }

    /// Returns the zero-padded four-digit sub lot number.
    #[must_use]
    pub fn bubun(&self) -> &str {
        &self.0[15..19]
    }
}

impl TryFrom<String> for Pnu {
    type Error = PnuError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<Pnu> for String {
    fn from(pnu: Pnu) -> Self {
        pnu.0
    }
}

/// Composes a **standard** PNU from hub building-register address code columns.
///
/// The hub register 대지구분코드 (`0`=대지, `1`=산, `2`=블록) is a different code
/// table from the standard cadastral PNU digit (`1`=일반, `2`=산).
/// Block parcels (`2`) and unknown codes have no standard PNU and yield `None`;
/// fabricating a lot number for them is forbidden.
#[must_use]
pub fn standard_pnu_from_hub_register_codes(
    sigungu: &str,
    bjdong: &str,
    daeji_kind: &str,
    bon: &str,
    bu: &str,
) -> Option<String> {
    let standard_digit = match daeji_kind.trim() {
        "0" => '1',
        "1" => '2',
        _ => return None,
    };
    Some(format!(
        "{:0>5}{:0>5}{standard_digit}{:0>4}{:0>4}",
        sigungu.trim(),
        bjdong.trim(),
        bon.trim(),
        bu.trim(),
    ))
}

/// Hub 시군구 crosswalk (current → superseded), the merged 시도 it governs, and
/// the hub's placeholder codes.
///
/// Geography identity Wave 1: the hub register feed carries the
/// authority-current merged 시군구 code (12xxx, 전남광주통합특별시) while the
/// cadastral map still keys parcels by the superseded codes (29xxx 광주 /
/// 46xxx 전남). The kernel stays pure — the mapping is passed in — and any
/// code outside a governed 시도 passes through unchanged (identity).
///
/// A code *inside* a governed 시도 with no mapping, or one that starts with a
/// governed 시도 but is not 5 digits, is refused, never passed through or
/// dropped: the merged code has no cadastral parcel, so either outcome would
/// silently orphan every building of that 시군구. The 2026-09-27 title snapshot
/// lost the PNU of all 916,461 ordinary-land rows of 시도 12 because a changed
/// resolver withheld the mapping without saying so.
///
/// A placeholder is a code the hub uses for "no 시군구". It names no
/// parcel, so it composes no PNU: `None`, never a fabricated orphan.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SigunguCrosswalk {
    superseded_by_current: HashMap<String, String>,
    governed_sido: BTreeSet<String>,
    placeholders: BTreeSet<String>,
    provenance: BTreeMap<String, String>,
}

/// Errors raised while building or applying a [`SigunguCrosswalk`].
#[derive(Debug, Error, Eq, PartialEq)]
pub enum SigunguCrosswalkError {
    /// A governed 시도 code is not two ASCII digits.
    #[error("governed 시도 code must be 2 digits, got {0:?}")]
    InvalidSidoCode(String),
    /// A mapping's current code lies outside every governed 시도, so nothing declares why it exists.
    #[error("crosswalk maps {0} but no governed 시도 covers it")]
    UngovernedMapping(String),
    /// A code is declared both a placeholder and a mapped 시군구.
    #[error("hub 시군구 {0} is declared both a placeholder and a mapped code")]
    PlaceholderIsMapped(String),
    /// A hub 시군구 code inside a governed 시도 has no mapping.
    #[error(
        "hub 시군구 {0} belongs to a merged 시도 but the crosswalk has no mapping for it; the \
         code.go.kr pairing must record the pair in \
         silver.legal_dong_code_change, whose view the crosswalk is"
    )]
    UnmappedGovernedSigungu(String),
    /// A hub 시군구 code starts with a governed 시도 but is not 5 digits, so no mapping matches it.
    #[error(
        "hub 시군구 {0:?} starts with a merged 시도 but is not 5 digits; fix the source row, or \
         declare it a placeholder in hub-register-feed.contract.json"
    )]
    MalformedGovernedSigungu(String),
}

impl SigunguCrosswalk {
    /// A crosswalk that governs nothing: every code composes as-is.
    #[must_use]
    pub fn identity() -> Self {
        Self::default()
    }

    /// Builds a crosswalk from `current_code → superseded_code` pairs and the
    /// 2-digit current 시도 codes whose every 시군구 must be mapped.
    ///
    /// # Errors
    /// Fails when a 시도 code is not 2 digits or a mapping falls outside every governed 시도.
    pub fn new(
        superseded_by_current: HashMap<String, String>,
        governed_sido: impl IntoIterator<Item = String>,
    ) -> Result<Self, SigunguCrosswalkError> {
        let governed_sido = governed_sido.into_iter().collect::<BTreeSet<_>>();
        if let Some(code) = governed_sido
            .iter()
            .find(|code| code.len() != 2 || !code.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(SigunguCrosswalkError::InvalidSidoCode(code.clone()));
        }
        if let Some(code) = superseded_by_current
            .keys()
            .find(|code| !governed_sido.contains(code.get(..2).unwrap_or_default()))
        {
            return Err(SigunguCrosswalkError::UngovernedMapping(code.clone()));
        }
        Ok(Self {
            superseded_by_current,
            governed_sido,
            placeholders: BTreeSet::new(),
            provenance: BTreeMap::new(),
        })
    }

    /// Records where this crosswalk came from (file, digest, source snapshot), for export summaries.
    #[must_use]
    pub fn with_provenance(self, provenance: BTreeMap<String, String>) -> Self {
        Self { provenance, ..self }
    }

    /// Where this crosswalk came from; empty for a crosswalk built in code (tests, identity).
    #[must_use]
    pub const fn provenance(&self) -> &BTreeMap<String, String> {
        &self.provenance
    }

    /// The merged 시도 this crosswalk governs.
    pub fn governed_sido(&self) -> impl Iterator<Item = &str> {
        self.governed_sido.iter().map(String::as_str)
    }

    /// Every superseded code a current code maps to.
    pub fn superseded_codes(&self) -> impl Iterator<Item = &str> {
        self.superseded_by_current.values().map(String::as_str)
    }

    /// Declares the hub's placeholder 시군구 codes, which compose no PNU.
    ///
    /// # Errors
    /// Fails when a placeholder is also a mapped code.
    pub fn with_placeholders(
        self,
        placeholders: impl IntoIterator<Item = String>,
    ) -> Result<Self, SigunguCrosswalkError> {
        let placeholders = placeholders
            .into_iter()
            .map(|code| code.trim().to_owned())
            .collect::<BTreeSet<_>>();
        if let Some(code) = placeholders
            .iter()
            .find(|code| self.superseded_by_current.contains_key(code.as_str()))
        {
            return Err(SigunguCrosswalkError::PlaceholderIsMapped(code.clone()));
        }
        Ok(Self {
            placeholders,
            ..self
        })
    }

    /// The superseded code a current code maps to, if any.
    #[must_use]
    pub fn superseded_code(&self, current_code: &str) -> Option<&str> {
        self.superseded_by_current
            .get(current_code.trim())
            .map(String::as_str)
    }

    /// Whether `sigungu` names no 시군구, so composes no PNU: a declared placeholder, or a 시도's
    /// own code (`xx000`).
    ///
    /// In the 법정동 code system a 시군구 of `000` is the 시도 level, which holds no parcel; every
    /// parcel lies in a 시군구. The hub writes it for a row its 시도 registered: 2026-11-12 the
    /// housing-permit annex parking file carried 시군구 12000 (전남광주통합특별시), which code.go.kr
    /// records at level `sido` with two predecessors (29000 and 46000, `silver.legal_dong_code_change`),
    /// so no 시군구 mapping can name it, and the hub lane family failed at every run.
    #[must_use]
    pub fn is_placeholder(&self, sigungu: &str) -> bool {
        let trimmed = sigungu.trim();
        self.placeholders.contains(trimmed) || is_sido_level(trimmed)
    }

    /// The declared placeholder codes (a 시도's own code is one too, by its form: [`Self::is_placeholder`]).
    pub fn placeholders(&self) -> impl Iterator<Item = &str> {
        self.placeholders.iter().map(String::as_str)
    }

    /// Whether `sido` (2 digits) is a merged 시도 this crosswalk governs.
    #[must_use]
    pub fn governs_sido(&self, sido: &str) -> bool {
        self.governed_sido.contains(sido)
    }

    /// Number of mapped current codes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.superseded_by_current.len()
    }

    /// Whether the crosswalk maps no code.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.superseded_by_current.is_empty()
    }

    /// Resolves a hub 시군구 code to the code the cadastral map keys parcels by.
    ///
    /// # Errors
    /// Fails when the code starts with a governed 시도 and has no mapping or is not 5 digits.
    pub fn resolve<'a>(&'a self, sigungu: &'a str) -> Result<&'a str, SigunguCrosswalkError> {
        let trimmed = sigungu.trim();
        if let Some(superseded) = self.superseded_by_current.get(trimmed) {
            return Ok(superseded);
        }
        if trimmed
            .get(..2)
            .is_some_and(|sido| self.governed_sido.contains(sido))
        {
            let five_digits = trimmed.len() == 5 && trimmed.bytes().all(|b| b.is_ascii_digit());
            return Err(if five_digits {
                SigunguCrosswalkError::UnmappedGovernedSigungu(trimmed.to_owned())
            } else {
                SigunguCrosswalkError::MalformedGovernedSigungu(trimmed.to_owned())
            });
        }
        Ok(trimmed)
    }
}

/// Whether a 5-digit 시군구 code is a 시도's own code: its 시군구 part is `000`.
fn is_sido_level(code: &str) -> bool {
    code.len() == 5 && code.bytes().all(|b| b.is_ascii_digit()) && code.ends_with("000")
}

/// Composes a standard PNU from hub register codes as the hub gives them.
///
/// The source's PNU is the one as of its own date (PR 4a). A merged 시도's code (12) is not written back to the
/// superseded one (29/46): the bridge alone carries a code change, as a dated line of the official
/// change table (§2.2). `crosswalk` names the hub's placeholders, which compose no PNU; its
/// mappings stay for the 시도 tally until the crosswalk is retired (after the 시도 12 verdict).
///
/// Never fabricates a PNU: placeholders, block (`2`) and unknown 대지구분 codes yield
/// `None`.
///
/// # Errors
/// Fails when a code of a governed 시도 is not 5 digits: zero-padding it would compose an orphan PNU.
pub fn standard_pnu_from_hub_register_codes_via(
    crosswalk: &SigunguCrosswalk,
    sigungu: &str,
    bjdong: &str,
    daeji_kind: &str,
    bon: &str,
    bu: &str,
) -> Result<Option<String>, SigunguCrosswalkError> {
    if crosswalk.is_placeholder(sigungu) {
        return Ok(None);
    }
    let trimmed = sigungu.trim();
    let five_digits = trimmed.len() == 5 && trimmed.bytes().all(|b| b.is_ascii_digit());
    if !five_digits
        && trimmed
            .get(..2)
            .is_some_and(|sido| crosswalk.governs_sido(sido))
    {
        return Err(SigunguCrosswalkError::MalformedGovernedSigungu(
            trimmed.to_owned(),
        ));
    }
    Ok(standard_pnu_from_hub_register_codes(
        trimmed, bjdong, daeji_kind, bon, bu,
    ))
}

/// Composes the hub-native register parcel key from the same columns.
///
/// This is the raw hub composition (대지구분 code kept as-is). It is **not** a
/// PNU: it exists so register-internal joins (전유부↔표제부, scope keys) keep a
/// total key even for block parcels whose standard PNU is `None`.
#[must_use]
pub fn hub_register_parcel_key(
    sigungu: &str,
    bjdong: &str,
    daeji_kind: &str,
    bon: &str,
    bu: &str,
) -> String {
    format!(
        "{:0>5}{:0>5}{:0>1}{:0>4}{:0>4}",
        sigungu.trim(),
        bjdong.trim(),
        daeji_kind.trim(),
        bon.trim(),
        bu.trim(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        hub_register_parcel_key, sido_range, sidos_range, standard_pnu_from_hub_register_codes,
        standard_pnu_from_hub_register_codes_via, Pnu, PnuError, SigunguCrosswalk,
        SigunguCrosswalkError,
    };
    use std::collections::HashMap;

    #[test]
    fn a_sido_is_a_key_range_every_scan_can_skip_by() {
        assert_eq!(
            sido_range("pnu", "41").as_deref(),
            Some("(pnu >= '41' AND pnu < '42')")
        );
        assert_eq!(
            sido_range("scope", "09").as_deref(),
            Some("(scope >= '09' AND scope < '10')")
        );
        assert_eq!(
            sido_range("pnu", "99").as_deref(),
            Some("(pnu >= '99' AND pnu < '9:')")
        );
        for bad in ["4", "411", "4'", "ab", "+1", ""] {
            assert!(sido_range("pnu", bad).is_none(), "{bad} was taken");
        }
        assert_eq!(
            sidos_range("pnu", &["11", "43"]).as_deref(),
            Some("((pnu >= '11' AND pnu < '12') OR (pnu >= '43' AND pnu < '44'))")
        );
        assert!(sidos_range::<&str>("pnu", &[]).is_none());
        assert!(sidos_range("pnu", &["11", "x1"]).is_none());
    }

    /// Synthetic merged 시도 99: 99240 → 99999 and the non-arithmetic 99190 → 99991.
    /// 시도 98 stands for an ordinary, ungoverned 시도. A broken crosswalk fails the test.
    fn seed_crosswalk() -> Result<SigunguCrosswalk, SigunguCrosswalkError> {
        SigunguCrosswalk::new(
            HashMap::from([
                ("99240".to_owned(), "99999".to_owned()),
                ("99190".to_owned(), "99991".to_owned()),
            ]),
            ["99".to_owned()],
        )
    }

    #[test]
    fn parses_19_digit_pnu() -> Result<(), PnuError> {
        let pnu = Pnu::parse("9999900101100010001")?;
        assert_eq!(pnu.as_str(), "9999900101100010001");
        Ok(())
    }

    #[test]
    fn exposes_canonical_location_and_lot_components() -> Result<(), PnuError> {
        let pnu = Pnu::parse("9999938029105800001")?;

        assert_eq!(pnu.sido_code(), "99");
        assert_eq!(pnu.sigungu_code(), "99999");
        assert_eq!(pnu.bjdong_code(), "9999938029");
        assert_eq!(pnu.bonbun(), "0580");
        assert_eq!(pnu.bubun(), "0001");
        Ok(())
    }

    #[test]
    fn composes_standard_pnu_from_hub_register_codes() {
        // 허브 대지구분 0(대지) → 표준 1(일반)
        assert_eq!(
            standard_pnu_from_hub_register_codes("99999", "01101", "0", "0001", "0000").as_deref(),
            Some("9999901101100010000")
        );
        // 허브 1(산) → 표준 2(산)
        assert_eq!(
            standard_pnu_from_hub_register_codes("99999", "01201", "1", "0508", "0123").as_deref(),
            Some("9999901201205080123")
        );
        // zero-padding은 기존 조립과 동일
        assert_eq!(
            standard_pnu_from_hub_register_codes("99999", "00101", "0", "8", "16").as_deref(),
            Some("9999900101100080016")
        );
    }

    #[test]
    fn block_and_unknown_daeji_kinds_have_no_standard_pnu() {
        // 허브 2(블록): 지적 지번이 아니므로 표준 PNU 없음 — 날조 금지
        assert_eq!(
            standard_pnu_from_hub_register_codes("99999", "00901", "2", "0529", "0000"),
            None
        );
        for daeji in ["", "3", "9", "-"] {
            assert_eq!(
                standard_pnu_from_hub_register_codes("99999", "00101", daeji, "0001", "0000"),
                None,
                "daeji={daeji}"
            );
        }
    }

    #[test]
    fn the_crosswalk_no_longer_rewrites_a_merged_code() -> Result<(), SigunguCrosswalkError> {
        // 짝은 시도 집계를 위해 남지만(len), 조립은 원천 코드 그대로다.
        let crosswalk = seed_crosswalk()?;
        assert_eq!(crosswalk.len(), 2);
        assert_eq!(crosswalk.resolve("99240"), Ok("99999"));
        for (code, bjdong, daeji, bon, bu) in [
            ("99240", "01101", "0", "0001", "0000"),
            ("99190", "01201", "1", "0002", "0003"),
        ] {
            assert_eq!(
                standard_pnu_from_hub_register_codes_via(&crosswalk, code, bjdong, daeji, bon, bu),
                Ok(standard_pnu_from_hub_register_codes(
                    code, bjdong, daeji, bon, bu
                )),
                "code={code}"
            );
        }
        Ok(())
    }

    #[test]
    fn crosswalk_leaves_ungoverned_sigungu_byte_identical() -> Result<(), SigunguCrosswalkError> {
        let crosswalk = seed_crosswalk()?;
        // 통합되지 않은 시도(98)의 코드는 그대로 통과 (identity)
        assert_eq!(crosswalk.resolve("98110"), Ok("98110"));
        assert_eq!(
            standard_pnu_from_hub_register_codes_via(&crosswalk, "98110", "00101", "0", "8", "16"),
            Ok(standard_pnu_from_hub_register_codes(
                "98110", "00101", "0", "8", "16"
            )),
        );
        Ok(())
    }

    #[test]
    fn a_merged_sido_code_composes_as_the_source_gives_it() -> Result<(), SigunguCrosswalkError> {
        // 원천 PNU 는 그 날짜의 것 그대로다. 짝이 있는 코드(99110)도 없는
        // 코드(99990)도 대응표로 옛 코드에 되돌리지 않는다. 코드 변경은 다리만 싣는다.
        let crosswalk = SigunguCrosswalk::new(
            HashMap::from([("99110".to_owned(), "99999".to_owned())]),
            ["99".to_owned()],
        )?;
        assert_eq!(
            standard_pnu_from_hub_register_codes_via(
                &crosswalk, "99110", "00101", "0", "0001", "0000"
            ),
            Ok(standard_pnu_from_hub_register_codes(
                "99110", "00101", "0", "0001", "0000"
            ))
        );
        for daeji in ["0", "1", "2"] {
            let composed = standard_pnu_from_hub_register_codes_via(
                &crosswalk, "99990", "00101", daeji, "0001", "0000",
            );
            assert_eq!(
                composed,
                Ok(standard_pnu_from_hub_register_codes(
                    "99990", "00101", daeji, "0001", "0000"
                )),
                "daeji={daeji}"
            );
            // 블록(2)만 PNU 가 없다: 시도 하나가 통째로 NULL 이 되는 길이 없다.
            assert_eq!(
                composed.ok().flatten().is_none(),
                daeji == "2",
                "daeji={daeji}"
            );
        }
        // 대응표의 거부는 시도 집계가 읽는 resolve 에 남는다(대응표 은퇴 전까지).
        let refusal = crosswalk
            .resolve("99990")
            .err()
            .map(|error| error.to_string());
        assert!(
            refusal
                .as_deref()
                .is_some_and(|message| message.contains("silver.legal_dong_code_change")),
            "the refusal must name the file to fix: {refusal:?}"
        );
        Ok(())
    }

    #[test]
    fn an_odd_width_code_inside_a_merged_sido_is_refused_not_nulled(
    ) -> Result<(), SigunguCrosswalkError> {
        // 심은 위반: 시도 99 로 시작하지만 5자리 숫자가 아닌 코드. 어느 짝과도 맞지 않으니
        // 0 채움 조립(고아 PNU)이나 NULL 로 흘려보내지 않고 이름으로 거부한다.
        let crosswalk = seed_crosswalk()?;
        for code in ["9924", "992400", "99X40"] {
            assert_eq!(
                standard_pnu_from_hub_register_codes_via(
                    &crosswalk, code, "00101", "0", "0001", "0000"
                ),
                Err(SigunguCrosswalkError::MalformedGovernedSigungu(
                    code.to_owned()
                )),
                "code={code}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_sidos_own_code_composes_no_pnu_and_is_not_refused() -> Result<(), SigunguCrosswalkError> {
        // 2026-11-12 허브 주택인허가 부설주차장 파일의 시군구 12000(통합 시도 자체): 시군구 매핑이
        // 이름 붙일 수 없는 시도 단위 코드다. 통합 시도 99 안이든 밖이든 None 이고 거부하지 않는다.
        let crosswalk = seed_crosswalk()?;
        for code in ["99000", "98000", " 99000 "] {
            assert!(crosswalk.is_placeholder(code), "{code:?}");
            assert_eq!(
                standard_pnu_from_hub_register_codes_via(
                    &crosswalk, code, "00000", "0", "0001", "0000"
                ),
                Ok(None),
                "code={code:?}"
            );
        }
        // 시군구 자리가 000 이 아니면 그대로: 매핑 없는 통합 시도 코드는 여전히 거부된다.
        assert!(!crosswalk.is_placeholder("99001"));
        assert_eq!(
            crosswalk.resolve("99001"),
            Err(SigunguCrosswalkError::UnmappedGovernedSigungu(
                "99001".to_owned()
            ))
        );
        Ok(())
    }

    #[test]
    fn a_placeholder_composes_no_pnu_rather_than_an_orphan() -> Result<(), SigunguCrosswalkError> {
        // 허브가 "시군구 없음"으로 쓰는 코드는 어느 필지도 가리키지 않는다: 고아 PNU 대신 None.
        // 통합 시도 99 안의 자리표시자도 거부가 아니라 None 이다.
        let crosswalk =
            seed_crosswalk()?.with_placeholders(["98999".to_owned(), "99990".to_owned()])?;
        for (code, daeji) in [
            ("98999", "0"),
            ("98999", "1"),
            ("99990", "0"),
            (" 98999 ", "0"),
        ] {
            assert_eq!(
                standard_pnu_from_hub_register_codes_via(
                    &crosswalk, code, "00101", daeji, "0001", "0000"
                ),
                Ok(None),
                "code={code:?} daeji={daeji}"
            );
        }
        // 자리표시자가 아닌 코드는 그대로 조립된다.
        assert_eq!(
            standard_pnu_from_hub_register_codes_via(
                &crosswalk, "98110", "00101", "0", "0001", "0000"
            ),
            Ok(standard_pnu_from_hub_register_codes(
                "98110", "00101", "0", "0001", "0000"
            ))
        );
        // 매핑된 코드를 자리표시자로 함께 선언하면 만들 때 거부한다.
        assert_eq!(
            seed_crosswalk()?.with_placeholders(["99240".to_owned()]),
            Err(SigunguCrosswalkError::PlaceholderIsMapped(
                "99240".to_owned()
            ))
        );
        Ok(())
    }

    #[test]
    fn a_mapping_outside_every_governed_sido_is_refused_at_build() {
        assert_eq!(
            SigunguCrosswalk::new(
                HashMap::from([("98110".to_owned(), "97110".to_owned())]),
                ["99".to_owned()],
            ),
            Err(SigunguCrosswalkError::UngovernedMapping("98110".to_owned()))
        );
        assert_eq!(
            SigunguCrosswalk::new(HashMap::new(), ["9".to_owned()]),
            Err(SigunguCrosswalkError::InvalidSidoCode("9".to_owned()))
        );
    }

    #[test]
    fn crosswalk_never_fabricates_pnu_for_block_or_unknown_daeji(
    ) -> Result<(), SigunguCrosswalkError> {
        let crosswalk = seed_crosswalk()?;
        // 매핑 대상 시군구여도 블록(2)·미지 대지구분은 여전히 None
        for daeji in ["2", "", "3", "9", "-"] {
            assert_eq!(
                standard_pnu_from_hub_register_codes_via(
                    &crosswalk, "99240", "00901", daeji, "0529", "0000"
                ),
                Ok(None),
                "daeji={daeji}"
            );
        }
        Ok(())
    }

    #[test]
    fn identity_crosswalk_matches_identity_composition() {
        let identity = SigunguCrosswalk::identity();
        assert!(identity.is_empty());
        for (sigungu, bjdong, daeji, bon, bu) in [
            ("99999", "01101", "0", "0001", "0000"),
            ("99240", "01101", "0", "0001", "0000"),
            ("98110", "00101", "0", "8", "16"),
            ("99999", "00901", "2", "0529", "0000"),
        ] {
            assert_eq!(
                standard_pnu_from_hub_register_codes_via(
                    &identity, sigungu, bjdong, daeji, bon, bu
                ),
                Ok(standard_pnu_from_hub_register_codes(
                    sigungu, bjdong, daeji, bon, bu
                )),
                "sigungu={sigungu} daeji={daeji}"
            );
        }
    }

    #[test]
    fn hub_register_parcel_key_keeps_raw_hub_composition() {
        // 내부 조인 전용 키: 허브 코드 그대로 (PNU 아님)
        assert_eq!(
            hub_register_parcel_key("99999", "01101", "0", "0001", "0000"),
            "9999901101000010000"
        );
        assert_eq!(
            hub_register_parcel_key("99999", "00901", "2", "0529", "0000"),
            "9999900901205290000"
        );
    }

    #[test]
    fn the_compiled_in_contract_gives_a_pattern_that_compiles() {
        // The statics fail closed (nothing is a PNU) when the contract cannot be read; this refuses that.
        assert!(!super::pattern().is_empty());
        assert!(super::MATCHER.is_some());
    }

    #[test]
    fn rejects_short_input() {
        assert!(matches!(
            Pnu::parse("12345"),
            Err(PnuError::InvalidLength(5))
        ));
    }

    #[test]
    fn rejects_non_digit() {
        assert!(matches!(
            Pnu::parse("999990010110001000A"),
            Err(PnuError::NonDigit('A'))
        ));
    }

    #[test]
    fn rejects_hub_dialect_daejang_digit() {
        // 표준 대장구분은 1(토지)/2(임야)/8·9(폐쇄대장)뿐 — 허브 사투리 0은
        // 파서 레벨에서 차단해 재유입을 막는다.
        assert!(matches!(
            Pnu::parse("9999900101000010001"),
            Err(PnuError::NotCanonical(_))
        ));
        assert!(!super::is_pnu("9999900101000010001"));
        for pnu in [
            "9999900101100010001",
            "9999900101200010001",
            "9999900101800010001",
            "9999900101900010001",
        ] {
            assert!(Pnu::parse(pnu).is_ok(), "{pnu}");
        }
    }
}

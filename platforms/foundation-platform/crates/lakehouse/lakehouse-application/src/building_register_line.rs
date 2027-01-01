//! One line of a hub.go.kr 건축물대장 bulk file (`mart_djy_*`): fields split by `|`, no header, the
//! management key first and the parcel codes side by side, where the register's own layout has them.

use foundation_shared_kernel::pnu::{
    hub_register_parcel_key, standard_pnu_from_hub_register_codes_via, SigunguCrosswalk,
};

pub const MGM_BLDRGST_PK_INDEX: usize = 0;
pub const SIGUNGU_CODE_INDEX: usize = 8;
pub const BEOPJEONGDONG_CODE_INDEX: usize = 9;
pub const DAEJI_KIND_INDEX: usize = 10;
pub const BONBEON_INDEX: usize = 11;
pub const BUBEON_INDEX: usize = 12;

/// 시군구, 법정동, 대지구분, 번 and 지 of 표제부, 전유부 and 전유공용면적.
pub const LOT_COLUMNS: [usize; 5] = [
    SIGUNGU_CODE_INDEX,
    BEOPJEONGDONG_CODE_INDEX,
    DAEJI_KIND_INDEX,
    BONBEON_INDEX,
    BUBEON_INDEX,
];

/// A line that has its columns and its management key.
pub struct RegisterLine<'a> {
    fields: Vec<&'a str>,
    lot: [usize; 5],
    number: u64,
}

impl<'a> RegisterLine<'a> {
    /// Splits line `number` (1-based) of the `register` file at `bronze_object_key`, whose parcel
    /// codes (시군구, 법정동, 대지구분, 번, 지) stand in the columns `lot`.
    ///
    /// # Errors
    /// The lineage is empty, the line has fewer than `columns` fields, or its management key is
    /// empty.
    pub fn read(
        register: &str,
        columns: usize,
        lot: [usize; 5],
        line: &'a str,
        bronze_object_key: &str,
        number: u64,
    ) -> Result<Self, String> {
        if bronze_object_key.trim().is_empty() {
            return Err("bronze_object_key must not be empty".to_owned());
        }
        if number == 0 {
            return Err("source line number must be 1-based".to_owned());
        }
        let fields = line.split('|').collect::<Vec<_>>();
        if fields.len() < columns {
            return Err(format!(
                "hub.go.kr {register} line {number} has {} fields, expected at least {columns}",
                fields.len()
            ));
        }
        if fields[MGM_BLDRGST_PK_INDEX].trim().is_empty() {
            return Err(format!(
                "hub.go.kr {register} management key must not be empty"
            ));
        }
        Ok(Self {
            fields,
            lot,
            number,
        })
    }

    /// 시군구, 법정동, 대지구분, 번 and 지 as the line writes them.
    fn lot(&self) -> [&'a str; 5] {
        self.lot.map(|column| self.fields[column])
    }

    /// The field at `column` without the spaces around it.
    pub fn text(&self, column: usize) -> String {
        self.fields[column].trim().to_owned()
    }

    /// The standard 19-digit PNU, its 시군구 taken through `crosswalk`; `None` for a block parcel
    /// and for a declared hub placeholder.
    ///
    /// # Errors
    /// A parcel code is malformed.
    pub fn pnu(&self, crosswalk: &SigunguCrosswalk) -> Result<Option<String>, String> {
        let [sigungu, dong, kind, bon, bu] = self.lot();
        standard_pnu_from_hub_register_codes_via(crosswalk, sigungu, dong, kind, bon, bu)
            .map_err(|error| format!("line {}: {error}", self.number))
    }

    /// Whether the raw 시군구 code is a declared hub placeholder, which composes no PNU.
    pub fn sigungu_is_placeholder(&self, crosswalk: &SigunguCrosswalk) -> bool {
        let [sigungu, ..] = self.lot();
        crosswalk.is_placeholder(sigungu)
    }

    /// The register's own parcel key, of the raw codes.
    pub fn parcel_key(&self) -> String {
        let [sigungu, dong, kind, bon, bu] = self.lot();
        hub_register_parcel_key(sigungu, dong, kind, bon, bu)
    }
}

/// The storey a register line stands on, as its 층구분 code and 층번호 say it. The names written
/// beside them stay raw: the land document weighs a storey's name against its number, once.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RegisterFloor {
    /// The 층구분 code's wire name.
    pub kind: &'static str,
    /// 층번호; `None` where the register writes none.
    pub number: Option<u16>,
    /// The storey's height: above ground positive, basement negative, no other kind placed.
    pub index: Option<i16>,
}

impl RegisterFloor {
    pub fn read(kind_code: &str, number: &str) -> Self {
        let kind = match kind_code {
            "10" => "basement",
            "20" => "above_ground",
            "21" => "multi_floor_lower",
            "22" => "multi_floor_upper",
            "30" => "rooftop",
            "40" => "all_floors",
            _ => "unknown",
        };
        // The register writes 0 where it knows no number.
        let number = number.parse::<u16>().ok().filter(|number| *number > 0);
        let height = number.and_then(|number| i16::try_from(number).ok());
        Self {
            kind,
            number,
            index: match kind {
                "above_ground" => height,
                "basement" => height.map(|height| -height),
                _ => None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RegisterFloor;

    #[test]
    fn a_storey_is_its_code_and_number() {
        for (code, number, expected) in [
            ("20", "3", ("above_ground", Some(3), Some(3))),
            ("10", "2", ("basement", Some(2), Some(-2))),
            ("30", "1", ("rooftop", Some(1), None)),
            ("40", "3", ("all_floors", Some(3), None)),
            ("21", "-1", ("multi_floor_lower", None, None)),
            ("22", "2", ("multi_floor_upper", Some(2), None)),
            ("20", "0", ("above_ground", None, None)),
            ("20", "", ("above_ground", None, None)),
            ("", "1", ("unknown", Some(1), None)),
        ] {
            let floor = RegisterFloor::read(code, number);
            assert_eq!(
                (floor.kind, floor.number, floor.index),
                expected,
                "{code} {number}"
            );
        }
    }
}

//! Which fields of a business claim the tax office's record differs in. It says only whether every value it is sent
//! matches, so one call sends the claim whole and its fields one by one.

use catalog_domain::real_estate_broker::unit_key;

use super::{Asked, BusinessRegistry, Registered};

/// The fields every row holds: which of the three differs, the tax office does not say.
const THREE: [&str; 3] = ["business_no", "start_date", "representative_name"];

/// What the tax office's record says of a whole claim.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Compared {
    /// It holds the business under these values.
    Holds {
        /// Its standing, never [`Registered::NoMatch`].
        standing: Registered,
        /// The trade name as the record matched it.
        trade_name: String,
        /// The address as the record matched it.
        address: String,
        /// Whether the 주업태 and the 주종목 matched too.
        kinds: bool,
    },
    /// It does not: the claim's fields that differ, by the contract's names. None when each matches but not together.
    Differs(Vec<&'static str>),
}

/// What one row of a claim's question holds beside the three.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Every value, the 주업태 and the 주종목 with them or not.
    Whole { kinds: bool },
    /// Nothing.
    Three,
    /// One field alone, by the contract's name.
    Alone(&'static str),
}

/// `address` without the 동 and the building's name a certificate writes after it in brackets, or `None`.
///
/// Brackets that hold a floor or a unit stay: it tells which office of the building this is.
fn without_its_brackets(address: &str) -> Option<&str> {
    let open = address.strip_suffix(')')?.rfind('(')?;
    let (rest, bracketed) = address.split_at(open);
    (!rest.trim().is_empty() && unit_key(bracketed).is_none()).then(|| rest.trim_end())
}

/// Asks `registry` of `asked` by one call that also tells which field differs.
///
/// It holds the whole claim, and each of its fields alone beside the three. A 주업태·주종목 written otherwise is no
/// refusal, only unconfirmed.
///
/// # Errors
/// The record could not be asked, or did not answer every row.
pub(super) async fn compare(
    registry: &dyn BusinessRegistry,
    asked: &Asked<'_>,
) -> anyhow::Result<Compared> {
    // The tax office ignores blanks around a trade name, not those within it, and a certificate may space its letters.
    let closed_up: String = asked.trade_name.split_whitespace().collect();
    let mut names = vec![asked.trade_name];
    names.extend((closed_up != asked.trade_name).then_some(&*closed_up));
    let mut addresses = vec![asked.address];
    addresses.extend(without_its_brackets(asked.address));

    let bare = Asked {
        sector: "",
        item: "",
        ..*asked
    };
    let three = Asked {
        trade_name: "",
        address: "",
        corp_no: "",
        ..bare
    };
    let mut parts = Vec::new();
    for (kinds, whole) in [(true, *asked), (false, bare)] {
        if kinds && asked.sector.is_empty() && asked.item.is_empty() {
            continue;
        }
        for trade_name in &names {
            for address in &addresses {
                parts.push((
                    Part::Whole { kinds },
                    Asked {
                        trade_name,
                        address,
                        ..whole
                    },
                ));
            }
        }
    }
    parts.push((Part::Three, three));
    for trade_name in &names {
        parts.push((
            Part::Alone("trade_name"),
            Asked {
                trade_name,
                ..three
            },
        ));
    }
    for address in &addresses {
        parts.push((Part::Alone("address"), Asked { address, ..three }));
    }
    if !asked.corp_no.is_empty() {
        parts.push((
            Part::Alone("corp_no"),
            Asked {
                corp_no: asked.corp_no,
                ..three
            },
        ));
    }
    let rows: Vec<Asked<'_>> = parts.iter().map(|(_, row)| *row).collect();
    let found = registry.validate_each(&rows).await?;
    anyhow::ensure!(found.len() == rows.len(), "not every row was answered");
    let mut differs = Vec::new();
    let mut held = Vec::new();
    for ((part, row), standing) in parts.into_iter().zip(found) {
        match (part, standing) {
            (Part::Whole { .. }, Registered::NoMatch) => {}
            (Part::Whole { kinds }, standing) => {
                return Ok(Compared::Holds {
                    standing,
                    trade_name: row.trade_name.to_owned(),
                    address: row.address.to_owned(),
                    kinds,
                });
            }
            (Part::Three, Registered::NoMatch) => return Ok(Compared::Differs(THREE.to_vec())),
            (Part::Alone(field), Registered::NoMatch) => differs.push(field),
            (Part::Alone(field), _) => held.push(field),
            (Part::Three, _) => {}
        }
    }
    // A field may be asked in two spellings: one match is enough.
    differs.retain(|field| !held.contains(field));
    differs.dedup();
    Ok(Compared::Differs(differs))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    #[test]
    fn an_address_loses_its_brackets_but_never_a_unit() {
        for (address, rest) in [
            ("예시로 99, 3층 (예시동, 합성빌딩)", Some("예시로 99, 3층")),
            ("예시로 99 (예시동, 합성빌딩 301호)", None),
            ("예시로 99 (3층)", None),
            ("(예시동)", None),
            ("예시로 99", None),
        ] {
            assert_eq!(without_its_brackets(address), rest, "{address}");
        }
    }

    /// A record that holds `합성상회` at `예시로 99`, a corporation, and tells nothing but whether every value matches.
    struct Holds;

    #[async_trait::async_trait]
    impl BusinessRegistry for Holds {
        async fn validate(&self, asked: &Asked<'_>) -> anyhow::Result<Registered> {
            let blank_or = |value: &str, held: &str| value.is_empty() || value == held;
            Ok(
                if asked.name == "합성 대표"
                    && blank_or(asked.trade_name, "합성상회")
                    && blank_or(asked.address, "예시로 99")
                    && blank_or(asked.sector, "도매")
                    && blank_or(asked.corp_no, "1101110123456")
                {
                    Registered::Open
                } else {
                    Registered::NoMatch
                },
            )
        }
    }

    #[tokio::test]
    async fn a_claim_that_differs_is_told_which_fields() -> anyhow::Result<()> {
        let right = Asked {
            business_no: "9999900001",
            start_date: NaiveDate::default(),
            name: "합성 대표",
            trade_name: "합성상회",
            address: "예시로 99",
            sector: "도매",
            item: "",
            corp_no: "1101110123456",
        };
        let holds = |kinds| Compared::Holds {
            standing: Registered::Open,
            trade_name: "합성상회".to_owned(),
            address: "예시로 99".to_owned(),
            kinds,
        };
        let differs = |fields: &[&'static str]| Compared::Differs(fields.to_vec());
        for (asked, expected) in [
            (right, holds(true)),
            (
                Asked {
                    sector: "소매",
                    ..right
                },
                holds(false),
            ),
            // Its letters spaced as a certificate may print them.
            (
                Asked {
                    trade_name: "합 성 상 회",
                    ..right
                },
                holds(true),
            ),
            (
                Asked {
                    address: "예시로 99 (예시동, 합성빌딩)",
                    ..right
                },
                holds(true),
            ),
            (
                Asked {
                    name: "다른 사람",
                    ..right
                },
                differs(&THREE),
            ),
            (
                Asked {
                    address: "예시로 98",
                    ..right
                },
                differs(&["address"]),
            ),
            (
                Asked {
                    trade_name: "다른 상회",
                    corp_no: "1",
                    ..right
                },
                differs(&["trade_name", "corp_no"]),
            ),
        ] {
            assert_eq!(compare(&Holds, &asked).await?, expected);
        }
        Ok(())
    }
}

//! The Onbid source contract's PNU dialect (root ADR-0280 §3) is the kernel's hub-register
//! conversion; what a PNU is, `pnu.contract.json` alone says.

use std::{collections::BTreeMap, error::Error, path::Path};

use serde_json::Value;

type TestResult = Result<(), Box<dyn Error>>;

fn contract() -> Result<Value, Box<dyn Error>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json");
    Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
}

#[test]
fn onbid_provider_ledger_digits_are_the_hub_dialect() -> TestResult {
    // ltnoPnu writes the 11th digit as the hub register does (0 ordinary, 1 mountain); the
    // contract's map must be exactly the kernel's conversion, the dialect's one definition.
    let map = contract()?["pnu"]["provider_ledger_kind_digits"]
        .as_object()
        .ok_or("pnu.provider_ledger_kind_digits must be an object")?
        .iter()
        .filter(|(key, _)| !key.starts_with('$'))
        .map(|(key, value)| {
            Ok((
                key.clone(),
                value.as_str().ok_or("a digit is a string")?.to_owned(),
            ))
        })
        .collect::<Result<BTreeMap<_, _>, Box<dyn Error>>>()?;
    let kernel = ('0'..='9')
        .filter_map(|digit| {
            foundation_shared_kernel::pnu::standard_pnu_from_hub_register_codes(
                "99999",
                "99999",
                &digit.to_string(),
                "1",
                "0",
            )
            .map(|pnu| (digit.to_string(), pnu[10..11].to_owned()))
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(map, kernel);
    Ok(())
}

use super::*;

/// A synthetic 월별 전기 row: usage month, 순번, 지번, a road address and the usage.
fn row(seq: &str, bon: &str, usage: &str) -> String {
    format!("209908|{seq}|99999|00101|가상시|가상구|가상동|0|{bon}|0003|999990000001|가상로|0|지상|1|0|{usage}")
}

fn convert_text(text: &str, member: &str) -> anyhow::Result<Value> {
    let layout =
        crate::hub_family_silver_export::folder_layout_of("building-energy-monthly-electricity")?;
    let zip = test_support::fixture_named(text, member)?;
    test_support::convert_fixture(zip, layout, 2)
}

#[test]
fn the_member_is_named_by_its_usage_month() -> anyhow::Result<()> {
    let layout =
        crate::hub_family_silver_export::folder_layout_of("building-energy-monthly-electricity")?;
    assert!(layout.accepts_member("eais_elcty_202606.txt"));
    assert!(!layout.accepts_member("eais_elcty_20260.txt"));
    assert!(!layout.accepts_member("eais_gas_202606.txt"));
    assert!(!layout.accepts_member("eais_elcty_2026ab.txt"));
    let gas = crate::hub_family_silver_export::folder_layout_of("building-energy-monthly-gas")?;
    assert!(gas.accepts_member("eais_gas_202606.txt"));
    // A fixed member name stays exact.
    let master = crate::hub_family_silver_export::folder_layout_of("building-register-master")?;
    assert!(master.accepts_member("mart_djy_02.txt"));
    assert!(!master.accepts_member("mart_djy_02.txt.bak"));
    assert!(convert_text(&row("1", "0012", "1"), "eais_gas_209908.txt").is_err());
    Ok(())
}

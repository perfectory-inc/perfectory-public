use super::super::{BakeContract, CONTRACT_JSON};
use super::*;

/// The recipe's `/w` paths are the run's own work directory; every other argument passes as it is.
#[test]
fn a_tool_runs_on_the_work_directory_the_recipe_calls_w() {
    let work = Path::new("/work/run");
    let args: Vec<OsString> = ["-o", "/w/unit.pmtiles", "-l", "/w", "/w/served.geojsons"]
        .map(OsString::from)
        .into();
    let (program, argv) = tool_command(Tool::Tippecanoe, work, &args);
    assert_eq!(program, "tippecanoe");
    assert_eq!(
        argv,
        [
            OsString::from("-o"),
            work.join("unit.pmtiles").into_os_string(),
            OsString::from("-l"),
            OsString::from("/w"),
            work.join("served.geojsons").into_os_string(),
        ]
    );
    let (program, argv) = tool_command(Tool::Ogr2ogr, work, &["--version".into()]);
    assert_eq!(
        (program, argv),
        ("ogr2ogr".into(), vec!["--version".into()])
    );
}

/// W135: both pinned tools carry the banner the bake checks before it runs them.
#[test]
fn both_tools_have_a_version_banner_the_bake_checks() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let said = |text: &str| std::process::Output {
        status: std::process::ExitStatus::default(),
        stdout: text.as_bytes().to_vec(),
        stderr: Vec::new(),
    };
    let gdal = contract.images.gdal.version_banner.as_deref();
    let banner = format!(
        "{} \"Name\", released 2026/12/07\n",
        gdal.unwrap_or_default()
    );
    ensure_banner("ogr2ogr", &said(&banner), gdal)?;
    assert!(ensure_banner("ogr2ogr", &said("GDAL 3.9.0, released 2024/05/07\n"), gdal).is_err());
    let tippecanoe = contract.images.tippecanoe.version_banner.as_deref();
    ensure_banner("tippecanoe", &said("tippecanoe v2.79.0\n"), tippecanoe)?;
    assert!(ensure_banner("tippecanoe", &said("tippecanoe v2.80.0\n"), None).is_err());
    Ok(())
}

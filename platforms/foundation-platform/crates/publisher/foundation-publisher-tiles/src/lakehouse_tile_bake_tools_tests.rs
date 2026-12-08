use super::super::{BakeContract, CONTRACT_JSON};
use super::*;

/// W135: the AWS tiles task runs the installed tools on the work directory's own paths; the host
/// keeps its `docker run`, GDAL's program as the image's command and tippecanoe as its entry point.
#[test]
fn the_tools_run_in_their_containers_or_installed_on_the_work_directory() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let work = Path::new("/work/run");
    let args: Vec<OsString> = ["-o", "/w/unit.pmtiles", "-l", "/w", "/w/served.geojsons"]
        .map(OsString::from)
        .into();
    let (program, argv) = tool_command(
        ToolPlace::Installed,
        Tool::Tippecanoe,
        work,
        &contract.images.tippecanoe,
        None,
        &args,
    );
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
    let (program, argv) = tool_command(
        ToolPlace::Installed,
        Tool::Ogr2ogr,
        work,
        &contract.images.gdal,
        None,
        &["--version".into()],
    );
    assert_eq!(
        (program, argv),
        ("ogr2ogr".into(), vec!["--version".into()])
    );

    let (program, argv) = tool_command(
        ToolPlace::Container,
        Tool::Ogr2ogr,
        work,
        &contract.images.gdal,
        None,
        &["--version".into()],
    );
    assert_eq!(program, "docker");
    let image = OsString::from(&contract.images.gdal.image);
    assert_eq!(
        argv[argv.len() - 3..],
        [image, "ogr2ogr".into(), "--version".into()]
    );
    let (_, argv) = tool_command(
        ToolPlace::Container,
        Tool::Tippecanoe,
        work,
        &contract.images.tippecanoe,
        None,
        &args,
    );
    assert_eq!(
        argv[argv.len() - 6..],
        [
            OsString::from(&contract.images.tippecanoe.image),
            "-o".into(),
            "/w/unit.pmtiles".into(),
            "-l".into(),
            "/w".into(),
            "/w/served.geojsons".into(),
        ]
    );

    assert_eq!(tool_place(None)?, ToolPlace::Container);
    assert_eq!(tool_place(Some("container".into()))?, ToolPlace::Container);
    assert_eq!(tool_place(Some("installed".into()))?, ToolPlace::Installed);
    for bad in ["", "docker", "Installed"] {
        assert!(tool_place(Some(bad.to_owned())).is_err(), "{bad}");
    }
    Ok(())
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
    ensure_banner("ogr2ogr", &said("GDAL 3.10.2, released 2025/02/11\n"), gdal)?;
    assert!(ensure_banner("ogr2ogr", &said("GDAL 3.11.0, released 2025/05/09\n"), gdal).is_err());
    let tippecanoe = contract.images.tippecanoe.version_banner.as_deref();
    ensure_banner("tippecanoe", &said("tippecanoe v2.79.0\n"), tippecanoe)?;
    assert!(ensure_banner("tippecanoe", &said("tippecanoe v2.80.0\n"), None).is_err());
    Ok(())
}

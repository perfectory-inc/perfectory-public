use foundation_publisher_core::provider_outcome::is_stop;

use super::*;
use crate::sources;

const LIST: &str = include_str!("list.html");
const POST: &str = include_str!("post.html");

fn site() -> anyhow::Result<Http> {
    let (spec, _) = sources::named("factoryon")?;
    Http::new(&spec, &spec.base_url)
}

#[test]
fn a_page_lists_its_posts_and_a_post_names_its_files() -> anyhow::Result<()> {
    let page = page(LIST, 10)?;
    let ids: Vec<_> = page.rows.iter().map(|post| post.id.as_str()).collect();
    assert_eq!(ids, ["99902", "99901"]);
    assert_eq!(
        page.rows[0].row,
        json!({"bbs_sn": "99902", "number": "1012", "kind": "처분신청", "title": "가상일반산업단지 처분신청 용지 매각 공고", "publisher": "가상특별자치시", "notice_date": "2099-01-02", "has_attachment": true, "period": "2099-01-10~2099-01-11"})
    );
    assert_eq!(page.rows[1].row["has_attachment"], false);
    // Fewer rows than a page holds: the last page.
    assert_eq!((page.total, page.last), (Some(1012), true));

    let http = site()?;
    let files = files(POST, &http)?;
    assert_eq!(files.len(), 2, "a link to another host is no file");
    assert_eq!(files[0].said["file_title"], "가상 공고문.pdf");
    assert_eq!(files[0].said["provider_file_id"], "99999000000000001/1");
    assert_eq!(
        files[1].url.as_deref(),
        Some("https://www.factoryon.go.kr/bbs/atchFileDownload.do?atchmnflSn=2&atchmnflManageNo=99999000000000001")
    );
    Ok(())
}

#[test]
fn a_page_that_is_not_the_one_asked_stops_the_run() -> anyhow::Result<()> {
    let http = site()?;
    assert!(page(POST, 10).is_err_and(|error| is_stop(&error)));
    assert!(files(LIST, &http).is_err_and(|error| is_stop(&error)));
    Ok(())
}

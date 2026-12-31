use super::*;
use crate::{mode::posts::print, sources};

const LIST: &str = include_str!("list.html");
const POST: &str = include_str!("post.html");

#[test]
fn a_page_lists_its_posts_and_a_post_names_its_files() -> anyhow::Result<()> {
    let listed = page(LIST, 1, 10)?;
    assert_eq!(
        listed.rows,
        [
            Listed {
                id: "99902".to_owned(),
                row: json!({"bbs_seq": "99902", "title": "가상일반산업단지 산업시설용지 2차 분양공고", "registered_on": "2099-01-02", "has_attachment": true, "views": "38"}),
            },
            Listed {
                id: "99901".to_owned(),
                row: json!({"bbs_seq": "99901", "title": "가상 지원센터 & 사무실 임대 공고", "registered_on": "2099-01-01", "has_attachment": false, "views": "7"}),
            },
        ]
    );
    assert_eq!((listed.total, listed.last), (Some(1013), false));
    assert!(page(LIST, 102, 10)?.last, "1,020 rows cover 1,013 posts");
    assert!(page(POST, 1, 10).is_err(), "a page that is not the list");

    // The views do not change a post.
    let (spec, _) = sources::named("kicox")?;
    let posts = spec.datasets["industrial_land_sale_notice_detail"].posts()?;
    let mut viewed = listed.rows[0].row.clone();
    viewed["views"] = json!("39");
    assert_eq!(
        print(&listed.rows[0].row, &posts.changed_by),
        print(&viewed, &posts.changed_by)
    );

    let http = Http::new(&spec, &spec.base_url)?;
    let files = files(POST, &http)?;
    assert_eq!(files.len(), 3);
    assert_eq!(
        files[0].said["file_title"],
        "01. 분양공고문.pdf [pdf, 590 KB]"
    );
    assert_eq!(
        files[0].said["provider_file_id"],
        "99999/0f0e0d0c-0b0a-4999-8999-000000000001"
    );
    assert_eq!(
        files[0].url.as_deref(),
        Some("https://www.kicox.or.kr/api/fnFile/commonFileDownload/99999/0f0e0d0c-0b0a-4999-8999-000000000001")
    );
    assert_eq!(files[1].said["file_title"], "02. 신청서.hwp [hwp, 31 KB]");
    assert!(files[2].url.is_none());
    assert!(super::files(LIST, &http).is_err(), "a page with no post");
    Ok(())
}

//! What a paper keeps of a resident registration number, on synthetic papers alone: once it is painted, no reader finds
//! the last six digits on the picture however the number was written or the page held, a corporation's number stays, and
//! a paper that may still show one waits for staff. What a member uploads opens as pictures of its pages, or not at all.

mod shared;

use std::{fmt::Write as _, sync::Arc, time::Duration};

use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::{
    certificate::TextReader as _,
    erasure,
    papers::{open::pixels, waits, Area, Masked, PaperStore as _},
    vault::MemberKeys,
};
use shared::{papers, MemoryPapers, NoReader, Reads, Sheet};
use sqlx::PgPool;
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// How long a synthetic paper may take to open.
const SOON: Duration = Duration::from_secs(60);

/// `sheets` painted, and what each picture kept still says, its lines one after another.
async fn painted(sheets: Vec<Sheet>, names_someone: bool) -> TestResult<(Masked, Vec<String>)> {
    let photos = sheets
        .iter()
        .map(Sheet::photo)
        .collect::<anyhow::Result<Vec<_>>>()?;
    let papers = papers(
        Arc::new(MemoryPapers::default()),
        Arc::new(Reads(sheets.clone())),
    );
    let masked = papers.mask(photos, names_someone).await?;
    let mut said = Vec::new();
    for page in &masked.pages {
        let lines = Reads(sheets.clone()).lines(page).await?.unwrap_or_default();
        let texts: Vec<String> = lines.into_iter().map(|line| line.text).collect();
        said.push(texts.join("\n"));
    }
    Ok((masked, said))
}

/// The most important one: the picture kept is read again, by its pixels.
#[tokio::test]
async fn no_reader_finds_the_last_six_digits_on_the_picture_that_is_kept() -> TestResult {
    let written = [
        // With its dash, beside its label and other words.
        "주민등록번호: 700101-1234567 (본인)",
        // No dash.
        "주민등록번호 8002022234568",
        // The dash apart, and the parts apart.
        "소유자 900303 - 3234569 예시도",
        "생년월일 910404 4234560",
        // Each digit in a box of its own.
        "9 2 0 5 0 5 - 1 2 3 4 5 6 1",
        // Two on a row.
        "930606-2234562 940707-1234563",
    ];
    let secret = [
        "234567", "234568", "234569", "234560", "234561", "234562", "234563",
    ];
    let fronts = [
        "7001011", "8002022", "9003033", "9104044", "9205051", "9306062", "9407071",
    ];
    for degrees in [0.0, 4.0, -7.0, 90.0, 180.0, 270.0] {
        let sheet = Sheet::new(900, &written).turned(degrees);
        let (paper, said) = painted(vec![sheet], false).await?;
        assert_eq!(paper.waits_for, None, "{degrees}: {}", said[0]);
        assert_eq!(paper.fronts, fronts, "{degrees}");
        let digits: String = said[0].chars().filter(char::is_ascii_digit).collect();
        for back in secret {
            // Not a part of one either.
            assert!(
                !digits.contains(&back[..3]),
                "{degrees}: {back} in {}",
                said[0]
            );
        }
        // Only that is painted: what stands beside it still reads.
        for beside in [
            "주민등록번호: 700101-",
            "(본인)",
            "예시도",
            "930606-",
            "940707-",
        ] {
            assert!(
                said[0].contains(beside),
                "{degrees}: {beside} in {}",
                said[0]
            );
        }
        // Nor does what is read from it say one.
        let kept: String = paper.lines.iter().fold(String::new(), |mut all, line| {
            let _ = writeln!(all, "{}", line.text);
            all
        });
        assert!(kept.contains("700101-1******"), "{kept}");
        assert!(secret.iter().all(|back| !kept.contains(back)), "{kept}");
    }
    Ok(())
}

#[tokio::test]
async fn a_corporations_number_stays_beside_a_persons_that_is_painted() -> TestResult {
    let (paper, said) = painted(
        vec![Sheet::new(
            900,
            &[
                "주식회사합성 (공유자) 110111-1234569",
                "합성 대표 (공유자) 700101-1234567",
                "합성 이사 (공유자) 800202-2******",
            ],
        )],
        true,
    )
    .await?;
    assert_eq!(paper.waits_for, None);
    assert_eq!(paper.fronts, ["7001011"]);
    assert!(said[0].contains("110111-1234569"), "{}", said[0]);
    assert!(said[0].contains("800202-2******"), "{}", said[0]);
    assert!(!said[0].contains("23456 "), "{}", said[0]);
    assert!(!said[0].contains("234567"), "{}", said[0]);
    // The same shape with no corporation named is a person's until staff say otherwise.
    let (paper, said) =
        painted(vec![Sheet::new(900, &["합성 대표 110111-1234569"])], false).await?;
    assert_eq!(paper.fronts, ["1101111"]);
    assert!(!said[0].contains("234569"), "{}", said[0]);
    Ok(())
}

#[tokio::test]
async fn a_paper_that_may_still_show_a_number_waits_for_staff() -> TestResult {
    // A label and no number beside or under it; none on a paper that always has one; a page the reader refuses.
    let labelled = Sheet::new(900, &["주민등록번호:", "합성 대표", "예시도"]);
    assert_eq!(
        painted(vec![labelled], false).await?.0.waits_for,
        Some(waits::UNSURE)
    );
    let nameless = Sheet::new(900, &["인감증명서", "합성 대표"]);
    assert_eq!(
        painted(vec![nameless.clone()], true).await?.0.waits_for,
        Some(waits::UNSURE)
    );
    assert_eq!(
        painted(vec![nameless.clone()], false).await?.0.waits_for,
        None
    );
    let papers = papers(
        Arc::new(MemoryPapers::default()),
        Arc::new(Reads(vec![nameless.clone()])),
    );
    let refused = Sheet::new(901, &["합성"]);
    let paper = papers
        .mask(vec![nameless.photo()?, refused.photo()?], false)
        .await?;
    assert_eq!(
        (paper.waits_for, paper.pages.len()),
        (Some(waits::UNREAD), 2)
    );
    // A reader that names the corners of a page upside down as it lies has the wrong end painted.
    let mut upside_down = Sheet::new(900, &["700101-1234567"]).turned(180.0);
    upside_down.corners_as_it_lies = true;
    assert_eq!(
        painted(vec![upside_down], false).await?.0.waits_for,
        Some(waits::SHOWN)
    );
    Ok(())
}

/// A PDF of `pages` pages, each saying `text` in a font every reader has.
fn pdf(pages: usize, text: &str) -> Vec<u8> {
    let says = format!("BT /F1 24 Tf 40 100 Td ({text}) Tj ET");
    let kids: Vec<String> = (0..pages).map(|page| format!("{} 0 R", page + 5)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {pages} >>",
            kids.join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        format!("<< /Length {} >>\nstream\n{says}\nendstream", says.len()),
    ];
    objects.extend((0..pages).map(|_| {
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R \
         /Resources << /Font << /F1 3 0 R >> >> >>"
            .to_owned()
    }));
    let mut written = String::from("%PDF-1.4\n");
    let mut starts = Vec::new();
    for (at, object) in (1..).zip(&objects) {
        starts.push(written.len());
        let _ = write!(written, "{at} 0 obj\n{object}\nendobj\n");
    }
    let table = written.len();
    let _ = write!(
        written,
        "xref\n0 {}\n0000000000 65535 f \n",
        objects.len() + 1
    );
    for start in starts {
        let _ = writeln!(written, "{start:010} 00000 n ");
    }
    let _ = write!(
        written,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
        objects.len() + 1
    );
    written.into_bytes()
}

#[tokio::test]
async fn what_is_uploaded_opens_as_pictures_of_its_pages_or_not_at_all() -> TestResult {
    let papers = papers(Arc::new(MemoryPapers::default()), Arc::new(NoReader));
    let opened = papers
        .opener
        .open(&pdf(2, "700101-1234567"), 2, SOON)
        .await?
        .ok_or("a PDF opens")?;
    assert_eq!((opened.count, opened.pages.len()), (2, 2));
    for page in &opened.pages {
        let drawn = pixels(page)?;
        assert_eq!(drawn.dimensions(), (2400, 1600));
        assert!(
            drawn.pixels().any(|pixel| pixel.0[0] < 64),
            "its text is drawn"
        );
        // A picture alone: no text beside it a covered number could be read from.
        assert!(!page.windows(6).any(|part| part == b"700101"));
    }
    let over = papers
        .opener
        .open(&pdf(3, "x"), 2, SOON)
        .await?
        .ok_or("its pages are counted")?;
    assert_eq!((over.count, over.pages.len()), (3, 0));
    let photo = Sheet::new(900, &["합성"]).photo()?;
    let opened = papers
        .opener
        .open(&photo, 1, SOON)
        .await?
        .ok_or("a photo opens")?;
    assert_eq!((opened.count, opened.pages.len()), (1, 1));
    assert_eq!(pixels(&opened.pages[0])?.dimensions(), (900, 1200));
    for broken in [&b"%PDF-1.7 synthetic"[..], b"\xFF\xD8\xFFsynthetic", b""] {
        assert_eq!(papers.opener.open(broken, 1, SOON).await?, None);
    }
    // One that never ends is ended.
    assert_eq!(
        papers.opener.open(&pdf(2, "x"), 2, Duration::ZERO).await?,
        None
    );
    Ok(())
}

/// The members' keys, none of which is deleted here.
struct NoKeys;

#[async_trait::async_trait]
impl MemberKeys for NoKeys {
    async fn get(&self, _: Uuid) -> anyhow::Result<Option<Vec<u8>>> {
        anyhow::bail!("no key is read")
    }
    async fn create(&self, _: Uuid, _: &[u8]) -> anyhow::Result<bool> {
        anyhow::bail!("no key is made")
    }
    async fn shred(&self, _: Uuid) -> anyhow::Result<()> {
        anyhow::bail!("no member is erased")
    }
}

/// `member_id`'s document of `kind` uploaded `days` ago, whose page staff are to paint: its id.
async fn waiting(
    pool: &PgPool,
    kept: &MemoryPapers,
    member_id: Uuid,
    kind: &str,
    days: i32,
) -> TestResult<Uuid> {
    let document_id = Uuid::now_v7();
    let object = format!("business-documents/{document_id}");
    sqlx::query(
        "INSERT INTO member.broker_document (document_id, member_id, document_type, object_key, sha256, media_type, bytes, recorded_at) \
         VALUES ($1, $2, $3, $4, encode(sha256(convert_to($4, 'UTF8')), 'hex'), 'image/png', 1, now() - make_interval(days => $5))",
    )
    .bind(document_id)
    .bind(member_id)
    .bind(kind)
    .bind(&object)
    .bind(days)
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO member.paper_masking (masking_id, document_id, pages, waits_for) VALUES ($1, $1, 1, 'unread')",
    )
    .bind(document_id)
    .execute(pool)
    .await?;
    kept.put(
        Area::Waiting,
        member_id,
        &format!("{object}/1.jpg"),
        vec![1],
    )
    .await?;
    Ok(document_id)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_paper_left_to_staff_goes_once_nobody_needs_it_painted() -> TestResult {
    run_in_disposable_database("member_papers_waiting", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let (stays, left) = (Uuid::now_v7(), Uuid::now_v7());
        for (member_id, versions) in [(stays, vec![false]), (left, vec![false, true])] {
            sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $1::text)")
                .bind(member_id)
                .execute(&pool)
                .await?;
            for (version, gone) in (1..).zip(versions) {
                sqlx::query(
                    "INSERT INTO member.member_version (member_id, version, kind, left_at) \
                     VALUES ($1, $2, 'person', CASE WHEN $3 THEN now() END)",
                )
                .bind(member_id)
                .bind(version)
                .bind(gone)
                .execute(&pool)
                .await?;
            }
        }
        let kept = MemoryPapers::default();
        let (shown, closed) = (Uuid::now_v7(), Uuid::now_v7());
        for (listing, status) in [(shown, "published"), (closed, "closed")] {
            sqlx::query(
                "INSERT INTO member.listing_event (event_id, listing_id, version, status, owner_member_id, occurred_at) \
                 VALUES ($1, $2::text, 1, $3, $4, now())",
            )
            .bind(Uuid::now_v7())
            .bind(listing)
            .bind(status)
            .bind(stays)
            .execute(&pool)
            .await?;
        }
        let mut needed = Vec::new();
        for (listing, days) in [(Some(shown), 2), (Some(closed), 2), (None, 2), (None, 0)] {
            let document_id = waiting(&pool, &kept, stays, "title_deed", days).await?;
            if let Some(listing) = listing {
                sqlx::query("INSERT INTO member.listing_document (document_id, listing_id) VALUES ($1, $2)")
                    .bind(document_id)
                    .bind(listing)
                    .execute(&pool)
                    .await?;
            }
            if listing == Some(shown) || days == 0 {
                needed.push(document_id);
            }
        }
        // What an old member held is painted however long that takes; what a member who left held is not.
        needed.push(waiting(&pool, &kept, stays, "license", 9).await?);
        waiting(&pool, &kept, left, "license", 0).await?;
        let keep = [("consent_record", 1095), ("rejoin_check", 365), ("ownership_document", 30)]
            .map(|(kind, days)| (kind.to_owned(), days));
        erasure::erase(&pool, &NoKeys, &kept, &[], &keep).await?;
        let mut want: Vec<(Uuid, String)> = needed
            .iter()
            .map(|document_id| (stays, format!("business-documents/{document_id}/1.jpg")))
            .collect();
        want.sort();
        assert_eq!(kept.names(Area::Waiting), want);
        Ok(())
    })
    .await
}

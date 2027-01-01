//! What a paper keeps of a resident registration number, on synthetic papers alone: once it is painted, no reader finds
//! the last six digits on the picture however the number was written or the page held, a corporation's number stays, and
//! a paper that may still show one waits for staff. What a member uploads opens as pictures of its pages, or not at all.

mod shared;

use std::{
    fmt::Write as _,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::{
    document::{MaskingWait, UnreadReason},
    erasure,
    papers::{
        numbers,
        open::pixels,
        reader::{TextReader, Word},
        rows::{self, Row},
        Area, Masked, PaperStore as _,
    },
};
use foundation_shared_kernel::{DocumentId, ListingId, MemberId};
use shared::{papers, rows::listing as listed, words, MemoryPapers, NoReader, Reads, Sheet};
use sqlx::PgPool;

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
    let pages = photos.into_iter().map(Into::into).collect();
    let masked = papers.mask(pages, names_someone).await?;
    let mut said = Vec::new();
    for page in &masked.pages {
        said.push(text(&papers.rows(page).await?.unwrap_or_default()));
    }
    Ok((masked, said))
}

/// What `rows` say, one after another.
fn text(rows: &[Row]) -> String {
    rows.iter().fold(String::new(), |mut all, row| {
        let words: Vec<&str> = row
            .words
            .iter()
            .map(|placed| placed.word.text.as_str())
            .collect();
        let _ = writeln!(all, "{}", words.join(" "));
        all
    })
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
        let kept: String = paper.rows.iter().map(|rows| text(rows)).collect();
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
    Ok(())
}

/// A covering cannot be undone and a number left is kept, so a number is judged by how it starts and by the words beside
/// it, and where they do not agree staff look. Each number here is synthetic.
#[test]
fn a_number_is_covered_or_kept_only_when_its_start_and_its_words_agree() {
    let covered = [
        // Labelled, in a label of both kinds too.
        &["주민등록번호 900303-3234569"][..],
        &["주민(법인)등록번호 700101-1083931"],
        &["생년월일(법인등록번호)", "800202-2083931"],
        // Beside a corporation's name, where one in ten has a corporation's check digit.
        &["주식회사합성 대표 합성인 700101-1083236"],
        &["주식회사합성", "합성 대표 700101-1083939"],
        &["주식회사합성 110111-1234569", "합성 대표 700101-1083931"],
        &["법인등록번호 110111-1234569 대표 주민등록번호 700101-1083236"],
        // A corporation's label that is not its own.
        &["법인등록번호 : 대표 합성인 700101-1083931"],
        &["법인등록번호", "합성 대표 900303-3234569"],
        // Its first digits a registry's, its day no kind of corporation.
        &["합성 대표 110101-1234567"],
    ];
    let kept = [
        // A registration certificate's, before and since the check digit went.
        &[
            "사업자등록증",
            "(법인사업자)",
            "법인등록번호 : 110111-1234569",
        ][..],
        &["법인등록번호 : 110111-0123456"],
        &["법인등록번호 : 110111-1000123"],
        &["법인등록번호", "110111-1000123"],
        &["법 인 등 록 번 호 : 134511-0123456"],
        &["주민등록번호 : 주식회사합성 110111-0123456"],
        // A deed's owner, its name on the number's row or the one above, and under the summary's heading.
        &["소유자 주식회사합성 110111-1234569"],
        &["소유자 주식회사합성 110111-0123456"],
        &["공유자 주식회사합성", "110111-1234569"],
        &[
            "등기명의인 (주민)등록번호 최종지분",
            "주식회사합성 (소유자) 110111-0123456 단독소유",
        ],
    ];
    let left_to_staff = [
        // It starts as a corporation's and none is named, or a person is.
        &["합성 대표 110111-1234569"][..],
        &["합성 대표 110111-0123456"],
        &["주민등록번호 110111-1234569"],
        &[
            "법인등록번호 대표자 성명 그리고 주민등록번호",
            "110111-0123456",
        ],
        // It may be a child's beside a corporation's name, its check digit a person's or none.
        &["주식회사합성 합성인 110111-1083933"],
        &["주식회사합성 합성인 211113-3234567"],
        // Labelled a corporation's, and no corporation's starts so.
        &["법인등록번호 700101-1083931"],
        &["법인등록번호 900303-3234569"],
    ];
    // By (whole, doubtful): the numbers covered and those left to staff.
    for (says, found) in covered
        .iter()
        .map(|rows| (*rows, (1, 0)))
        .chain(kept.iter().map(|rows| (*rows, (0, 0))))
        .chain(left_to_staff.iter().map(|rows| (*rows, (0, 1))))
    {
        let mut read = rows::rows(words(says), (900.0, 1200.0));
        let page = numbers::look(&read);
        assert_eq!((page.whole.len(), page.doubtful.len()), found, "{says:?}");
        assert!(!page.missed, "{says:?}");
        // The last number is the one asked about: what a reading of the paper keeps says a corporation's alone.
        let number = says
            .iter()
            .flat_map(|row| row.split(' '))
            .rfind(|word| word.len() == 14 && word.contains('-'))
            .unwrap_or_default();
        numbers::mask(&mut read, &page);
        assert_eq!(text(&read).contains(number), found == (0, 0), "{says:?}");
    }
}

#[test]
fn a_number_written_wide_is_one_and_a_longer_one_or_no_birth_dates_is_not() {
    for (says, whole) in [
        ("주민번호 ９００３０３－３２３４５６９", 1),
        ("900303―3234569", 1),
        // A digit more on either side, written wide too.
        ("1900303-3234569", 0),
        ("900303-32345691", 0),
        ("１900303-3234569", 0),
        // No birth date, its digits apart or without a dash.
        ("999999 - 9999999", 0),
        ("999999 9999999", 0),
    ] {
        let page = numbers::look(&rows::rows(words(&[says]), (900.0, 1200.0)));
        assert_eq!((page.whole.len(), page.missed), (whole, false), "{says}");
    }
}

/// A reader that reads a second number only once the first is covered, and no label of it.
#[derive(Default)]
struct ReadsMoreLater(AtomicBool);

#[async_trait::async_trait]
impl TextReader for ReadsMoreLater {
    async fn words(&self, _: &[u8]) -> anyhow::Result<Option<Vec<Word>>> {
        let later = self.0.swap(true, Ordering::Relaxed);
        let texts = if later {
            ["주민등록번호 700101-", "합성 대표 110111-1234569"]
        } else {
            ["주민등록번호 700101-1234567", "합성 대표"]
        };
        Ok(Some(words(&texts)))
    }
}

#[tokio::test]
async fn a_doubtful_number_read_only_after_the_covering_waits_for_staff_too() -> TestResult {
    let papers = papers(
        Arc::new(MemoryPapers::default()),
        Arc::new(ReadsMoreLater::default()),
    );
    let photo = Sheet::new(900, &["합성"]).photo()?;
    let paper = papers.mask(vec![photo.into()], false).await?;
    assert_eq!(paper.fronts, ["7001011"]);
    assert_eq!(paper.waits_for, Some(MaskingWait::Unsure));
    Ok(())
}

/// A reader sure of a page's words as far as these say.
struct Sure(Vec<f32>);

#[async_trait::async_trait]
impl TextReader for Sure {
    async fn words(&self, _: &[u8]) -> anyhow::Result<Option<Vec<Word>>> {
        let mut read = words(&vec!["합성"; self.0.len()]);
        for (word, sure) in read.iter_mut().zip(&self.0) {
            word.confidence = *sure;
        }
        Ok(Some(read))
    }
}

#[tokio::test]
async fn a_page_out_of_focus_is_to_be_taken_again_and_waits_for_staff() -> TestResult {
    let photo = Sheet::new(900, &["합성"]).photo()?;
    for (sure, unread, waits_for) in [
        (vec![99.0, 97.0, 60.0], None, None),
        (
            vec![99.0, 60.0, 60.0],
            Some(UnreadReason::NoText),
            Some(MaskingWait::Unread),
        ),
        (
            vec![],
            Some(UnreadReason::NoText),
            Some(MaskingWait::Unread),
        ),
    ] {
        let papers = papers(Arc::new(MemoryPapers::default()), Arc::new(Sure(sure)));
        let paper = papers.mask(vec![photo.clone().into()], false).await?;
        assert_eq!((paper.unread, paper.waits_for), (unread, waits_for));
    }
    Ok(())
}

#[tokio::test]
async fn a_paper_that_may_still_show_a_number_waits_for_staff() -> TestResult {
    // A label and no number beside or under it; none on a paper that always has one; a page the reader refuses.
    let labelled = Sheet::new(900, &["주민등록번호:", "합성 대표", "예시도"]);
    assert_eq!(
        painted(vec![labelled], false).await?.0.waits_for,
        Some(MaskingWait::Unsure)
    );
    let nameless = Sheet::new(900, &["인감증명서", "합성 대표"]);
    assert_eq!(
        painted(vec![nameless.clone()], true).await?.0.waits_for,
        Some(MaskingWait::Unsure)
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
        .mask(
            vec![nameless.photo()?.into(), refused.photo()?.into()],
            false,
        )
        .await?;
    assert_eq!(
        (paper.waits_for, paper.pages.len()),
        (Some(MaskingWait::Unread), 2)
    );
    // A reader that names the corners of a page upside down as it lies has the wrong end painted.
    let mut upside_down = Sheet::new(900, &["700101-1234567"]).turned(180.0);
    upside_down.corners_as_it_lies = true;
    let blank = Sheet::new(901, &[]);
    for sheets in [vec![upside_down.clone()], vec![blank, upside_down]] {
        assert_eq!(
            painted(sheets, false).await?.0.waits_for,
            Some(MaskingWait::StillShown)
        );
    }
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
        let drawn = pixels(&page.kept)?;
        assert_eq!(drawn.dimensions(), (2400, 1600));
        assert!(
            drawn.pixels().any(|pixel| pixel.0[0] < 64),
            "its text is drawn"
        );
        // A picture alone: no text beside it a covered number could be read from.
        assert_eq!(page.as_sent, None);
        assert!(!page.kept.windows(6).any(|part| part == b"700101"));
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
    assert_eq!(pixels(&opened.pages[0].kept)?.dimensions(), (900, 1200));
    // A larger one is read as large as it was sent, and kept smaller.
    let large = Sheet::new(3000, &["합성"]).photo()?;
    let opened = papers.opener.open(&large, 1, SOON).await?;
    let page = opened.ok_or("a large photo opens")?.pages.remove(0);
    let as_sent = page.as_sent.ok_or("it is read as it was sent")?;
    assert_eq!(pixels(&as_sent)?.dimensions(), (3000, 3300));
    assert_eq!(pixels(&page.kept)?.dimensions(), (2182, 2400));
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

/// Papers issued on the web are often PDFs that forbid printing or copying: encrypted, yet a reader opens them without
/// asking for anything. Only one that asks for a password is a paper that does not open. The files are [`pdf`]'s one page
/// encrypted by pypdf with an owner's password, and `asks-a-password` with a user's too.
#[tokio::test]
async fn a_pdf_that_forbids_printing_opens_and_one_that_asks_a_password_does_not() -> TestResult {
    let papers = papers(Arc::new(MemoryPapers::default()), Arc::new(NoReader));
    let plain = papers.opener.open(&pdf(1, "synthetic"), 1, SOON).await?;
    assert!(plain.is_some());
    for (kind, paper) in [
        (
            "RC4, 128 bits",
            &include_bytes!("papers/no-print-rc4-128.pdf")[..],
        ),
        (
            "AES, 128 bits",
            include_bytes!("papers/no-print-aes-128.pdf"),
        ),
        (
            "AES, 256 bits",
            include_bytes!("papers/no-print-aes-256.pdf"),
        ),
    ] {
        assert_eq!(papers.opener.open(paper, 1, SOON).await?, plain, "{kind}");
    }
    let locked = include_bytes!("papers/asks-a-password.pdf");
    assert_eq!(papers.opener.open(locked, 1, SOON).await?, None);
    Ok(())
}

/// `member_id`'s document of `kind` uploaded `days` ago, whose page staff are to paint: its id.
async fn waiting(
    pool: &PgPool,
    kept: &MemoryPapers,
    member_id: MemberId,
    kind: &str,
    days: i32,
) -> TestResult<DocumentId> {
    let document_id = DocumentId::now_v7();
    let object = format!("documents/{document_id}");
    // One of the old service's own kinds was brought here, never uploaded.
    let old = (kind == "license").then_some(kind);
    sqlx::query(
        "INSERT INTO member.document (document_id, member_id, kind, old_kind, source, object_key, sha256, media_type, bytes, \
                recorded_at, stored_at) \
         VALUES ($1, $2, CASE WHEN $6::text IS NULL THEN $3 ELSE 'other' END, $6, \
                CASE WHEN $6::text IS NULL THEN 'upload' ELSE 'import' END, $4, encode(sha256(convert_to($4, 'UTF8')), 'hex'), \
                'image/png', 1, now() - make_interval(days => $5), now())",
    )
    .bind(document_id)
    .bind(member_id)
    .bind(kind)
    .bind(&object)
    .bind(days)
    .bind(old)
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO member.document_reading \
                (reading_id, document_id, done_by, started_at, finished_at, pages, unread_fields, waits_for) \
         VALUES ($1, $1, 'machine', now(), now(), 1, '{}', 'unread')",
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
    run_in_production_database("member_papers_waiting", |admin| async move {
        let eraser = login(&admin, "foundation_member_erase").await?;
        let (stays, left) = (MemberId::now_v7(), MemberId::now_v7());
        for (member_id, versions) in [(stays, vec![false]), (left, vec![false, true])] {
            sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $1::text)")
                .bind(member_id)
                .execute(&admin)
                .await?;
            for (version, gone) in (1..).zip(versions) {
                sqlx::query(
                    "INSERT INTO member.member_version (member_id, version, kind, left_at) \
                     VALUES ($1, $2, 'person', CASE WHEN $3 THEN now() END)",
                )
                .bind(member_id)
                .bind(version)
                .bind(gone)
                .execute(&admin)
                .await?;
            }
        }
        let kept = MemoryPapers::default();
        let (shown, closed) = (ListingId::now_v7(), ListingId::now_v7());
        for (listing, state) in [(shown, "published"), (closed, "closed")] {
            listed(&admin, listing, (1, state, "none"), (stays, None), 0).await?;
        }
        let mut needed = Vec::new();
        for (listing, days) in [(Some(shown), 2), (Some(closed), 2), (None, 2), (None, 0)] {
            let document_id = waiting(&admin, &kept, stays, "title_deed", days).await?;
            if let Some(listing) = listing {
                sqlx::query(
                    "INSERT INTO member.listing_document (document_id, listing_id) VALUES ($1, $2)",
                )
                .bind(document_id)
                .bind(listing)
                .execute(&admin)
                .await?;
            }
            if listing == Some(shown) || days == 0 {
                needed.push(document_id);
            }
        }
        // What an old member held is painted however long that takes; what a member who left held is not.
        needed.push(waiting(&admin, &kept, stays, "license", 9).await?);
        waiting(&admin, &kept, left, "license", 0).await?;
        let keep = [
            ("consent_record", 1095),
            ("rejoin_check", 365),
            ("ownership_document", 30),
            ("access_record", 730),
            ("dispute_record", 1095),
        ]
        .map(|(kind, days)| (kind.to_owned(), days));
        erasure::end_past(&eraser, &kept, &keep).await?;
        let mut want: Vec<(MemberId, String)> = needed
            .iter()
            .map(|document_id| (stays, format!("documents/{document_id}/1.jpg")))
            .collect();
        want.sort();
        assert_eq!(kept.names(Area::Waiting), want);
        Ok(())
    })
    .await
}

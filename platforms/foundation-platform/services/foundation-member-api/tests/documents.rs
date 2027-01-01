//! Papers by address, on the migrated store: a member uploads one and it is read behind the upload; staff find every one,
//! see its values beside what we know, paint what the machine left and have it read again; and it goes, with all that was
//! read of it, once what it was for is over its days.

mod shared;

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use anyhow::Context as _;
use async_trait::async_trait;
use axum::http::Method;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::{
    document, erasure,
    membership::Role,
    nts::Registered,
    organization::Kind,
    paper_check,
    papers::{
        open,
        reader::{TextReader, Word},
        Area, PaperStore,
    },
    schema,
    vault::Vault,
    MemberKind, NewMember, Proof,
};
use foundation_shared_kernel::{ClaimId, DocumentId, ListingId, MemberId, OrganizationId};
use serde_json::{json, Value};
use shared::{
    rows,
    service::{left, member, person, send, verified, Rig, TaxOffice, TestVault},
    MemoryPapers, Sheet,
};
use sqlx::{postgres::PgPoolOptions, PgPool};
use uuid::Uuid;

const DOCUMENTS: &str = "/v1/me/documents";
const STAFF_DOCUMENTS: &str = "/v1/staff/documents";

/// The status and the problem's code of an answer.
fn refused(answer: &(u16, Value)) -> (u16, &str) {
    (answer.0, answer.1["code"].as_str().unwrap_or_default())
}

/// A paper of `kind` whose page staff are to paint, its page in `rig`'s store.
async fn waiting(
    rig: &Rig,
    member_id: MemberId,
    kind: &str,
    page: Vec<u8>,
) -> TestResult<DocumentId> {
    let document_id = rows::paper(&rig.admin, member_id, kind, Some("unread")).await?;
    let name = format!("documents/{document_id}/1.jpg");
    rig.papers
        .put(Area::Waiting, member_id, &name, page)
        .await?;
    Ok(document_id)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_paint_the_paper_left_to_them_and_its_painted_pages_alone_are_kept() -> TestResult {
    run_in_production_database("member_paper_review", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        let staff = rig.staff("staff-1")?;
        let member_id = member(&rig.admin, "sub-1", "합성 회원").await?;
        let gone = member(&rig.admin, "sub-2", "합성 회원").await?;
        left(&rig.admin, gone).await?;
        let page = Sheet::new(300, &["700101-1234567"]).photo()?;
        let deed = waiting(&rig, member_id, "title_deed", page.clone()).await?;
        let seal = waiting(&rig, member_id, "seal_certificate", page.clone()).await?;
        let theirs = waiting(&rig, gone, "title_deed", page).await?;
        let listing = ListingId::now_v7();
        rows::attach(&rig.admin, deed, listing).await?;

        let opened = format!("/v1/listings/{listing}/ownership/opened?since=2020-01-01T00:00:00Z");
        assert_eq!(
            rig.get(&rig.listing_service()?, &opened).await?.1["unpainted"],
            true
        );
        let mask = |paper: DocumentId| format!("{STAFF_DOCUMENTS}/{paper}/mask");
        let whole = json!({ "page": 1, "left": 0.0, "top": 0.0, "width": 0.5, "height": 1.0 });
        for (field, wrong) in [
            ("page", json!(2)),
            ("page", json!(0)),
            ("left", json!(-0.1)),
            ("height", json!(0.0)),
            ("width", json!(1.5)),
        ] {
            let mut one = whole.clone();
            one[field] = wrong;
            let answer = rig
                .post(&staff, &mask(deed), json!({ "regions": [one] }))
                .await?;
            assert_eq!(refused(&answer), (422, "paper_boxes"), "{field}");
        }
        for nobodys in [theirs, DocumentId::now_v7()] {
            let answer = rig
                .post(&staff, &mask(nobodys), json!({ "regions": [] }))
                .await?;
            assert_eq!(refused(&answer), (404, "no_such_paper"));
        }
        // The painted page alone is kept, and a second painting is over the first.
        let right = json!({ "page": 1, "left": 0.5, "top": 0.0, "width": 0.5, "height": 1.0 });
        let name = format!("documents/{deed}/1.jpg");
        for (region, black) in [(whole, false), (right, true)] {
            let (status, seen) = rig
                .post(&staff, &mask(deed), json!({ "regions": [region] }))
                .await?;
            assert_eq!((status, &seen["masking"]), (200, &json!("done")), "{seen}");
            assert_eq!(rig.papers.get(Area::Waiting, member_id, &name).await?, None);
            let kept = rig.papers.get(Area::Kept, member_id, &name).await?;
            let kept = open::pixels(&kept.ok_or("no page")?)?;
            assert!(kept.get_pixel(kept.width() / 4, 5).0[0] < 32);
            assert_eq!(kept.get_pixel(kept.width() * 3 / 4, 5).0[0] < 32, black);
        }
        // Painted, and not opened from the listing yet.
        let (_, listing_hears) = rig.get(&rig.listing_service()?, &opened).await?;
        assert_eq!(
            listing_hears,
            json!({ "title_deed": false, "unpainted": false, "owners": 0,
                    "powers_of_attorney": [], "seal_certificates": [] })
        );
        // Nothing to paint is said with no region.
        assert_eq!(
            rig.post(&staff, &mask(seal), json!({ "regions": [] }))
                .await?
                .0,
            200
        );
        let waiting: BTreeSet<MemberId> = rig
            .papers
            .names(Area::Waiting)
            .into_iter()
            .map(|(whose, _)| whose)
            .collect();
        assert_eq!(
            waiting,
            [gone].into(),
            "the paper of the one who left goes with them"
        );
        // Who painted is in its history; what the machine made of it stands.
        let (_, seen) = rig
            .get(&staff, &format!("{STAFF_DOCUMENTS}/{deed}"))
            .await?;
        let by: Vec<(&Value, &Value)> = seen["history"]
            .as_array()
            .ok_or("no history")?
            .iter()
            .map(|one| (&one["made_by_staff_id"], &one["masked"]))
            .collect();
        let (staff_painted, read) = (
            (&json!("staff-1"), &json!(true)),
            (&json!(null), &json!(false)),
        );
        assert_eq!(by, [staff_painted, staff_painted, read]);
        assert_eq!(
            (&seen["state"], &seen["reason"]),
            (&json!("failed"), &json!("no_text"))
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_deed_opened_from_its_listing_was_looked_at_when_it_had_a_page_to_show() -> TestResult {
    run_in_production_database("member_deed_looked_at", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        let staff = rig.staff("staff-1")?;
        let member_id = member(&rig.admin, "sub-1", "합성 회원").await?;
        let page = Sheet::new(300, &["합성"]).photo()?;
        let shown = waiting(&rig, member_id, "title_deed", page).await?;
        let unread = rows::unread(&rig.admin, member_id, "title_deed").await?;
        let painted = json!({ "regions": [] });
        let answer = rig
            .post(&staff, &format!("{STAFF_DOCUMENTS}/{shown}/mask"), painted)
            .await?;
        assert_eq!(answer.0, 200, "{}", answer.1);
        for (paper, looked) in [(shown, true), (unread, false)] {
            let listing = ListingId::now_v7();
            rows::attach(&rig.admin, paper, listing).await?;
            rig.get(&staff, &format!("/v1/staff/listings/{listing}/ownership"))
                .await?;
            let opened =
                format!("/v1/listings/{listing}/ownership/opened?since=2020-01-01T00:00:00Z");
            assert_eq!(
                rig.get(&rig.listing_service()?, &opened).await?.1["title_deed"],
                looked
            );
        }
        // A page says whether another follows, and the next one goes on from it.
        let sent = rows::asked(&rig.admin, member_id, "title_deed", 0).await?;
        for list in [
            format!("/v1/staff/members/{member_id}/documents?page_size=1"),
            {
                let listing = ListingId::now_v7();
                rows::attach(&rig.admin, shown, listing).await?;
                rows::attach(&rig.admin, sent, listing).await?;
                format!("/v1/staff/listings/{listing}/ownership?page_size=1")
            },
        ] {
            let (_, first) = rig.get(&staff, &list).await?;
            let next = first["next_page_token"].as_str().ok_or("no more")?;
            let (_, last) = rig
                .get(&staff, &format!("{list}&page_token={next}"))
                .await?;
            let of = |page: &Value| page["items"][0]["document_id"].clone();
            assert_eq!([of(&first), of(&last)], [json!(sent), json!(shown)]);
            assert_eq!(last["next_page_token"], json!(null));
        }
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_find_every_paper_one_no_claim_uses_and_one_that_was_never_read() -> TestResult {
    run_in_production_database("member_staff_documents", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        let staff = rig.staff("staff-1")?;
        let name = "합성 회원";
        let member_id = member(&rig.admin, "sub-1", name).await?;
        let unopened = member(&rig.admin, "sub-2", name).await?;
        sqlx::query(
            "INSERT INTO member.contact_version (contact_id, version, member_id, name) \
             SELECT contact_id, version + 1, member_id, 'synthetic' FROM member.contact WHERE member_id = $1",
        )
        .bind(unopened)
        .execute(&rig.admin)
        .await?;
        let gone = member(&rig.admin, "sub-3", name).await?;
        left(&rig.admin, gone).await?;
        rows::paper(&rig.admin, gone, "title_deed", Some("unread")).await?;
        // Unread by the machine; read whole for no claim; one no reading came to in its hour; and one just sent.
        let seal = rows::paper(&rig.admin, unopened, "seal_certificate", Some("unread")).await?;
        let certificate = rows::paper(&rig.admin, member_id, "business_certificate", None).await?;
        let read = json!({ "representatives_missing": false, "values": [{
            "field": "trade_name", "text": "합성 상호", "confidence": 91.5,
            "region": { "page": 1, "left": 0.1, "top": 0.2, "width": 0.3, "height": 0.1 },
        }] });
        rows::read(&rig.admin, (certificate, member_id), &read).await?;
        let late = rows::asked(&rig.admin, member_id, "title_deed", 2).await?;
        let listing_id = ListingId::now_v7();
        rows::listing(&rig.admin, listing_id, (1, "unpublished", "in_review"), (member_id, None), 0).await?;
        rows::attach(&rig.admin, late, listing_id).await?;
        // One no reading came to either, which nothing that waits for staff was sent with.
        rows::asked(&rig.admin, gone, "title_deed", 2).await?;
        let sent = rows::asked(&rig.admin, member_id, "title_deed", 0).await?;

        let (status, seen) = rig.get(&staff, &format!("{STAFF_DOCUMENTS}?show=all")).await?;
        let told: Vec<Value> = seen["items"]
            .as_array()
            .ok_or("no papers")?
            .iter()
            .map(|row| json!([row["document_id"], row["member_name"], row["state"], row["reason"], row["masking"]]))
            .collect();
        assert_eq!(status, 200);
        assert_eq!(
            told,
            [
                json!([sent, name, "waiting", null, "running"]),
                json!([late, name, "failed", "no_answer", "running"]),
                json!([certificate, name, "read", null, "done"]),
                json!([seal, null, "failed", "no_text", "waiting"]),
            ],
            "{seen}"
        );
        assert!(!seen.to_string().contains("합성 상호"), "no value read of a paper is in the list");
        assert_eq!((&seen["attention"], &seen["next_page_token"]), (&json!(2), &json!(null)));

        // The count is of the very rows staff are to look at, a page at a time.
        let (_, first) = rig.get(&staff, &format!("{STAFF_DOCUMENTS}?page_size=1")).await?;
        assert_eq!((&first["attention"], &first["items"][0]["document_id"]), (&json!(2), &json!(late)));
        let next = first["next_page_token"].as_str().ok_or("no next page")?;
        let (_, second) = rig.get(&staff, &format!("{STAFF_DOCUMENTS}?page_size=1&page_token={next}")).await?;
        assert_eq!((&second["items"][0]["document_id"], &second["next_page_token"]), (&json!(seal), &json!(null)));
        assert_eq!((&second["attention"], &second["last_30_days"]), (&json!(null), &json!(null)));

        let (status, one) = rig.get(&staff, &format!("{STAFF_DOCUMENTS}/{certificate}")).await?;
        assert_eq!((status, &one["member_name"]), (200, &json!(name)), "{one}");
        assert_eq!(one["pages"].as_array().map(Vec::len), Some(1));
        let fields = one["fields"].as_array().ok_or("no fields")?;
        assert_eq!((&fields[1]["text"], &fields[1]["region"]["page"]), (&json!("합성 상호"), &json!(1)));
        assert_eq!((&fields[0]["field"], &fields[0]["read"]), (&json!("registration_number"), &json!(false)));
        let none = rig.get(&staff, &format!("{STAFF_DOCUMENTS}/{}", Uuid::now_v7())).await?;
        assert_eq!(refused(&none), (404, "no_such_document"));
        // The member sees their own and no one else's.
        let mine = rig.member("sub-1")?;
        let (_, theirs) = rig.get(&mine, &format!("{DOCUMENTS}/{certificate}")).await?;
        assert_eq!(theirs["certificate"]["trade_name"], "합성 상호");
        assert_eq!(refused(&rig.get(&mine, &format!("{DOCUMENTS}/{seal}")).await?), (404, "no_such_document"));

        let looks: Vec<(String, String)> = sqlx::query_as(
            "SELECT action, object_id FROM audit.event WHERE action IN ('staff.list', 'staff.read') ORDER BY event_id",
        )
        .fetch_all(&rig.admin)
        .await?;
        let list = ("staff.list".to_owned(), STAFF_DOCUMENTS.to_owned());
        let view = ("staff.read".to_owned(), certificate.to_string());
        assert_eq!(looks, [list.clone(), list.clone(), list, view]);
        Ok(())
    })
    .await
}

/// What a value was compared with, the result, and why it is unknown.
fn compared(field: &Value) -> Vec<(&str, &str, &str)> {
    field["compared"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|one| {
            let word = |name: &str| one[name].as_str().unwrap_or_default();
            (word("with"), word("result"), word("why"))
        })
        .collect()
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_title_deeds_owners_are_shown_beside_the_lister_and_the_business_that_lists() -> TestResult
{
    run_in_production_database("member_title_deed", |admin| async move {
        let name = "합성 대표";
        let office = TaxOffice::of(&[]);
        office.holds("9998100001", "1101111234569", &[name]);
        let rig = Rig::with(admin, office).await?;
        let staff = rig.staff("staff-1")?;
        let owner = member(&rig.admin, "sub-1", name).await?;
        verified(&rig.admin, owner, Some(name)).await?;
        let claim = json!({
            "kind": "business", "registration_number": "9998100001", "opened_on": "2020-01-01",
            "representative_name": name, "trade_name": "합성 상호", "address": "예시도 예시시 예시로 99",
            "corporate_registration_number": "110111-1234569",
        });
        assert_eq!(rig.post(&rig.member("sub-1")?, "/v1/me/claims", claim).await?.0, 200);
        sqlx::query("UPDATE member.claim SET placed_at = now(), unresolved_reason = 'unresolved'")
            .execute(&rig.admin)
            .await?;
        assert_eq!(rig.decide().await?, 1);
        let business: OrganizationId = sqlx::query_scalar("SELECT organization_id FROM member.claim").fetch_one(&rig.admin).await?;
        let listing = ListingId::now_v7();
        rows::listing(&rig.admin, listing, (1, "unpublished", "in_review"), (owner, Some(business)), 0).await?;
        let deed = rows::paper(&rig.admin, owner, "title_deed", None).await?;
        rows::attach(&rig.admin, deed, listing).await?;
        let value = |field: &str, text: &str| json!({ "field": field, "text": text, "confidence": 90.0, "region": null });
        let read = json!({ "representatives_missing": false, "values": [
            value("address", "예시도 예시시 예시동 1-1"), value("owner", "합성대표"), value("owner", "주식회사합성"),
            value("corporate_registration_number", "1101111234569"),
        ] });
        rows::read(&rig.admin, (deed, owner), &read).await?;
        sqlx::query("UPDATE member.document_reading SET address = '예시도 예시시 예시동 1-1' WHERE document_id = $1")
            .bind(deed)
            .execute(&rig.admin)
            .await?;

        let ownership = format!("/v1/staff/listings/{listing}/ownership");
        let place = "UPDATE member.document_reading SET placed_at = now(), place_id = $2 WHERE document_id = $1";
        // The deed's address placed where the listing is, then at a number found to be that place's.
        rows::one_place(&rig.admin, "place-that-was", "place-1").await?;
        for (located, why, at) in [("unknown", "being_placed", None), ("same", "", Some("place-1")), ("same", "", Some("place-that-was"))] {
            if let Some(at) = at {
                sqlx::query(place).bind(deed).bind(at).execute(&rig.admin).await?;
            }
            let (status, seen) = rig.get(&staff, &ownership).await?;
            assert_eq!((status, seen["items"].as_array().map(Vec::len)), (200, Some(1)), "{seen}");
            let fields = &seen["items"][0]["fields"];
            assert_eq!(compared(&fields[0]), [("listing_place", located, why)]);
            // The 대표's own name is written as one word on a deed.
            assert_eq!(compared(&fields[1]), [("lister", "same", ""), ("representative", "same", "")]);
            assert_eq!(compared(&fields[2]), [("lister", "different", ""), ("representative", "different", "")]);
            assert_eq!(compared(&fields[3]), [("representative", "same", "")]);
        }
        // The look is kept for the review it was in, and goes with the paper it was at.
        let opened = |listing: ListingId, since: &str| format!("/v1/listings/{listing}/ownership/opened?since={since}");
        for (path, title_deed) in [
            (opened(listing, "2020-01-01T00:00:00Z"), true),
            (opened(listing, "2999-01-01T00:00:00Z"), false),
            (opened(ListingId::now_v7(), "2020-01-01T00:00:00Z"), false),
        ] {
            let (_, said) = rig.get(&rig.listing_service()?, &path).await?;
            assert_eq!((&said["title_deed"], &said["owners"]), (&json!(title_deed), &json!(if title_deed { 2 } else { 0 })));
        }
        // Another owner's 위임장 and 인감증명서 count once staff opened them, from this listing alone.
        let mut papers = Vec::new();
        for kind in ["power_of_attorney", "seal_certificate"] {
            let paper = rows::paper(&rig.admin, owner, kind, None).await?;
            rows::attach(&rig.admin, paper, listing).await?;
            papers.push(paper);
        }
        for given in [json!([[], []]), json!([[papers[0]], [papers[1]]])] {
            let (_, said) = rig.get(&rig.listing_service()?, &opened(listing, "2020-01-01T00:00:00Z")).await?;
            assert_eq!(json!([said["powers_of_attorney"], said["seal_certificates"]]), given);
            assert_eq!(rig.get(&staff, &ownership).await?.0, 200);
        }
        // Its owner left: no one's to see while it waits for the erasure.
        left(&rig.admin, owner).await?;
        assert_eq!(rig.get(&staff, &ownership).await?.1["items"], json!([]));
        sqlx::query("DELETE FROM member.listing_document").execute(&rig.admin).await?;
        let path = opened(listing, "2020-01-01T00:00:00Z");
        assert_eq!(rig.get(&rig.listing_service()?, &path).await?.1["title_deed"], false);
        Ok(())
    })
    .await
}

/// The vault, the papers' store and their reader, each of which finds the store's one connection free or fails.
#[derive(Clone)]
struct Beyond(PgPool, Arc<MemoryPapers>);

/// A photo like no other, `side` pixels each way.
fn photo(side: u32) -> TestResult<Vec<u8>> {
    Ok(open::jpeg(&image::RgbImage::new(side, side))?)
}

/// How many pixels each way the photos are that the store does not keep, and that the reader does not read.
const NOT_KEPT: u32 = 9;
const NOT_READ: u32 = 7;

fn is(photo: &[u8], side: u32) -> bool {
    foundation_media_originals::dimensions(photo) == Some((side, side))
}

impl Beyond {
    async fn asked(&self) -> anyhow::Result<()> {
        tokio::time::timeout(Duration::from_secs(5), self.0.acquire())
            .await
            .context("the store's connection is held while others are waited for")??;
        Ok(())
    }
}

#[async_trait]
impl Vault for Beyond {
    async fn seal(
        &self,
        member: MemberId,
        column: &str,
        id: Uuid,
        value: &str,
    ) -> anyhow::Result<Vec<u8>> {
        self.asked().await?;
        TestVault.seal(member, column, id, value).await
    }
    async fn unseal(
        &self,
        member: MemberId,
        column: &str,
        id: Uuid,
        sealed: &[u8],
    ) -> anyhow::Result<String> {
        self.asked().await?;
        TestVault.unseal(member, column, id, sealed).await
    }
    async fn lookup(&self, contact: &str) -> anyhow::Result<Vec<u8>> {
        self.asked().await?;
        TestVault.lookup(contact).await
    }
    async fn proof(&self, said: &str) -> anyhow::Result<Vec<u8>> {
        self.asked().await?;
        TestVault.proof(said).await
    }
    async fn identity(&self, hashed: &str) -> anyhow::Result<Vec<u8>> {
        self.asked().await?;
        TestVault.identity(hashed).await
    }
}

#[async_trait]
impl PaperStore for Beyond {
    async fn put(
        &self,
        area: Area,
        member: MemberId,
        name: &str,
        body: Vec<u8>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(!is(&body, NOT_KEPT), "synthetic");
        self.asked().await?;
        self.1.put(area, member, name, body).await
    }
    async fn get(
        &self,
        area: Area,
        member: MemberId,
        name: &str,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        self.asked().await?;
        self.1.get(area, member, name).await
    }
    async fn delete(&self, area: Area, member: MemberId, name: Option<&str>) -> anyhow::Result<()> {
        self.asked().await?;
        self.1.delete(area, member, name).await
    }
    async fn view_url(
        &self,
        area: Area,
        member: MemberId,
        name: &str,
        lasts: Duration,
    ) -> anyhow::Result<String> {
        self.asked().await?;
        self.1.view_url(area, member, name, lasts).await
    }
}

#[async_trait]
impl TextReader for Beyond {
    async fn words(&self, page: &[u8]) -> anyhow::Result<Option<Vec<Word>>> {
        anyhow::ensure!(!is(page, NOT_READ), "synthetic");
        self.asked().await?;
        Ok(Some(shared::words(&[
            "등록번호 : 999-99-00001",
            "상호 : 합성 상회",
        ])))
    }
}

/// The service with [`Beyond`] beyond it, on one connection, and a member who signed up on it: their token and id.
#[expect(
    clippy::disallowed_methods,
    reason = "one connection of the test's own"
)]
async fn on_one_connection(admin: PgPool) -> TestResult<(Rig, String, MemberId)> {
    let pool = login(&admin, "foundation_member").await?;
    let one = PgPoolOptions::new()
        .max_connections(1)
        .connect_with((*pool.connect_options()).clone())
        .await?;
    let beyond = Arc::new(Beyond(one.clone(), Arc::default()));
    let papers = Arc::new(shared::papers(beyond.clone(), beyond.clone()));
    let rig = Rig::on(admin, one, |state| {
        state.vault = beyond;
        state.papers = papers;
    })
    .await?;
    let new = NewMember {
        kind: MemberKind::Person,
        identity_token: String::new(),
        consents: Vec::new(),
    };
    let state = &rig.state;
    let person = person("synthetic-ci", "합성 회원");
    let ci_hmac = state.vault.identity(&person.ci).await?;
    let proof = Proof::Verified(&ci_hmac, &person);
    let joined = state
        .queries
        .sign_up(&state.pool, state.vault.as_ref(), "sub-1", &new, proof)
        .await?
        .ok_or("no member")?;
    let member_id = joined["member_id"]
        .as_str()
        .ok_or("no member id")?
        .parse()?;
    let theirs = rig.member("sub-1")?;
    Ok((rig, theirs, member_id))
}

/// `who` uploads `photo` as a paper of `kind`.
async fn upload(rig: &Rig, who: &str, kind: &str, photo: Vec<u8>) -> TestResult<(u16, Value)> {
    let said = match kind {
        "power_of_attorney" | "seal_certificate" => "&statement=2026-12-24",
        _ => "",
    };
    let path = format!("{DOCUMENTS}?kind={kind}{said}");
    send(&rig.app, Method::POST, &path, who, ("image/jpeg", photo)).await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn no_request_holds_the_stores_connection_while_it_waits_for_others() -> TestResult {
    run_in_production_database("member_waits", |admin| async move {
        let (rig, theirs, member_id) = on_one_connection(admin).await?;
        let staff = rig.staff("staff-1")?;
        let (status, me) = rig.get(&theirs, "/v1/me").await?;
        assert_eq!(
            (status, &me["contact"]["phone"]),
            (200, &json!("01000000000"))
        );
        let office = rows::organization(&rig.admin, Kind::Brokerage, "99999-2099-00001").await?;
        rows::place(&rig.admin, office, member_id, Role::Representative, "staff").await?;
        let (status, people) = rig
            .get(&theirs, &format!("/v1/organizations/{office}/members"))
            .await?;
        assert_eq!(
            (status, people.as_array().map(Vec::len)),
            (200, Some(1)),
            "{people}"
        );
        // A paper's whole way: uploaded, read, seen by its member and by staff.
        let (status, sent) = upload(&rig, &theirs, "business_certificate", photo(8)?).await?;
        assert_eq!((status, &sent["state"]), (200, &json!("waiting")), "{sent}");
        assert!(document::read::next(&rig.state).await?);
        let document_id = sent["document_id"].as_str().ok_or("no paper")?;
        let (_, seen) = rig
            .get(&theirs, &format!("{DOCUMENTS}/{document_id}"))
            .await?;
        assert_eq!(
            seen["certificate"]["registration_number"], "9999900001",
            "{seen}"
        );
        for path in [
            STAFF_DOCUMENTS.to_owned(),
            format!("{STAFF_DOCUMENTS}/{document_id}"),
            format!("/v1/staff/members/{member_id}/documents"),
            format!("/v1/staff/members/{member_id}/memberships"),
        ] {
            let (status, seen) = rig.get(&staff, &path).await?;
            assert_eq!(status, 200, "{path}: {seen}");
        }
        // One that is not kept, and one that does not open, which is the member's to send again.
        let failed = upload(&rig, &theirs, "business_certificate", photo(NOT_KEPT)?).await?;
        assert_eq!(failed.0, 503, "{}", failed.1);
        // A file is what its first bytes say, whatever its request does.
        for (file, says) in [
            (&b"\xFF\xD8\xFFsynthetic"[..], (422, "unreadable")),
            (b"GIF89a synthetic", (415, "photo_type")),
            (b"", (422, "empty")),
        ] {
            let sent = upload(&rig, &theirs, "business_certificate", file.to_vec()).await?;
            assert_eq!(refused(&sent), says);
        }
        assert_eq!(
            refused(&upload(&rig, &theirs, "other", photo(8)?).await?),
            (422, "kind")
        );
        assert_eq!(
            refused(&upload(&rig, &theirs, "title_deed", photo(8)?).await?),
            (422, "listing")
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_day_has_its_uploads_a_failed_one_is_none_and_one_file_is_one_paper() -> TestResult {
    run_in_production_database("member_uploads", |admin| async move {
        let (rig, theirs, member_id) = on_one_connection(admin).await?;
        let words = &schema()?["x-member"];
        for (kind, limit) in [
            ("business_certificate", "certificates"),
            ("power_of_attorney", "business_documents"),
        ] {
            let per_day = words[limit]["per_day"].as_u64().ok_or("no daily limit")?;
            // A failure that is not the member's takes nothing from their day, once it can no longer be on its way.
            assert_eq!(upload(&rig, &theirs, kind, photo(NOT_KEPT)?).await?.0, 503);
            for _ in 1..per_day {
                rows::unread(&rig.admin, member_id, kind).await?;
            }
            let too_many = upload(&rig, &theirs, kind, photo(8)?).await?;
            assert_eq!(refused(&too_many), (429, "too_many_uploads"), "{kind}");
            sqlx::query("UPDATE member.document SET recorded_at = now() - interval '6 minutes' WHERE stored_at IS NULL")
                .execute(&rig.admin)
                .await?;
            let (status, last) = upload(&rig, &theirs, kind, photo(8)?).await?;
            assert_eq!(status, 200, "{last}");
            assert_eq!(refused(&upload(&rig, &theirs, kind, photo(10)?).await?), (429, "too_many_uploads"));
            let (status, again) = upload(&rig, &theirs, kind, photo(8)?).await?;
            assert_eq!((status, &again["document_id"]), (200, &last["document_id"]), "counted once");
        }
        // Each time a mandate's paper is handed in its member says it is genuine, and no other paper asks for that.
        for asked in ["kind=power_of_attorney", "kind=business_certificate&statement=2026-12-24"] {
            let path = format!("{DOCUMENTS}?{asked}");
            let answer = send(&rig.app, Method::POST, &path, &theirs, ("image/jpeg", photo(8)?)).await?;
            assert_eq!(refused(&answer), (422, "paper_statement"), "{asked}");
        }
        let said: Vec<(String, i64)> = sqlx::query_as(
            "SELECT s.words, count(*) FROM member.paper_statement s JOIN member.document d USING (document_id, member_id) \
             WHERE d.kind = 'power_of_attorney' AND s.member_id = $1 GROUP BY s.words",
        )
        .bind(member_id)
        .fetch_all(&rig.admin)
        .await?;
        assert_eq!(said, [("2026-12-24".to_owned(), 2)]);
        Ok(())
    })
    .await
}

/// How the paper `document_id` stands to staff: its state, why, its painting and how often it was read or painted.
async fn stands(rig: &Rig, staff: &str, document_id: &str) -> TestResult<Value> {
    let (_, seen) = rig
        .get(staff, &format!("{STAFF_DOCUMENTS}/{document_id}"))
        .await?;
    let times = seen["history"].as_array().map(Vec::len);
    Ok(json!([
        seen["state"],
        seen["reason"],
        seen["masking"],
        times
    ]))
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_paper_is_read_once_until_other_rules_or_staff_ask_and_within_the_days_reading(
) -> TestResult {
    run_in_production_database("member_readings", |admin| async move {
        let (rig, theirs, member_id) = on_one_connection(admin).await?;
        let staff = rig.staff("staff-1")?;
        let kind = "business_certificate";
        let next = || document::read::next(&rig.state);
        let paper = |answer: &(u16, Value)| answer.1["document_id"].as_str().map(str::to_owned).ok_or("no paper");
        let first = paper(&upload(&rig, &theirs, kind, photo(8)?).await?)?;
        assert_eq!((next().await?, next().await?), (true, false));
        let read = json!(["partly_read", null, "done", 1]);
        assert_eq!(stands(&rig, &staff, &first).await?, read);
        // Sent again it is not read again, until other rules read.
        assert_eq!(paper(&upload(&rig, &theirs, kind, photo(8)?).await?)?, first);
        assert!(!next().await?);
        sqlx::query("UPDATE member.document_reading SET rules = NULL").execute(&rig.admin).await?;
        assert_eq!(paper(&upload(&rig, &theirs, kind, photo(8)?).await?)?, first);
        assert!(next().await?);
        assert_eq!(stands(&rig, &staff, &first).await?, json!(["partly_read", null, "done", 2]));
        // Staff have it read again, three times a day, and not while it is to be read.
        let again = format!("{STAFF_DOCUMENTS}/{first}/reading");
        for _ in 0..3 {
            let (status, row) = rig.post(&staff, &again, json!({})).await?;
            assert_eq!((status, &row["state"]), (202, &json!("waiting")), "{row}");
            assert_eq!(rig.post(&staff, &again, json!({})).await?.0 / 100, 4);
            assert!(next().await?);
        }
        assert_eq!(refused(&rig.post(&staff, &again, json!({})).await?), (429, "too_many_readings"));
        // A reader that does not answer is asked again in a minute, and the paper left to staff after an hour.
        let unread = paper(&upload(&rig, &theirs, kind, photo(NOT_READ)?).await?)?;
        assert_eq!((next().await?, next().await?), (true, false));
        assert_eq!(stands(&rig, &staff, &unread).await?, json!(["reading", null, "running", 1]));
        let long_ago = "UPDATE member.document_reading SET recorded_at = now() - make_interval(hours => $1), \
             started_at = CASE WHEN $2 THEN now() - make_interval(hours => $1) END WHERE finished_at IS NULL";
        sqlx::query(long_ago).bind(2).bind(true).execute(&rig.admin).await?;
        assert!(next().await?);
        assert_eq!(stands(&rig, &staff, &unread).await?, json!(["failed", "no_answer", "waiting", 1]));

        // Once the day's reading is used up, theirs or everyone's, an upload waits for the next day; what the bucket will
        // not keep that long goes to staff, whose pages are none of the day's.
        let other = member(&rig.admin, "sub-2", "합성 회원").await?;
        rows::paper(&rig.admin, other, "title_deed", None).await?;
        let set = "UPDATE member.document_reading r SET pages = $1 FROM member.document d \
             WHERE d.document_id = r.document_id AND d.member_id = $2 AND r.finished_at IS NOT NULL AND NOT r.held";
        let schema = schema()?;
        for (turn, limit, whose) in [(20, "read_pages_per_member", member_id), (21, "read_pages_per_day", other)] {
            let most = schema["x-member"]["papers"][limit].as_i64().ok_or("no limit")?;
            sqlx::query(set).bind(i16::try_from(most)?).bind(whose).execute(&rig.admin).await?;
            let late = paper(&upload(&rig, &theirs, kind, photo(turn)?).await?)?;
            assert!(!next().await?, "{limit}");
            assert_eq!(stands(&rig, &staff, &late).await?, json!(["waiting", null, "running", 1]));
            sqlx::query(long_ago).bind(21).bind(false).execute(&rig.admin).await?;
            assert!(next().await?, "{limit}");
            assert_eq!(stands(&rig, &staff, &late).await?, json!(["failed", "no_answer", "waiting", 1]));
            sqlx::query(set).bind(1_i16).bind(whose).execute(&rig.admin).await?;
        }
        let late = paper(&upload(&rig, &theirs, kind, photo(22)?).await?)?;
        assert!(next().await?, "there is room again");
        assert_eq!(stands(&rig, &staff, &late).await?, read);
        Ok(())
    })
    .await
}

/// An agent's claim of `owner` numbered `number` with its two papers, both read, decided `days` ago if at all.
async fn agents_claim(
    pool: &PgPool,
    owner: MemberId,
    number: &str,
    days: Option<i32>,
) -> TestResult<(ClaimId, [DocumentId; 2])> {
    let papers = [
        read_paper(pool, owner, "power_of_attorney").await?,
        read_paper(pool, owner, "seal_certificate").await?,
    ];
    let claim_id = ClaimId::now_v7();
    sqlx::query(
        "INSERT INTO member.claim (claim_id, member_id, kind, registration_number, state, state_reason, opened_on, \
                trade_name, address, power_of_attorney_id, seal_certificate_id) \
         VALUES ($1, $2, 'business', $3, CASE WHEN $4 THEN 'refused' ELSE 'waiting' END, \
                CASE WHEN $4 THEN 'other' ELSE 'delegated' END, '2020-01-01', '합성 상호', '예시도', $5, $6)",
    )
    .bind(claim_id)
    .bind(owner)
    .bind(number)
    .bind(days.is_some())
    .bind(papers[0])
    .bind(papers[1])
    .execute(pool)
    .await?;
    if let Some(days) = days {
        sqlx::query(
            "INSERT INTO member.claim_decision (claim_id, step, state, state_reason, by_staff_id, note, recorded_at) \
             VALUES ($1, 1, 'refused', 'other', 'staff-1', '합성', now() - make_interval(days => $2))",
        )
        .bind(claim_id)
        .bind(days)
        .execute(pool)
        .await?;
    }
    Ok((claim_id, papers))
}

/// A paper of `owner` read twice, a name on it each time.
async fn read_paper(pool: &PgPool, owner: MemberId, kind: &str) -> TestResult<DocumentId> {
    let document_id = rows::paper(pool, owner, kind, None).await?;
    let named = json!({ "representatives_missing": false, "values": [
        { "field": "owner", "text": "합성 주인", "confidence": 99.0, "region": null } ] });
    rows::read(pool, (document_id, owner), &named).await?;
    sqlx::query(
        "INSERT INTO member.document_reading (reading_id, document_id, done_by, by_staff_id, started_at, finished_at, \
                pages, unread_fields, read_values) \
         SELECT gen_random_uuid(), document_id, done_by, 'staff-1', now(), now(), pages, unread_fields, read_values \
         FROM member.document_reading WHERE document_id = $1",
    )
    .bind(document_id)
    .execute(pool)
    .await?;
    Ok(document_id)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_paper_goes_with_all_that_was_read_once_what_it_was_for_is_over_its_days() -> TestResult {
    run_in_production_database("member_paper_expiry", |admin| async move {
        let eraser = login(&admin, "foundation_member_erase").await?;
        let owner = member(&admin, "sub-1", "합성 회원").await?;
        // Closed 31 days ago, closed 29 days ago, and still shown.
        let (long_closed, just_closed, shown) = (ListingId::now_v7(), ListingId::now_v7(), ListingId::now_v7());
        for (listing, version, state, days) in [
            (long_closed, 1, "published", 40),
            (long_closed, 2, "closed", 31),
            (just_closed, 1, "closed", 29),
            (shown, 1, "published", 40),
        ] {
            rows::listing(&admin, listing, (version, state, "none"), (owner, None), days).await?;
        }
        let mut deeds = Vec::new();
        for listings in [vec![long_closed], vec![long_closed, shown], vec![just_closed]] {
            let deed = read_paper(&admin, owner, "title_deed").await?;
            for listing in listings {
                rows::attach(&admin, deed, listing).await?;
            }
            deeds.push(deed);
        }
        let old = agents_claim(&admin, owner, "9999900001", Some(31)).await?;
        let recent = agents_claim(&admin, owner, "9999900004", Some(29)).await?;
        let undecided = agents_claim(&admin, owner, "9999900005", None).await?;
        // Uploads that broke off: a day ago, and one that may still be going.
        let mut broken = Vec::new();
        for hours in [25, 1] {
            let document_id = rows::unread(&admin, owner, "power_of_attorney").await?;
            sqlx::query(
                "UPDATE member.document SET stored_at = NULL, recorded_at = now() - make_interval(hours => $2) \
                 WHERE document_id = $1",
            )
            .bind(document_id)
            .bind(hours)
            .execute(&admin)
            .await?;
            broken.push(document_id);
        }
        let keep = [("consent_record", 1095), ("rejoin_check", 365), ("ownership_document", 30), ("access_record", 730), ("dispute_record", 1095)]
            .map(|(kind, days)| (kind.to_owned(), days));
        let papers = MemoryPapers::default();
        erasure::end_past(&eraser, &papers, &keep).await?;
        // Only the paper on the one listing closed past its days, the papers of the one claim decided past them and the
        // upload that broke off go, each file first, then its rows.
        let gone: BTreeSet<DocumentId> = [deeds[0], old.1[0], old.1[1], broken[0]].into();
        let files: BTreeSet<(MemberId, Option<String>)> = papers.deleted().into_iter().collect();
        assert_eq!(files, gone.iter().map(|id| (owner, Some(format!("documents/{id}")))).collect());
        let kept: BTreeSet<DocumentId> = sqlx::query_scalar("SELECT document_id FROM member.document")
            .fetch_all(&admin)
            .await?
            .into_iter()
            .collect();
        let want = [deeds[1], deeds[2], recent.1[0], recent.1[1], undecided.1[0], undecided.1[1], broken[1]];
        assert_eq!(kept, want.into());
        // Not one of its readings stays, the older ones no more than the newest; the claim and its decision do.
        let readings: i64 = sqlx::query_scalar("SELECT count(*) FROM member.document_reading").fetch_one(&admin).await?;
        assert_eq!(readings, 12, "two of each paper read that stays");
        let stayed: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM member.claim c JOIN member.claim_decision d USING (claim_id) \
             WHERE c.claim_id = $1 AND c.power_of_attorney_id IS NOT NULL",
        )
        .bind(old.0)
        .fetch_one(&admin)
        .await?;
        assert_eq!(stayed, 1);
        // A second run ends nothing more.
        erasure::end_past(&eraser, &papers, &keep).await?;
        assert!(papers.deleted().is_empty());
        Ok(())
    })
    .await
}

/// A reader that finds a corporation's certificate on every page.
struct ReadsACertificate;

#[async_trait]
impl TextReader for ReadsACertificate {
    async fn words(&self, _: &[u8]) -> anyhow::Result<Option<Vec<Word>>> {
        Ok(Some(shared::words(&[
            "등록번호 : 000-00-00001",
            "법인명(단체명) : 주식회사합성",
            "대표자 : 합성대표",
            "개업연월일 : 2025년 03월 04일",
            "법인등록번호 : 110111-0123456",
            "사업장 소재지 : 예시도 예시시 예시로 1",
            "사업의 종류 : 업태 제조업 종목 합성부품, 합성기계 및 합성장비",
        ])))
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_start_sends_synthetic_papers_and_a_claim_a_members_way_and_starts_do_not_add_up(
) -> TestResult {
    run_in_production_database("member_start_check", |admin| async move {
        let office = TaxOffice::of(&["합성대표"]);
        let rig = Rig::new(admin, |state| {
            let store = Arc::new(MemoryPapers::default());
            state.papers = Arc::new(shared::papers(store, Arc::new(ReadsACertificate)));
            state.registry = Some(office.clone());
            state.synthetic = Arc::new([("load-sub".to_owned(), "load".to_owned())].into());
        })
        .await?;
        let reading = tokio::spawn(document::read::run(rig.state.clone()));
        let reports = paper_check::check(&rig.state).await?;
        let seen: Vec<_> = reports
            .iter()
            .map(|one| (one.pages, one.pages_read_again, one.original_left))
            .collect();
        assert_eq!(
            seen,
            [(1, 1, false), (1, 1, false), (3, 3, false)],
            "{reports:?}"
        );
        assert_eq!(reports[0].corporation_reads, Some(true), "{reports:?}");

        // Read whole; its business's number, made up, has no check digit.
        assert_eq!(
            paper_check::read_afresh(&rig.state).await?,
            (
                Vec::new(),
                vec![(document::Field::RegistrationNumber, Some(99.0), true)]
            )
        );
        // Asked of the number the certificate reads, it does not answer; then it holds no such business.
        office.says("0000000001", None);
        assert_eq!(paper_check::claim(&rig.state).await?, "unavailable");
        office.says("0000000001", Some(Registered::NoMatch));
        assert_eq!(paper_check::claim(&rig.state).await?, "values_differ");
        reading.abort();
        // The same three papers however often it runs, and no claim for staff to see.
        let papers: i64 = sqlx::query_scalar("SELECT count(*) FROM member.document")
            .fetch_one(&rig.admin)
            .await?;
        assert_eq!(papers, 3);
        let staff = rig.staff("staff-1")?;
        let (status, claims) = rig.get(&staff, "/v1/staff/claims?state=refused").await?;
        assert_eq!((status, &claims["items"]), (200, &json!([])), "{claims}");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_paper_is_taken_for_a_listing_as_soon_as_it_is_written_and_for_its_owners_alone(
) -> TestResult {
    run_in_production_database("member_paper_of_a_new_listing", |admin| async move {
        let (rig, theirs, member_id) = on_one_connection(admin).await?;
        let other = member(&rig.admin, "sub-2", "합성 회원").await?;
        let (mine, anothers) = (ListingId::now_v7(), ListingId::now_v7());
        for (listing, owner) in [(mine, member_id), (anothers, other)] {
            rows::listing(
                &rig.admin,
                listing,
                (1, "unpublished", "draft"),
                (owner, None),
                0,
            )
            .await?;
        }
        let deed = |listing: ListingId| format!("title_deed&listing_id={listing}");
        let (status, sent) = upload(&rig, &theirs, &deed(mine), photo(8)?).await?;
        assert_eq!(status, 200, "{sent}");
        for not_theirs in [anothers, ListingId::now_v7()] {
            let answer = upload(&rig, &theirs, &deed(not_theirs), photo(10)?).await?;
            assert_eq!(refused(&answer), (422, "listing"));
        }
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_paper_is_its_members_and_the_paper_checkers_alone() -> TestResult {
    run_in_production_database("member_paper_doors", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        let owner = member(&rig.admin, "sub-1", "합성 회원").await?;
        let colleague = member(&rig.admin, "sub-2", "합성 동료").await?;
        let company = rows::organization(&rig.admin, Kind::Business, "9999900001").await?;
        for one in [owner, colleague] {
            rows::place(&rig.admin, company, one, Role::Representative, "staff").await?;
        }
        let paper = rows::paper(&rig.admin, owner, "business_certificate", None).await?;
        let (mine, theirs) = (rig.member("sub-1")?, rig.member("sub-2")?);
        let own = format!("{DOCUMENTS}/{paper}");
        assert_eq!(rig.get(&mine, &own).await?.0, 200);
        // A company is shared, and the papers of the people in it are not.
        assert_eq!(
            refused(&rig.get(&theirs, &own).await?),
            (404, "no_such_document")
        );

        let checker = rig.staff("staff-1")?;
        assert_eq!(rig.get(&checker, &own).await?.0, 401);
        for role in ["Admin", "Operator", "DealAgent"] {
            let other = rig.staff_as("staff-2", role)?;
            for (who, refusal) in [
                (&other, (403, "role_missing")),
                (&theirs, (401, "signed_out")),
            ] {
                for path in [
                    STAFF_DOCUMENTS.to_owned(),
                    format!("{STAFF_DOCUMENTS}/{paper}"),
                    format!("/v1/staff/members/{owner}/documents"),
                    format!("/v1/staff/listings/{}/ownership", Uuid::now_v7()),
                ] {
                    assert_eq!(
                        refused(&rig.get(who, &path).await?),
                        refusal,
                        "{role} {path}"
                    );
                }
                for act in ["reading", "mask"] {
                    let path = format!("{STAFF_DOCUMENTS}/{paper}/{act}");
                    let answer = rig.post(who, &path, json!({ "regions": [] })).await?;
                    assert_eq!(refused(&answer), refusal, "{role} {path}");
                }
            }
        }

        // Whose folder a paper lands in is the token's word: the address has no word for it.
        let (status, sent) = upload(&rig, &theirs, "business_certificate", photo(8)?).await?;
        assert_eq!(status, 200, "{sent}");
        let to = format!("business_certificate&member_id={owner}");
        upload(&rig, &theirs, &to, photo(10)?).await?;
        let kept = rig.papers.names(Area::Arriving);
        assert!(
            !kept.is_empty() && kept.iter().all(|(whose, _)| *whose == colleague),
            "{kept:?}"
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_token_from_before_opens_no_paper_of_one_suspended_or_gone() -> TestResult {
    run_in_production_database("member_paper_after", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        let owner = member(&rig.admin, "sub-1", "합성 회원").await?;
        let paper = rows::paper(&rig.admin, owner, "business_certificate", None).await?;
        let (mine, own) = (rig.member("sub-1")?, format!("{DOCUMENTS}/{paper}"));
        assert_eq!(rig.get(&mine, &own).await?.0, 200);
        for (version, suspended, answer) in [(1, true, (403, "suspended")), (2, false, (200, ""))] {
            sqlx::query(
                "INSERT INTO member.member_suspension (member_id, version, suspended, suspended_until, rule, staff_subject, reason) \
                 VALUES ($1, $2, $3, CASE WHEN $3 THEN 'infinity'::timestamptz END, CASE WHEN $3 THEN 'false_listing' END, \
                         'staff-sub', '합성 메모')",
            )
            .bind(owner)
            .bind(version)
            .bind(suspended)
            .execute(&rig.admin)
            .await?;
            assert_eq!(refused(&rig.get(&mine, &own).await?), answer);
        }
        left(&rig.admin, owner).await?;
        assert_eq!(refused(&rig.get(&mine, &own).await?), (403, "left"));
        let sent = upload(&rig, &mine, "business_certificate", photo(8)?).await?;
        assert_eq!(refused(&sent), (403, "left"));
        assert_eq!(rig.papers.names(Area::Arriving), []);
        Ok(())
    })
    .await
}

/// Puts on record that `staff-1` did `action`, `ago` before now, and saw `members` nobody else is.
async fn saw(pool: &PgPool, action: &str, ago: &str, members: usize) -> TestResult {
    let whose: Vec<Uuid> = std::iter::repeat_with(Uuid::now_v7).take(members).collect();
    sqlx::query(
        "SELECT audit.append($1, now() - $2::interval, 'member', $1::text, $3, 'access', 'staff', NULL, 'staff-1', \
         NULL, true, NULL, 'member', 'synthetic', NULL, $4, NULL, NULL, NULL, 'succeeded', NULL, NULL)",
    )
    .bind(Uuid::now_v7())
    .bind(ago)
    .bind(action)
    .bind(json!({ "member_ids": whose }))
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_staff_member_who_sees_more_members_than_work_shows_is_told_of_once_and_not_stopped(
) -> TestResult {
    run_in_production_database("member_saw_many", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        let mut papers = Vec::new();
        for sub in ["sub-1", "sub-2", "sub-3"] {
            let whose = member(&rig.admin, sub, "합성 회원").await?;
            papers.push(rows::paper(&rig.admin, whose, "business_certificate", None).await?);
        }
        // 59 opened this hour and 299 seen this day, the names of a list and those of hours ago among them.
        saw(&rig.state.pool, "staff.read", "1 minute", 59).await?;
        saw(&rig.state.pool, "staff.document_view", "2 hours", 120).await?;
        saw(&rig.state.pool, "staff.list", "1 minute", 120).await?;
        saw(&rig.state.pool, "staff.document_view", "25 hours", 120).await?;
        let none: [Value; 0] = [];
        let told = [
            json!({ "within": "hour", "members": 61 }),
            json!({ "within": "day", "members": 301 }),
        ];
        for (sub, paper, expected) in [
            ("staff-1", papers[0], &none[..]),
            ("staff-1", papers[0], &none[..]),
            ("staff-2", papers[1], &none[..]),
            ("staff-1", papers[1], &told[..]),
            ("staff-1", papers[2], &told[..]),
        ] {
            let staff = rig.staff(sub)?;
            let (status, seen) = rig.get(&staff, &format!("{STAFF_DOCUMENTS}/{paper}")).await?;
            assert_eq!(status, 200, "{seen}");
            let said: Vec<Value> = sqlx::query_scalar(
                "SELECT jsonb_build_object('within', after->'within', 'members', after->'members') \
                 FROM audit.event WHERE action = 'staff.saw_many' AND object_id = 'staff-1' ORDER BY event_id",
            )
            .fetch_all(&rig.admin)
            .await?;
            assert_eq!(said, expected, "{sub} {paper}");
        }
        Ok(())
    })
    .await
}

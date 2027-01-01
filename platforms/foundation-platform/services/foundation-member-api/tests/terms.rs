//! Terms drafts: staff write a draft of the next terms version and approve it, its writer too (one staff member, owner
//! 2026-12-21), once nothing is left to confirm; an approved version never changes after.

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::{schema, Decided, Decision, Drafted, Queries, TermsDecision};

use foundation_shared_kernel::TermsDraftId;
use uuid::Uuid;

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_terms_draft_is_approved_once_nothing_is_left_to_confirm_and_never_changed_after(
) -> TestResult {
    run_in_production_database("member_terms_drafts", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let queries = Queries::from_contract(&schema()?)?;
        // The four imported drafts still hold values to confirm: none is approved as imported.
        let imported = queries.terms_drafts(&pool).await?;
        assert_eq!(imported.as_array().map(Vec::len), Some(4));
        let tos = imported
            .as_array()
            .and_then(|drafts| drafts.iter().find(|d| d["version"]["kind"] == "terms_of_service"))
            .ok_or("no imported terms of service")?;
        let tos_id: TermsDraftId = tos["draft_id"].as_str().ok_or("no id")?.parse()?;
        let approve = |revision| TermsDecision { revision, decision: Decision::Approved };
        assert!(matches!(
            queries.decide_terms(&pool, tos_id, &approve(1), "synthetic-approver").await?,
            Decided::NotReady(_)
        ));

        let mut version = serde_json::json!({ "terms_id": "marketing-2999-01", "kind": "marketing", "title": "합성 마케팅",
            "effective_from": "2999-01-01", "major": false, "body": "합성 전문 【확인 필요: 법인명】", "recipients": [],
            "refusal_right": "", "refusal_consequence": "" });
        let Drafted::Written(written) = queries.write_terms_draft(&pool, None, &version, "synthetic-writer").await? else {
            return Err("the draft was not written".into());
        };
        let draft_id: TermsDraftId = written["draft_id"].as_str().ok_or("no id")?.parse()?;
        assert_eq!(written["revision"], 1);
        // A value left to confirm keeps it from approval.
        assert!(matches!(
            queries.decide_terms(&pool, draft_id, &approve(1), "synthetic-writer").await?,
            Decided::NotReady(_)
        ));
        version["body"] = serde_json::Value::from("합성 전문");
        let Drafted::Written(revised) =
            queries.write_terms_draft(&pool, Some(draft_id), &version, "synthetic-reviser").await?
        else {
            return Err("the revision was not written".into());
        };
        assert_eq!(revised["revision"], 2);
        assert!(matches!(
            queries.decide_terms(&pool, draft_id, &approve(1), "synthetic-approver").await?,
            Decided::Conflict(_)
        ));
        // The revision's own writer approves it.
        let Decided::Recorded(approved) =
            queries.decide_terms(&pool, draft_id, &approve(2), "synthetic-reviser").await?
        else {
            return Err("the approval was not recorded".into());
        };
        assert_eq!(approved["decision"], "approved");
        assert_eq!(approved["written_by"], "synthetic-reviser");
        assert_eq!(approved["decided_by"], "synthetic-reviser");
        // Published, announced before its day, and never changed: a decided draft takes no revision, the store refuses
        // a rewrite, and a version is published only by an approval.
        // A list says which there are, and one of them its wording.
        let titles = serde_json::json!({ "terms_id": "marketing-2999-01", "kind": "marketing", "title": "합성 마케팅",
            "effective_from": "2999-01-01", "major": false });
        assert_eq!(queries.terms_versions(&pool).await?[0], titles);
        assert_eq!(queries.terms_version(&pool, "marketing-2999-01").await?, Some(version.clone()));
        assert_eq!(queries.terms_version(&pool, "no-such-version").await?, None);
        assert_eq!(queries.terms_drafts(&pool).await?[0]["version"], titles);
        assert_eq!(queries.terms_draft(&pool, draft_id).await?, Some(approved));
        assert_eq!(queries.terms_draft(&pool, TermsDraftId::new(Uuid::nil())).await?, None);
        assert!(matches!(
            queries.write_terms_draft(&pool, Some(draft_id), &version, "synthetic-reviser").await?,
            Drafted::Decided
        ));
        for rewrite in [
            "UPDATE member.consent_terms SET effective_from = '2998-01-01'",
            "DELETE FROM member.consent_terms",
            "UPDATE member.consent_terms_draft SET written_by = 'someone'",
            "DELETE FROM member.consent_terms_decision",
        ] {
            assert!(sqlx::query(rewrite).execute(&admin).await.is_err(), "{rewrite}");
        }
        assert!(sqlx::query(
            "INSERT INTO member.consent_terms (terms_id, kind, effective_from, body) \
             VALUES ('marketing-unapproved', 'marketing', '2999-01-01', '{}'::jsonb)",
        )
        .execute(&admin)
        .await
        .is_err());
        // Withdrawn ends a draft; a version for a past day is refused.
        let mut past = version.clone();
        past["terms_id"] = serde_json::Value::from("marketing-2000-01");
        past["effective_from"] = serde_json::Value::from("2000-01-01");
        let Drafted::Written(old) = queries.write_terms_draft(&pool, None, &past, "synthetic-writer").await? else {
            return Err("the past draft was not written".into());
        };
        let old_id: TermsDraftId = old["draft_id"].as_str().ok_or("no id")?.parse()?;
        assert!(matches!(
            queries.decide_terms(&pool, old_id, &approve(1), "synthetic-approver").await?,
            Decided::NotReady(_)
        ));
        let withdraw = TermsDecision { revision: 1, decision: Decision::Withdrawn };
        assert!(matches!(
            queries.decide_terms(&pool, old_id, &withdraw, "synthetic-writer").await?,
            Decided::Recorded(_)
        ));
        let steps: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM audit.event WHERE source = 'member' AND action LIKE 'terms.%' ORDER BY occurred_at, event_id",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(steps, ["terms.draft", "terms.revise", "terms.approve", "terms.draft", "terms.withdraw"]);
        Ok(())
    })
    .await
}

//! Whose password was set somewhere else than here, read as the member service's role with its grants.

use std::collections::BTreeSet;

use chrono::{DateTime, TimeDelta, Utc};
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::{password_watch::PasswordWatch, zitadel::Api};
use foundation_shared_kernel::MemberId;
use serde_json::{json, Value};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A Zitadel where each of `users` had its password set at the time, by the one named.
async fn zitadel(users: &[(&str, DateTime<Utc>, &str)]) -> MockServer {
    let server = MockServer::start().await;
    let answer = |body: Value| ResponseTemplate::new(200).set_body_json(body);
    let mut listed = vec![json!({ "userId": "never", "human": {} })];
    for (user, at, by) in users {
        listed.push(json!({ "userId": user, "human": { "passwordChanged": at } }));
        let line = |kind: &str, by: &str| json!({ "changeDate": at, "eventType": { "key": format!("EventTypes.{kind}") }, "editorId": by });
        Mock::given(method("POST"))
            .and(path(format!("/management/v1/users/{user}/changes/_search")))
            .respond_with(answer(json!({ "result": [
                line("user.human.password.changed", by),
                line("user.human.password.hash.updated", "sign-in"),
            ] })))
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/v2/users"))
        .respond_with(answer(
            json!({ "details": { "totalResult": listed.len().to_string() }, "result": listed }),
        ))
        .mount(&server)
        .await;
    server
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_password_with_no_audit_row_beside_it_was_set_elsewhere() -> TestResult {
    run_in_production_database("member_password_watch", |admin| async move {
        let runner = login(&admin, "foundation_member").await?;
        let now = Utc::now();
        let earlier = now - TimeDelta::hours(5);
        // Set here an hour after, and set here then; only the second explains a password of then.
        for (sub, attribute, at) in [
            ("late", "password", earlier + TimeDelta::hours(1)),
            ("here", "password", earlier),
            ("email", "email", earlier),
        ] {
            let (member, event) = (MemberId::now_v7(), Uuid::now_v7());
            sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
                .bind(member)
                .bind(sub)
                .execute(&admin)
                .await?;
            sqlx::query(
                "SELECT audit.append($1, $2, 'member', $3, 'member.sign_in_set', 'access', 'unlinked', NULL, $4, NULL, \
                 true, NULL, 'member', $5, NULL, $6, NULL, NULL, NULL, 'succeeded', NULL, NULL)",
            )
            .bind(event)
            .bind(at)
            .bind(event.to_string())
            .bind(format!("member:{member}"))
            .bind(member.to_string())
            .bind(json!({ "attributes": [attribute] }))
            .execute(&runner)
            .await?;
        }
        let server = zitadel(&[
            ("here", earlier, "sign-in"),
            ("late", earlier, "sign-in"),
            ("email", earlier, "link"),
            ("themselves", earlier, "themselves"),
            ("nobodys", earlier, "link"),
            ("now", now, "sign-in"),
            ("before", now - TimeDelta::days(3), "link"),
        ])
        .await;
        let api = Api::new(server.uri(), "id.example.test".to_owned(), "synthetic".to_owned())?;
        let watch = PasswordWatch::new(api, "members".to_owned(), runner.clone());
        let (changed, strange) = watch.look(now).await?;
        assert_eq!(changed, 6, "the one of three days ago is not read again");
        let expected = ["late", "email", "themselves", "nobodys"].map(str::to_owned);
        assert_eq!(strange, BTreeSet::from(expected));
        Ok(())
    })
    .await
}

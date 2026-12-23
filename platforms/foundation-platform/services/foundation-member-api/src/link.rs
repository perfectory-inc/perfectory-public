//! One person, one member (계정 연결): a sign-in whose identity verification names a member who already is one gives
//! that member its logins instead of becoming a second member.
//!
//! The new sign-in is a Zitadel user of its own, made by the first login with another provider. Its external logins
//! (`IDPLink`s) go to the member's user and the new user is deleted, so the same login signs in as the member from then
//! on. Delete first, then add: a link names one user at a time, and a deletion that went through without its adds
//! leaves nothing behind, since the next login with that provider makes a new user and the same sign-up moves it
//! again.

use anyhow::{bail, Context};
use async_trait::async_trait;
use serde_json::{json, Value};

/// Where a member's logins live.
#[async_trait]
pub trait Logins: Send + Sync {
    /// Moves every external login of the sign-in `from` to the member's sign-in `to`, then deletes `from`.
    ///
    /// # Errors
    /// Either user is not a member's (another organization's), or the directory refused or could not be asked.
    async fn move_to(&self, from: &str, to: &str) -> anyhow::Result<()>;

    /// Lets the sign-in `user` sign in and renew, or (`active` false) refuses both; one already so is left as it is.
    ///
    /// # Errors
    /// The user is not a member's, or the directory refused or could not be asked.
    async fn set_active(&self, user: &str, active: bool) -> anyhow::Result<()>;
}

/// Zitadel's user service as the member-link machine user: the members' organization's user manager alone.
pub struct ZitadelLogins {
    api: crate::zitadel::Api,
    organization: String,
}

impl ZitadelLogins {
    /// The members' logins in `organization`, through `api`.
    #[must_use]
    pub const fn new(api: crate::zitadel::Api, organization: String) -> Self {
        Self { api, organization }
    }

    /// Refuses `user` unless it is a user of the members' organization: no other organization's user (the staff's)
    /// is read further, changed or deleted, whatever the role would let the token do. The user, as Zitadel answers it.
    async fn of_the_members(&self, user: &str) -> anyhow::Result<Value> {
        let found = self
            .api
            .request(reqwest::Method::GET, &format!("/v2/users/{user}"))
            .send()
            .await
            .context("Zitadel did not answer GetUserByID")?;
        if !found.status().is_success() {
            bail!("Zitadel refused GetUserByID: HTTP {}", found.status());
        }
        let mut found: Value = found.json().await.context("GetUserByID's answer")?;
        if found["user"]["details"]["resourceOwner"].as_str() != Some(self.organization.as_str()) {
            bail!("user {user} is not of the members' organization");
        }
        Ok(found["user"].take())
    }
}

#[async_trait]
impl Logins for ZitadelLogins {
    async fn move_to(&self, from: &str, to: &str) -> anyhow::Result<()> {
        if from == to {
            bail!("a sign-in moves to another one");
        }
        self.of_the_members(from).await?;
        self.of_the_members(to).await?;
        let listed = self
            .api
            .request(
                reqwest::Method::POST,
                &format!("/v2/users/{from}/links/_search"),
            )
            .json(&json!({}))
            .send()
            .await
            .context("Zitadel did not answer ListIDPLinks")?;
        if !listed.status().is_success() {
            bail!("Zitadel refused ListIDPLinks: HTTP {}", listed.status());
        }
        let listed: Value = listed.json().await.context("ListIDPLinks's answer")?;
        let links: Vec<Value> = listed["result"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|link| json!({ "idpId": link["idpId"], "userId": link["userId"], "userName": link["userName"] }))
            .collect();
        let deleted = self
            .api
            .request(reqwest::Method::DELETE, &format!("/v2/users/{from}"))
            .send()
            .await
            .context("Zitadel did not answer DeleteUser")?;
        if !deleted.status().is_success() {
            bail!("Zitadel refused DeleteUser: HTTP {}", deleted.status());
        }
        for link in links {
            let added = self
                .api
                .request(reqwest::Method::POST, &format!("/v2/users/{to}/links"))
                .json(&json!({ "idpLink": link }))
                .send()
                .await
                .context("Zitadel did not answer AddIDPLink")?;
            // 409: the member holds that login already (an earlier move that stopped after it).
            if !added.status().is_success() && added.status() != reqwest::StatusCode::CONFLICT {
                bail!("Zitadel refused AddIDPLink: HTTP {}", added.status());
            }
        }
        Ok(())
    }

    async fn set_active(&self, user: &str, active: bool) -> anyhow::Result<()> {
        let found = self.of_the_members(user).await?;
        // Zitadel refuses a change to the state the user is in.
        if (found["state"] != "USER_STATE_INACTIVE") == active {
            return Ok(());
        }
        let change = if active { "reactivate" } else { "deactivate" };
        let changed = self
            .api
            .request(reqwest::Method::POST, &format!("/v2/users/{user}/{change}"))
            .json(&json!({}))
            .send()
            .await
            .with_context(|| format!("Zitadel did not answer {change}"))?;
        if !changed.status().is_success() {
            bail!("Zitadel refused {change}: HTTP {}", changed.status());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Logins, ZitadelLogins};
    use axum::extract::{Path, State};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex, PoisonError};

    #[derive(Clone, Default)]
    struct Calls(Arc<Mutex<Vec<String>>>);

    impl Calls {
        fn push(&self, call: String) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(call);
        }
        fn taken(&self) -> Vec<String> {
            std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
        }
    }

    /// A Zitadel of two organizations: `members` holds every user but `owner`, whom `staff` holds.
    async fn zitadel() -> anyhow::Result<(String, Calls)> {
        let calls = Calls::default();
        let user = |State(calls): State<Calls>, Path(id): Path<String>| async move {
            calls.push(format!("get {id}"));
            let org = if id == "owner" { "staff" } else { "members" };
            let state = if id == "off" { "INACTIVE" } else { "ACTIVE" };
            Json(
                json!({ "user": { "userId": id, "state": format!("USER_STATE_{state}"), "details": { "resourceOwner": org } } }),
            )
        };
        let links = |State(calls): State<Calls>, Path(id): Path<String>| async move {
            calls.push(format!("links {id}"));
            Json(
                json!({ "result": [{ "idpId": "kakao", "userId": "k-1", "userName": "kakao user" }] }),
            )
        };
        let remove = |State(calls): State<Calls>, Path(id): Path<String>| async move {
            calls.push(format!("delete {id}"));
            Json(json!({}))
        };
        let add = |State(calls): State<Calls>, Path(id): Path<String>, Json(body): Json<Value>| async move {
            let idp = body["idpLink"]["idpId"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            calls.push(format!("add {id} {idp}"));
            Json(json!({}))
        };
        let off = |State(calls): State<Calls>, Path(id): Path<String>| async move {
            calls.push(format!("deactivate {id}"));
            Json(json!({}))
        };
        let on = |State(calls): State<Calls>, Path(id): Path<String>| async move {
            calls.push(format!("reactivate {id}"));
            Json(json!({}))
        };
        let app = Router::new()
            .route("/v2/users/{id}", get(user).delete(remove))
            .route("/v2/users/{id}/deactivate", post(off))
            .route("/v2/users/{id}/reactivate", post(on))
            .route("/v2/users/{id}/links/_search", post(links))
            .route("/v2/users/{id}/links", post(add))
            .with_state(calls.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        tokio::spawn(async move { axum::serve(listener, app).await });
        Ok((url, calls))
    }

    fn logins(url: String) -> anyhow::Result<ZitadelLogins> {
        let api = crate::zitadel::Api::new(url, "id.example.com".into(), "token".into())?;
        Ok(ZitadelLogins::new(api, "members".into()))
    }

    #[tokio::test]
    async fn the_new_sign_ins_logins_go_to_the_member_after_it_is_deleted() -> anyhow::Result<()> {
        let (url, calls) = zitadel().await?;
        logins(url)?.move_to("new", "member").await?;
        assert_eq!(
            calls.taken(),
            [
                "get new",
                "get member",
                "links new",
                "delete new",
                "add member kakao"
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_member_is_turned_off_and_on_once_and_no_staff_user_is() -> anyhow::Result<()> {
        let (url, calls) = zitadel().await?;
        let logins = logins(url)?;
        logins.set_active("member", false).await?;
        logins.set_active("off", false).await?;
        logins.set_active("off", true).await?;
        assert!(logins.set_active("owner", false).await.is_err());
        assert_eq!(
            calls.taken(),
            [
                "get member",
                "deactivate member",
                "get off",
                "get off",
                "reactivate off",
                "get owner"
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn no_user_of_the_staffs_organization_is_read_further_changed_or_deleted(
    ) -> anyhow::Result<()> {
        let (url, calls) = zitadel().await?;
        assert!(logins(url.clone())?
            .move_to("owner", "member")
            .await
            .is_err());
        assert!(logins(url)?.move_to("new", "owner").await.is_err());
        assert_eq!(calls.taken(), ["get owner", "get new", "get owner"]);
        Ok(())
    }
}

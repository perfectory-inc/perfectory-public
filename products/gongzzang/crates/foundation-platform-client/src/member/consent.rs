//! Terms and consents (`v1/consents/...`, `v1/members/me/consents...`): the member API keeps the versions and the ledger,
//! and says which versions an action asks (`ConsentAction`).

use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};

use super::{Call, CallBody, MemberApiClient, MemberApiError};

/// A terms version (`ConsentTerms` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentTerms {
    /// The version's id.
    pub terms_id: String,
    /// `terms_of_service`, `privacy_policy`, `third_party` or `marketing`.
    pub kind: String,
    /// The title.
    pub title: String,
    /// The day it takes effect.
    pub effective_from: String,
    /// A major change, asked again of every member.
    pub major: bool,
    /// The full text (Markdown).
    pub body: String,
    /// The recipients of a third-party version.
    pub recipients: Vec<serde_json::Value>,
    /// The right to refuse.
    pub refusal_right: String,
    /// What refusing costs.
    pub refusal_consequence: String,
}

/// An action's current versions (`ConsentAction` of the member contract): those it requires and those it offers beside
/// them; asked of a member, only those not consented to yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentAction {
    /// The action (`membership`, `deal_request`).
    pub action: String,
    /// Every required kind has a current version; else the action is closed.
    pub published: bool,
    /// Consented to, or the action is refused.
    pub required: Vec<ConsentTerms>,
    /// Asked beside, unchosen at first.
    pub offered: Vec<ConsentTerms>,
    /// Whether 본인인증 can be started now. A member service that does not say so yet is taken as able: the start itself
    /// still refuses.
    #[serde(default = "said_nothing_is_ready")]
    pub identity_ready: bool,
}

const fn said_nothing_is_ready() -> bool {
    true
}

/// A member's consent to or withdrawal from one version as it now stands (`Consent` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Consent {
    /// The version.
    pub terms_id: String,
    /// Its kind.
    pub kind: String,
    /// A consent, or a withdrawal.
    pub given: bool,
    /// When.
    pub at: String,
}

/// What a consent or a withdrawal came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consented {
    /// Recorded (201).
    Recorded,
    /// No such version, or a consent to one that is not current (422).
    NotCurrent,
    /// A withdrawal from a required kind: only leaving ends it (409).
    Required,
}

impl MemberApiClient {
    /// The current terms version of each kind, for anyone.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn current_terms(&self) -> Result<Vec<ConsentTerms>, MemberApiError> {
        self.get_consents("consent_terms", "v1/consents/terms", "")
            .await
    }

    /// `action`'s current versions, for anyone (the sign-up form).
    ///
    /// # Errors
    /// The call failed, there is no such action or its answer does not parse.
    pub async fn action_terms(&self, action: &str) -> Result<ConsentAction, MemberApiError> {
        let path = format!("v1/consents/actions/{}", action_segment(action)?);
        self.get_consents("action_consent_terms", &path, "").await
    }

    /// `action`'s current versions the member `token` signs in as has not consented to: what its API refuses for.
    ///
    /// # Errors
    /// The call failed, was refused, there is no such action or its answer does not parse.
    pub async fn my_action_terms(
        &self,
        token: &str,
        action: &str,
    ) -> Result<ConsentAction, MemberApiError> {
        let path = format!("v1/members/me/consents/actions/{}", action_segment(action)?);
        self.get_consents("my_action_consent_terms", &path, token)
            .await
    }

    /// The member `token` signs in as: their consent or withdrawal per version answered, as it now stands.
    ///
    /// # Errors
    /// The call failed, was refused or its answer does not parse.
    pub async fn consents(&self, token: &str) -> Result<Vec<Consent>, MemberApiError> {
        self.get_consents("consents", "v1/members/me/consents", token)
            .await
    }

    async fn get_consents<T: serde::de::DeserializeOwned>(
        &self,
        operation: &'static str,
        path: &str,
        token: &str,
    ) -> Result<T, MemberApiError> {
        let response = self
            .send(Call {
                operation,
                method: Method::GET,
                path,
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        Self::json(response).await
    }

    /// The member `token` signs in as consents to the current version `terms_id`, or withdraws from it.
    ///
    /// # Errors
    /// The call failed.
    pub async fn consent(
        &self,
        token: &str,
        terms_id: &str,
        given: bool,
    ) -> Result<Consented, MemberApiError> {
        let body = serde_json::json!({ "terms_id": terms_id, "given": given });
        let response = self
            .send(Call {
                operation: "consent",
                method: Method::POST,
                path: "v1/members/me/consents",
                query: &[],
                token,
                body: Some(CallBody::Json(&body)),
                retry: true,
            })
            .await?;
        match response.status() {
            StatusCode::CREATED => Ok(Consented::Recorded),
            StatusCode::UNPROCESSABLE_ENTITY => Ok(Consented::NotCurrent),
            StatusCode::CONFLICT => Ok(Consented::Required),
            status => Err(MemberApiError::Status(status)),
        }
    }
}

/// An action as one path segment: the contract's names are lowercase words joined by `_`.
fn action_segment(action: &str) -> Result<&str, MemberApiError> {
    if !action.is_empty()
        && action.len() <= 40
        && action
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
    {
        Ok(action)
    } else {
        Err(MemberApiError::Status(StatusCode::NOT_FOUND))
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::{action_segment, ConsentAction};

    #[test]
    fn an_action_that_says_nothing_of_identity_is_ready() -> Result<(), serde_json::Error> {
        let mut action = serde_json::json!({
            "action": "membership", "published": true, "required": [], "offered": [],
        });
        assert!(ConsentAction::deserialize(&action)?.identity_ready);
        action["identity_ready"] = false.into();
        assert!(!ConsentAction::deserialize(&action)?.identity_ready);
        Ok(())
    }

    #[test]
    fn an_action_is_one_lowercase_segment() {
        assert_eq!(action_segment("deal_request").ok(), Some("deal_request"));
        assert!(action_segment("../me").is_err());
        assert!(action_segment("").is_err());
    }
}

//! A member's sign-in on our own pages (`v1/sign-in/...`), passed on to the member API.

use reqwest::{Method, StatusCode};

use super::{Call, MemberApiClient, MemberApiError};

/// A step of a member's sign-in on our own pages (`v1/sign-in/...`), passed on as the member API answered it.
///
/// The status and its JSON body (`{"callback_url"}`, `{"idps"}`, `{"auth_url"}` or a problem's `{"code"}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInAnswer {
    /// The member API's status.
    pub status: StatusCode,
    /// The member API's body.
    pub body: serde_json::Value,
}

impl MemberApiClient {
    /// One step of a member's sign-in on our own pages: `step` is `options`, `password`, `password/new`, `identity`,
    /// `identity/finish`, `idp` or `idp/finish`. No one is signed in yet, so the bearer is `caller`, the secret the member API answers these routes for alone; it holds
    /// Zitadel's login client and finishes only a member app's auth request for a member. Sent once: a password or a
    /// provider's token is not tried twice.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn sign_in(
        &self,
        caller: &str,
        step: &str,
        body: &serde_json::Value,
    ) -> Result<SignInAnswer, MemberApiError> {
        let path = format!("v1/sign-in/{step}");
        let response = self
            .send(Call {
                operation: "sign_in",
                method: Method::POST,
                path: &path,
                query: &[],
                token: caller,
                body: Some(body),
                retry: false,
            })
            .await?;
        Ok(SignInAnswer {
            status: response.status(),
            body: Self::decode(response).await?,
        })
    }
}

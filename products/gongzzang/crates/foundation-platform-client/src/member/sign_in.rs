//! A member's sign-in on our own pages (`v1/sign-in/...`), passed on to the member API.

use reqwest::{Method, StatusCode};

use super::{Call, CallBody, MemberApiClient, MemberApiError};

/// A step of a member's sign-in on our own pages (`v1/sign-in/...`), passed on as the member API answered it: the
/// status and its JSON body (`{"callback_url"}`, `{"idps"}`, `{"auth_url"}` or `{"result"}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInAnswer {
    /// The member API's status.
    pub status: StatusCode,
    /// The member API's body.
    pub body: serde_json::Value,
}

impl MemberApiClient {
    /// One step of a member's sign-in on our own pages: `step` is `options`, `password`, `idp` or `idp/finish`. No one
    /// is signed in yet, so the bearer is `caller`, the secret the member API answers these routes for alone; it holds
    /// Zitadel's login client and finishes only a member app's auth request for a member. Sent once: a password or a
    /// provider's token is not tried twice.
    ///
    /// # Errors
    /// The call failed, the member API could not ask Zitadel (5xx) or its answer does not parse.
    pub async fn sign_in(
        &self,
        caller: &str,
        step: &str,
        body: &serde_json::Value,
    ) -> Result<SignInAnswer, MemberApiError> {
        let path = format!("v1/sign-in/{step}");
        let response = match self
            .send(Call {
                operation: "sign_in",
                method: Method::POST,
                path: &path,
                query: &[],
                token: caller,
                body: Some(CallBody::Json(body)),
                retry: false,
            })
            .await
        {
            Ok(response) => response,
            // A wrong name or password is the member API's 401, which `send` reads as a refused token.
            Err(MemberApiError::Unauthorized) => {
                return Ok(SignInAnswer {
                    status: StatusCode::UNAUTHORIZED,
                    body: serde_json::json!({ "result": "wrong" }),
                })
            }
            Err(error) => return Err(error),
        };
        let status = response.status();
        if status.is_server_error() {
            return Err(MemberApiError::Status(status));
        }
        Ok(SignInAnswer {
            status,
            body: Self::decode(response).await?,
        })
    }
}

//! The one error of the platform's APIs: RFC 9457 `application/problem+json`, told apart by `code`.

use std::{borrow::Cow, error::Error as _};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        FromRequest, FromRequestParts, Request,
    },
    http::{
        header::{CONTENT_TYPE, RETRY_AFTER, WWW_AUTHENTICATE},
        request::Parts,
        HeaderValue, StatusCode,
    },
    response::{IntoResponse, Response},
};
use serde::{de::DeserializeOwned, Serialize};
use utoipa::ToSchema;

/// The error's media type.
pub const MEDIA_TYPE: &str = "application/problem+json";

/// An answer that is not the one asked for.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Problem {
    /// The HTTP status.
    #[serde(serialize_with = "number")]
    #[schema(value_type = u16)]
    status: StatusCode,
    /// What went wrong, one word a program tells it by. It does not change; `detail` may.
    #[schema(value_type = String)]
    code: &'static str,
    /// What went wrong, for a person.
    #[schema(value_type = String)]
    detail: Cow<'static, str>,
    /// The fields that are not right.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schema(required = false)]
    violations: Vec<Violation>,
    /// Why, for the log alone.
    #[serde(skip)]
    cause: Option<String>,
    /// In how many seconds to ask again, for the answer's header.
    #[serde(skip)]
    again: Option<u64>,
}

/// One field that is not right.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, ToSchema)]
pub struct Violation {
    /// The field, `a.b[0]` for one inside another.
    pub field: String,
    /// What is wrong with it, for a person. Never the value sent.
    pub detail: String,
}

/// What the log line says of a refusal.
#[derive(Clone, Debug)]
pub(crate) struct Told {
    pub(crate) code: &'static str,
    pub(crate) cause: Option<String>,
}

/// A rule's refusal, which a service's `rules` return without knowing HTTP.
///
/// A service implements this once, for its one refusal type; `match` names every refusal and has no `_`, so a new one
/// does not compile until its code and status are chosen.
pub trait Refused {
    /// The word a program tells it by.
    fn code(&self) -> &'static str;
    /// Its HTTP status.
    fn status(&self) -> StatusCode;
    /// What it says to a person.
    fn detail(&self) -> Cow<'static, str>;
    /// The fields that are not right, when it is about fields.
    fn violations(&self) -> Vec<Violation> {
        Vec::new()
    }
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde gives a reference
fn number<S: serde::Serializer>(status: &StatusCode, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u16(status.as_u16())
}

impl Problem {
    /// A refusal.
    #[must_use]
    pub fn new(
        status: StatusCode,
        code: &'static str,
        detail: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            status,
            code,
            detail: detail.into(),
            violations: Vec::new(),
            cause: None,
            again: None,
        }
    }

    /// A failure of ours: the caller is told only that it failed, the log why.
    #[must_use]
    pub fn internal(cause: impl Into<String>) -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "처리하지 못했습니다.",
        )
        .caused_by(cause)
    }

    /// Something we ask, or are set up with, is not there: the caller may ask again later, the log is told why.
    #[must_use]
    pub fn unavailable(cause: impl Into<anyhow::Error>) -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "지금은 할 수 없습니다. 잠시 뒤 다시 해 주세요.",
        )
        .caused_by(told(&cause.into()))
    }

    /// With why, for the log alone. It holds no value of a person.
    #[must_use]
    pub fn caused_by(mut self, cause: impl Into<String>) -> Self {
        self.cause = Some(cause.into());
        self
    }

    /// With when it is worth asking again, which `detail` says too.
    #[must_use]
    pub const fn again_in(mut self, seconds: u64) -> Self {
        self.again = Some(seconds);
        self
    }

    /// With the fields that are not right.
    #[must_use]
    pub fn at(mut self, violations: Vec<Violation>) -> Self {
        self.violations = violations;
        self
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let told = Told {
            code: self.code,
            cause: self.cause.clone(),
        };
        let mut response = (self.status, axum::Json(&self)).into_response();
        let headers = response.headers_mut();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static(MEDIA_TYPE));
        if self.status == StatusCode::UNAUTHORIZED {
            headers.insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if let Some(seconds) = self.again {
            headers.insert(RETRY_AFTER, seconds.into());
        }
        response.extensions_mut().insert(told);
        response
    }
}

impl<R: Refused> From<R> for Problem {
    fn from(refused: R) -> Self {
        Self::new(refused.status(), refused.code(), refused.detail()).at(refused.violations())
    }
}

impl From<anyhow::Error> for Problem {
    fn from(error: anyhow::Error) -> Self {
        Self::internal(told(&error))
    }
}

/// What the log says of `error` and what is under it.
fn told(error: &anyhow::Error) -> String {
    let mut says = Vec::new();
    for cause in error.chain() {
        if let Some(known) = without_values(cause) {
            // What is under it may quote the value again.
            says.push(known);
            break;
        }
        says.push(cause.to_string());
    }
    says.join(": ")
}

impl From<sqlx::Error> for Problem {
    fn from(error: sqlx::Error) -> Self {
        if matches!(error, sqlx::Error::PoolTimedOut) {
            return Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "busy",
                "지금 요청이 많습니다. 잠시 뒤 다시 해 주세요.",
            )
            .caused_by("no database connection came free");
        }
        Self::internal(without_values(&error).unwrap_or_else(|| error.to_string()))
    }
}

/// What the log says of an error whose own words may quote a person's value: the database's and serde's.
fn without_values(error: &(dyn std::error::Error + 'static)) -> Option<String> {
    if let Some(error) = error.downcast_ref::<serde_json::Error>() {
        return Some(format!(
            "JSON did not read ({:?} at line {} column {})",
            error.classify(),
            error.line(),
            error.column()
        ));
    }
    match error.downcast_ref::<sqlx::Error>()? {
        sqlx::Error::Database(error) => Some(format!(
            "the database refused: {} {} {}",
            error.code().unwrap_or_default(),
            error.table().unwrap_or("-"),
            error.constraint().unwrap_or("-")
        )),
        sqlx::Error::ColumnDecode { index, .. } => {
            Some(format!("the column {index} did not decode"))
        }
        sqlx::Error::Decode(_) => Some("a value of the database did not decode".to_owned()),
        sqlx::Error::Encode(_) => Some("a value for the database did not encode".to_owned()),
        error => Some(error.to_string()),
    }
}

/// What was sent could not be read: its first field that did not fit, when it is about one.
fn unread(
    status: StatusCode,
    code: &'static str,
    detail: &'static str,
    field: Option<String>,
) -> Problem {
    // Neither the caller nor the log is told the library's words: they quote the value sent.
    Problem::new(status, code, detail).at(field
        .filter(|field| field != ".")
        .map(|field| Violation {
            field,
            detail: "값이 맞지 않습니다.".to_owned(),
        })
        .into_iter()
        .collect())
}

/// A JSON body, and a JSON answer. A body that does not read is a [`Problem`] naming the field.
#[derive(Clone, Copy, Debug)]
pub struct Json<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Json<T> {
    type Rejection = Problem;

    async fn from_request(request: Request, state: &S) -> Result<Self, Problem> {
        match axum::Json::from_request(request, state).await {
            Ok(axum::Json(value)) => Ok(Self(value)),
            Err(rejection) => {
                let field = match &rejection {
                    // axum keeps it under an error of its own.
                    JsonRejection::JsonDataError(error) => {
                        std::iter::successors(error.source(), |&error| error.source())
                            .find_map(|error| {
                                error
                                    .downcast_ref::<serde_path_to_error::Error<serde_json::Error>>()
                            })
                            .map(|error| error.path().to_string())
                    }
                    _ => None,
                };
                Err(unread(
                    rejection.status(),
                    "bad_body",
                    "본문을 읽지 못했습니다.",
                    field,
                ))
            }
        }
    }
}

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        axum::Json(self.0).into_response()
    }
}

/// A body kept as it came, a photo or a document. One past the route's size is a [`Problem`].
#[derive(Clone, Debug)]
pub struct Bytes(pub axum::body::Bytes);

impl<S: Send + Sync> FromRequest<S> for Bytes {
    type Rejection = Problem;

    async fn from_request(request: Request, state: &S) -> Result<Self, Problem> {
        axum::body::Bytes::from_request(request, state)
            .await
            .map(Self)
            .map_err(|rejection| {
                unread(
                    rejection.status(),
                    "bad_body",
                    "본문을 읽지 못했습니다.",
                    None,
                )
            })
    }
}

/// The query. One that does not read is a [`Problem`].
#[derive(Clone, Copy, Debug)]
pub struct Query<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for Query<T> {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Problem> {
        axum::extract::Query::from_request_parts(parts, state)
            .await
            .map(|axum::extract::Query(value)| Self(value))
            .map_err(|rejection: QueryRejection| {
                unread(
                    rejection.status(),
                    "bad_query",
                    "주소의 물음을 읽지 못했습니다.",
                    None,
                )
            })
    }
}

/// The path's parameters. One that does not read is a [`Problem`].
#[derive(Clone, Copy, Debug)]
pub struct Path<T>(pub T);

impl<T: DeserializeOwned + Send, S: Send + Sync> FromRequestParts<S> for Path<T> {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Problem> {
        axum::extract::Path::from_request_parts(parts, state)
            .await
            .map(|axum::extract::Path(value)| Self(value))
            .map_err(|rejection: PathRejection| {
                unread(
                    rejection.status(),
                    "bad_path",
                    "주소의 값을 읽지 못했습니다.",
                    None,
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Context as _;

    use super::*;

    #[test]
    fn the_log_is_not_told_the_value_that_did_not_read() -> anyhow::Result<()> {
        let unread = || {
            serde_json::from_str::<u32>(r#""010-synthetic""#)
                .err()
                .context("it read")
        };
        let undecoded = sqlx::Error::ColumnDecode {
            index: "phone".to_owned(),
            source: Box::new(unread()?),
        };
        for (error, says) in [
            (
                anyhow::Error::new(unread()?).context("the contact"),
                "the contact: JSON did not read",
            ),
            (
                anyhow::Error::new(undecoded),
                "the column phone did not decode",
            ),
            (anyhow::anyhow!("inner").context("outer"), "outer: inner"),
        ] {
            let cause = Problem::from(error).cause.unwrap_or_default();
            assert!(cause.starts_with(says), "{cause}");
            assert!(!cause.contains("010"), "{cause}");
        }
        Ok(())
    }
}

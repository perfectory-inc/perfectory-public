//! One line in the log for each request, the number that ties it to the edge's, and whom its answer shows.

use std::{collections::BTreeSet, sync::Mutex, time::Instant};

use axum::{
    extract::{FromRequestParts, MatchedPath, Request},
    http::{request::Parts, HeaderMap, HeaderName, HeaderValue},
    middleware::Next,
    response::Response,
};
use foundation_shared_kernel::MemberId;
use uuid::Uuid;

use crate::problem::{Problem, Told};

/// The header our own services pass the number on in, and every answer carries it in.
pub const HEADER: HeaderName = HeaderName::from_static("x-request-id");

/// Where the number is read, first to last: the edges in front of us write the first two over whatever a client sent,
/// so only a call from inside, which passed no edge, is believed the third.
const READ_FROM: [HeaderName; 3] = [
    HeaderName::from_static("cf-ray"),
    HeaderName::from_static("x-amz-cf-id"),
    HEADER,
];

tokio::task_local! {
    static ANSWERING: RequestId;
    static MET: Mutex<BTreeSet<MemberId>>;
}

/// The number of the request being answered, for its audit events; none in a run of a program.
#[must_use]
pub fn answering() -> Option<String> {
    ANSWERING
        .try_with(|id| id.0.to_str().unwrap_or_default().to_owned())
        .ok()
}

/// What `answer` comes to, as it does while the request `number` is answered.
#[cfg(test)]
pub(crate) fn as_if_answering<A: std::future::Future>(
    number: &'static str,
    answer: A,
) -> impl std::future::Future<Output = A::Output> {
    ANSWERING.scope(RequestId(HeaderValue::from_static(number)), answer)
}

/// Notes that the request being answered opened something of `member`'s, or found them by their contact: whom staff saw is
/// told by it. Where a member's values are opened says it, once for every route.
pub fn met(member: MemberId) {
    // A run of a program shows no one anything.
    let _ = MET.try_with(|met| {
        if let Ok(mut met) = met.lock() {
            met.insert(member);
        }
    });
}

/// Whom the request being answered met so far.
pub(crate) fn those_met() -> BTreeSet<MemberId> {
    MET.try_with(|met| met.lock().map(|met| met.clone()).unwrap_or_default())
        .unwrap_or_default()
}

/// The request's number: what asks our services passes it on, in [`HEADER`] ([`crate::inward`]).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestId(HeaderValue);

impl RequestId {
    /// As the header's value.
    #[must_use]
    pub const fn header(&self) -> &HeaderValue {
        &self.0
    }

    /// The number the edge or our own service gave, else a new one.
    fn of(headers: &HeaderMap) -> Self {
        READ_FROM
            .iter()
            .find_map(|name| headers.get(name))
            .filter(|value| {
                (1..=64).contains(&value.len())
                    && value
                        .as_bytes()
                        .iter()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_=".contains(byte))
            })
            .cloned()
            .or_else(|| HeaderValue::from_str(&Uuid::now_v7().to_string()).ok())
            .map_or_else(|| Self(HeaderValue::from_static("none")), Self)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RequestId {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Problem> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or_else(|| Problem::internal("a request without its number"))
    }
}

/// The caller the door let in, for the line.
#[derive(Clone, Debug)]
pub(crate) struct Who(pub(crate) String);

/// Answers the request and writes its line: the route's template and ids alone, never the path, the query or a value.
pub(crate) async fn logged(mut request: Request, next: Next) -> Response {
    let start = Instant::now();
    let id = RequestId::of(request.headers());
    let method = request.method().clone();
    let route = request.extensions().get::<MatchedPath>().cloned();
    let route = route.as_ref().map_or("-", MatchedPath::as_str);
    request.extensions_mut().insert(id.clone());

    let answer = MET.scope(Mutex::default(), next.run(request));
    let mut response = ANSWERING.scope(id.clone(), answer).await;

    let status = response.status();
    let ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    let told = response.extensions().get::<Told>();
    let code = told.map(|told| told.code);
    let cause = told.and_then(|told| told.cause.as_deref());
    let who = response.extensions().get::<Who>().map(|who| who.0.as_str());
    let id_text = id.0.to_str().unwrap_or_default();
    macro_rules! line {
        ($level:ident) => {
            tracing::$level!(id = id_text, %method, route, status = status.as_u16(), ms, code, cause, who, "request")
        };
    }
    if status.is_server_error() {
        line!(error);
    } else {
        line!(info);
    }
    response.headers_mut().insert(HEADER, id.0);
    response
}

//! A service's routes: each with its door, and the document they publish.

use std::{
    collections::{BTreeMap, BTreeSet},
    convert::Infallible,
    marker::PhantomData,
    sync::Arc,
    time::Duration,
};

use anyhow::{bail, ensure, Context as _};
use axum::{
    body::{to_bytes, Body},
    extract::{FromRequestParts as _, MatchedPath, RawPathParams, Request},
    http::{header::CONTENT_TYPE, request::Parts, StatusCode},
    middleware::{from_fn, Next},
    response::{IntoResponse as _, Response},
    routing::MethodRouter,
    Router,
};
use foundation_shared_kernel::staff_address;
use serde_json::{json, Map, Value};
use utoipa::{
    openapi::{
        path::Operation,
        security::{HttpAuthScheme, HttpBuilder, SecurityRequirement, SecurityScheme},
        server::ServerBuilder,
        ContentBuilder, OpenApi, Ref, RefOr, ResponseBuilder, Server,
    },
    PartialSchema as _, ToSchema as _,
};
use utoipa_axum::router::{OpenApiRouter, UtoipaMethodRouter};
use uuid::Uuid;

use crate::{
    access::{Caller, Door, Identities},
    audit::Look,
    once,
    problem::Problem,
    request::{those_met, Who},
    run::Limits,
};

/// Where the routes of a document are called. Every document says it.
#[derive(Clone, Copy, Debug)]
pub enum At {
    /// The API platform's one public address.
    Edge,
    /// Beside the staff console, which alone calls them and knows the address from its settings.
    Console,
}

impl At {
    /// As a document's `servers` says it.
    #[must_use]
    pub fn server(self) -> Server {
        // The address is the contract's (`api_edge.hostname`); orchestration/tests/test_api_edge_worker.py holds them equal.
        let (url, says) = match self {
            Self::Edge => ("https://api.perfectory.io", "공개 주소."),
            Self::Console => (
                "/",
                "공개 주소가 없다. 직원 콘솔만 자기 설정의 주소로 부른다.",
            ),
        };
        ServerBuilder::new()
            .url(url)
            .description(Some(says))
            .build()
    }
}

/// The state of a handler behind the door `D`: the service's own state `S`. Its type holds the door, so a handler that
/// takes another door's caller does not fit the route.
///
/// A service whose handlers take `State<App>` writes once
/// `impl<D> FromRef<Behind<D, App>> for App { fn from_ref(behind: &Behind<D, App>) -> App { behind.state.clone() } }`.
#[derive(Debug)]
pub struct Behind<D, S> {
    /// The service's state.
    pub state: S,
    door: PhantomData<fn() -> D>,
}

impl<D, S: Clone> Clone for Behind<D, S> {
    fn clone(&self) -> Self {
        Self::new(self.state.clone())
    }
}

impl<D, S> Behind<D, S> {
    const fn new(state: S) -> Self {
        Self {
            state,
            door: PhantomData,
        }
    }
}

type Bind<S> = Box<dyn FnOnce(&S, &Arc<Known>, Duration) -> anyhow::Result<MethodRouter>>;

/// What every gate of a service knows.
struct Known {
    identities: Identities,
    /// What the service's addresses name ids of: `member_id`, `claim_id`.
    things: BTreeSet<String>,
}

/// A service's routes and their document. Made without the service's state, so the document is written without a
/// database.
pub struct Api<S> {
    document: OpenApiRouter,
    routes: Vec<(Vec<String>, Bind<S>)>,
}

impl<S: Clone + Send + Sync + 'static> Default for Api<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: Clone + Send + Sync + 'static> Api<S> {
    /// No routes.
    #[must_use]
    pub fn new() -> Self {
        Self {
            document: OpenApiRouter::new(),
            routes: Vec::new(),
        }
    }

    /// `routes` ([`routes!`](crate::routes)) behind `door`, answered within [`Limits::answer_within`].
    #[must_use]
    pub fn route<D: Door>(self, door: D, routes: UtoipaMethodRouter<Behind<D, S>>) -> Self {
        self.add(None, door, routes)
    }

    /// [`Self::route`] with its own time limit, for work that takes longer than a read or a write of our store.
    #[must_use]
    pub fn route_within<D: Door>(
        self,
        limit: Duration,
        door: D,
        routes: UtoipaMethodRouter<Behind<D, S>>,
    ) -> Self {
        self.add(Some(limit), door, routes)
    }

    fn add<D: Door>(
        mut self,
        limit: Option<Duration>,
        door: D,
        (schemas, mut paths, methods): UtoipaMethodRouter<Behind<D, S>>,
    ) -> Self {
        let mut writes = false;
        for item in paths.paths.values_mut() {
            if let Some(post) = &mut item.post {
                writes = true;
                once::describe(post, door.needs_key());
            }
            for operation in [
                &mut item.get,
                &mut item.post,
                &mut item.put,
                &mut item.patch,
                &mut item.delete,
                &mut item.head,
                &mut item.options,
                &mut item.trace,
            ]
            .into_iter()
            .flatten()
            {
                describe(operation, &door);
            }
        }
        let served = paths.paths.keys().cloned().collect();
        self.document =
            self.document
                .routes((schemas, paths, MethodRouter::<(), Infallible>::new()));
        self.routes.push((
            served,
            Box::new(move |state, known, usual| {
                door.ready(&known.identities)?;
                ensure!(
                    !writes || known.identities.answers.is_some(),
                    "a service that is asked to do things keeps its answers"
                );
                let known = known.clone();
                let gate = from_fn(move |request: Request, next: Next| {
                    let (door, known) = (door.clone(), known.clone());
                    async move { admitted(&door, &known, request, next).await }
                });
                let limit = limit.unwrap_or(usual);
                let timer = from_fn(move |request: Request, next: Next| async move {
                    in_time(limit, request, next).await
                });
                Ok(methods
                    .with_state(Behind::new(state.clone()))
                    .route_layer(gate)
                    .route_layer(timer))
            }),
        ));
        self
    }

    /// These routes and `other`'s as one service. The document stays that of these: a service that publishes several
    /// writes each from its own routes.
    #[must_use]
    pub fn beside(mut self, other: Self) -> Self {
        self.routes.extend(other.routes);
        self
    }

    /// The document of the routes, called `at`: their operations with each door's security, and [`Problem`] as every
    /// other answer.
    #[must_use]
    pub fn openapi(&self, at: At) -> OpenApi {
        let mut document = self.document.get_openapi().clone();
        document.servers = Some(vec![at.server()]);
        let components = document.components.get_or_insert_with(Default::default);
        components
            .schemas
            .insert(Problem::name().into_owned(), Problem::schema());
        let mut nested = Vec::new();
        Problem::schemas(&mut nested);
        components.schemas.extend(nested);
        for (scheme, says) in [
            ("memberToken", "회원의 로그인 토큰."),
            ("memberPass", "회원에게 준 한 번 쓰는 입장표."),
            (
                "staffToken",
                "직원의 로그인 토큰. 괄호 안은 이 가운데 하나를 가져야 하는 역할.",
            ),
            (
                "serviceToken",
                "AWS 가 우리 서비스의 역할에 서명한 토큰. 괄호 안은 부르는 서비스.",
            ),
        ] {
            components.security_schemes.insert(
                scheme.to_owned(),
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .description(Some(says))
                        .build(),
                ),
            );
        }
        document
    }

    /// The service: every route behind its door, the callers known by `identities`, and the shell's layers around them.
    ///
    /// # Errors
    /// A door asks what `identities` do not hold, or one [`routes!`](crate::routes) names two paths.
    pub fn router(
        self,
        state: &S,
        identities: Identities,
        limits: Limits,
    ) -> anyhow::Result<Router> {
        let paths = self.routes.iter().flat_map(|(served, _)| served);
        let things = paths.flat_map(|path| named(path)).collect();
        let known = Arc::new(Known { identities, things });
        let mut router = Router::new();
        for (served, bind) in self.routes {
            let [path] = served.as_slice() else {
                // It would serve every method of both at each.
                bail!("one `routes!` holds the methods of one path, not of {served:?}");
            };
            router = router.route(path, bind(state, &known, limits.answer_within)?);
        }
        Ok(crate::run::wrapped(router, limits))
    }
}

/// What the template `path` names ids of.
fn named(path: &str) -> impl Iterator<Item = String> + '_ {
    path.split('/')
        .filter_map(|part| part.strip_prefix('{')?.strip_suffix('}'))
        .map(str::to_owned)
}

/// `operation` as its door makes it: the security it asks, why it is public or keeps no look, and the shape of its
/// refusals.
fn describe<D: Door>(operation: &mut Operation, door: &D) {
    let asked = door
        .security()
        .map(|(scheme, roles)| SecurityRequirement::new(scheme, roles));
    // The empty requirement is met by a caller who names no one.
    let no_one = (asked.is_none() || door.or_no_one()).then(SecurityRequirement::default);
    operation.security = Some(no_one.into_iter().chain(asked).collect());
    for (name, because) in [
        ("x-public-because", door.because()),
        ("x-unrecorded-because", door.why_unrecorded()),
    ] {
        if let Some(because) = because {
            operation
                .extensions
                .get_or_insert_with(Default::default)
                .insert(name.to_owned(), because.into());
        }
    }
    let refusal = ResponseBuilder::new()
        .description("거절이나 실패. `code` 로 가른다.")
        .content(
            crate::problem::MEDIA_TYPE,
            ContentBuilder::new()
                .schema(Some(Ref::from_schema_name(Problem::name())))
                .build(),
        )
        .build();
    operation
        .responses
        .responses
        .entry("default".to_owned())
        .or_insert(RefOr::T(refusal));
}

/// The door's answer: the handler's, called with the caller, or the refusal.
async fn admitted<D: Door>(door: &D, known: &Known, request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    let who = match door.admit(&parts, &known.identities).await {
        Ok(who) => who,
        Err(refusal) => return refusal.into_response(),
    };
    let name = D::name(&who);
    let look = match door.looker(&who) {
        Some(staff) => match asked(staff, &mut parts).await {
            Ok(look) => Some(look),
            Err(error) => return Problem::from(error).into_response(),
        },
        None => None,
    };
    parts.extensions.insert(Caller::<D>::new(who));
    let request = Request::from_parts(parts, body);
    let answers = known.identities.answers.as_ref();
    let mut response =
        once::answered(name.as_deref(), door.needs_key(), answers, request, next).await;
    if let Some(look) = look {
        response = kept(look, known, response)
            .await
            .unwrap_or_else(|error| Problem::from(error).into_response());
    }
    if let Some(name) = name {
        response.extensions_mut().insert(Who(name));
    }
    response
}

/// What `staff` ask for, before they are answered.
async fn asked(staff: String, parts: &mut Parts) -> anyhow::Result<Look> {
    let path = RawPathParams::from_request_parts(parts, &())
        .await
        .context("the ids of an address")?
        .iter()
        .map(|(name, id)| (name.to_owned(), id.to_owned()))
        .collect::<Vec<_>>();
    let template = parts.extensions.get::<MatchedPath>();
    let template = template.context("a request without its route")?.as_str();
    Ok(Look {
        route: format!("{} {template}", parts.method),
        staff,
        members: path
            .iter()
            .filter(|(name, _)| name == "member_id")
            .filter_map(|(_, id)| Uuid::parse_str(id).ok())
            .collect(),
        path,
        seen: Map::new(),
    })
}

/// `response`, once `look` at it is on record. A refusal shows nothing, and an act on record says enough of itself, unless
/// members' values were opened for it.
async fn kept(mut look: Look, known: &Known, response: Response) -> anyhow::Result<Response> {
    let met = those_met();
    if !response.status().is_success() || (staff_address::wrote() && met.is_empty()) {
        return Ok(response);
    }
    let (head, mut body) = response.into_parts();
    let kind = head.headers.get(CONTENT_TYPE);
    if kind.is_some_and(|kind| kind.as_bytes().starts_with(b"application/json")) {
        // The handler held it whole already.
        let answer = to_bytes(body, usize::MAX).await?;
        look.seen = rows(&serde_json::from_slice(&answer)?, &known.things);
        body = Body::from(answer);
    }
    look.members.extend(met);
    let looks = known.identities.looks.as_ref();
    looks
        .context("a look with nowhere to keep it")?
        .keep(&look)
        .await?;
    Ok(Response::from_parts(head, body))
}

/// The ids that the rows of `answer` carry of `things`: of each row itself (`listing_id`, or in its `listing`), not of
/// what else is inside it.
fn rows(answer: &Value, things: &BTreeSet<String>) -> Map<String, Value> {
    let lists: Vec<&Vec<Value>> = match answer {
        Value::Array(rows) => vec![rows],
        Value::Object(answer) => answer.values().filter_map(Value::as_array).collect(),
        _ => Vec::new(),
    };
    let mut seen = BTreeMap::<&String, BTreeSet<&str>>::new();
    for row in lists.into_iter().flatten().filter_map(Value::as_object) {
        for name in things {
            let thing = name.strip_suffix("_id").and_then(|thing| row.get(thing));
            let id = row.get(name).or_else(|| thing?.get(name));
            if let Some(id) = id.and_then(Value::as_str) {
                seen.entry(name).or_default().insert(id);
            }
        }
    }
    seen.into_iter()
        .map(|(name, ids)| (name.clone(), json!(ids)))
        .collect()
}

/// The answer within `limit`, or `504`. The work is dropped where it waits, its transaction rolled back.
async fn in_time(limit: Duration, request: Request, next: Next) -> Response {
    tokio::time::timeout(limit, next.run(request))
        .await
        .unwrap_or_else(|_| {
            Problem::new(
                StatusCode::GATEWAY_TIMEOUT,
                "timeout",
                "제때 끝내지 못했습니다. 잠시 뒤 다시 해 주세요.",
            )
            .into_response()
        })
}

//! Who may call a route: its door, and the caller it let in.

use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    ops::Deref,
    sync::Arc,
};

use anyhow::{ensure, Context as _};
use async_trait::async_trait;
use axum::{
    extract::FromRequestParts,
    http::{header::AUTHORIZATION, request::Parts, HeaderMap, StatusCode},
};
use foundation_identity_token::{
    IdentityTokenVerificationError, IdentityTokenVerifier, VerifiedMember,
};
use subtle::ConstantTimeEq as _;
use uuid::Uuid;

use crate::{audit::Looks, once::Answers, Behind, Problem};

/// Verifies one project's sign-in tokens.
#[async_trait]
pub trait Tokens: Send + Sync {
    /// The subject of `token` and the roles granted to them.
    ///
    /// # Errors
    /// The token does not verify, or the issuer's keys could not be read.
    async fn verify(&self, token: &str) -> Result<VerifiedMember, IdentityTokenVerificationError>;
}

#[async_trait]
impl Tokens for IdentityTokenVerifier {
    async fn verify(&self, token: &str) -> Result<VerifiedMember, IdentityTokenVerificationError> {
        self.verify_member(token).await
    }
}

/// Whether a member may act now, as `member.signed_in` says it in the store.
#[derive(Clone, Copy, Debug, Eq, PartialEq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Standing {
    /// They may.
    Acting,
    /// They have yet to verify who they are.
    Unverified,
    /// Staff suspended them: they see their own data, and may leave.
    Suspended,
    /// They left, and may come back until their data is erased.
    Left,
}

impl Standing {
    /// The answer to a request they may not make.
    #[must_use]
    pub fn refusal(self) -> Problem {
        let (code, title) = match self {
            Self::Acting => return Problem::internal("a member who may act was refused"),
            Self::Unverified => ("not_verified", "본인인증을 먼저 해 주세요."),
            Self::Suspended => ("suspended", "이용이 정지된 회원입니다."),
            Self::Left => ("left", "탈퇴한 회원입니다."),
        };
        Problem::new(StatusCode::FORBIDDEN, code, title)
    }
}

/// Knows the members.
#[async_trait]
pub trait Members: Send + Sync {
    /// The member `subject` signs in as and whether they may act, or `None` when they never signed up.
    ///
    /// # Errors
    /// The members could not be read.
    async fn known(&self, subject: &str) -> anyhow::Result<Option<(Uuid, Standing)>>;
}

/// Knows who holds a pass: a word the service gave a member for one opening, for where their token does not go.
#[async_trait]
pub trait Passes: Send + Sync {
    /// Who may open something with `pass`, or `None` when it was used, is over, or was never given.
    ///
    /// # Errors
    /// The passes could not be read.
    async fn holder(&self, pass: &str) -> anyhow::Result<Option<PassHolder>>;
}

/// What the doors know callers by. A service gives what its doors ask; [`Api::router`](crate::Api::router) fails when
/// one is missing.
#[derive(Clone, Default)]
pub struct Identities {
    /// Verifies members' sign-in tokens.
    pub member_tokens: Option<Arc<dyn Tokens>>,
    /// Verifies staff's tokens, the staff project's alone.
    pub staff_tokens: Option<Arc<dyn Tokens>>,
    /// Knows the members.
    pub members: Option<Arc<dyn Members>>,
    /// Knows who holds a pass.
    pub passes: Option<Arc<dyn Passes>>,
    /// Knows our own services.
    pub services: Option<Arc<Services>>,
    /// Keeps what staff were answered.
    pub looks: Option<Arc<dyn Looks>>,
    /// The service's store, where a request sent again finds the answer it was given ([`once`](crate::once)).
    pub answers: Option<Answers>,
}

/// Our services that call this one, and how each shows it is the one it says.
pub struct Services {
    /// Verifies the tokens AWS signs for our roles, those made for this service alone.
    pub tokens: Arc<dyn Tokens>,
    /// The role each runs as, its ARN, by the service's name: who its token says it is.
    pub roles: BTreeMap<String, String>,
    /// The secret each still sends when it has no token, by the service's name.
    // shortcut: two ways in, until every caller has come by its token for a day; then this field goes.
    pub secrets: BTreeMap<String, String>,
}

mod sealed {
    pub trait Sealed {}
}

/// How a route's callers are let in. The doors are this module's alone.
pub trait Door: sealed::Sealed + Clone + Send + Sync + 'static {
    /// What is known of a caller the door let in.
    type Who: Clone + Send + Sync + 'static;

    /// The caller, or the answer that refuses them.
    fn admit(
        &self,
        request: &Parts,
        identities: &Identities,
    ) -> impl Future<Output = Result<Self::Who, Problem>> + Send;

    /// Whether `identities` hold what the door asks.
    ///
    /// # Errors
    /// They do not.
    fn ready(&self, identities: &Identities) -> anyhow::Result<()>;

    /// The security scheme of the published document and the roles of it, `None` for a door open to all.
    fn security(&self) -> Option<(&'static str, Vec<String>)>;

    /// Whether a caller without [`Self::security`]'s token comes in too.
    fn or_no_one(&self) -> bool {
        false
    }

    /// Why the route is anyone's, for a door open to all.
    fn because(&self) -> Option<&'static str> {
        None
    }

    /// Whether a `POST` is refused without its `Idempotency-Key`. A person's is; what Zitadel or a web's own server sends is
    /// sent once.
    fn needs_key(&self) -> bool {
        true
    }

    /// Which staff member's look the answer is, by their number, when the door keeps looks: before it leaves, it is on
    /// record.
    fn looker(&self, _: &Self::Who) -> Option<String> {
        None
    }

    /// Why no look is kept, for a door of staff that keeps none.
    fn why_unrecorded(&self) -> Option<&'static str> {
        None
    }

    /// The caller as the request's log line names them: an id, never a person's value.
    fn name(who: &Self::Who) -> Option<String>;
}

/// The caller the door `D` let in. Only a door makes one.
#[derive(Clone, Debug)]
pub struct Caller<D: Door>(D::Who);

impl<D: Door> Caller<D> {
    pub(crate) const fn new(who: D::Who) -> Self {
        Self(who)
    }
}

impl<D: Door> Deref for Caller<D> {
    type Target = D::Who;

    fn deref(&self) -> &D::Who {
        &self.0
    }
}

impl<D: Door, S: Send + Sync> FromRequestParts<Behind<D, S>> for Caller<D> {
    type Rejection = Problem;

    async fn from_request_parts(
        parts: &mut Parts,
        _: &Behind<D, S>,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or_else(|| Problem::internal("a handler ran before its door"))
    }
}

/// Anyone, and why it is anyone's.
#[derive(Clone, Copy, Debug)]
pub struct Public {
    /// Why the route asks for no caller. It is in the published document.
    pub because: &'static str,
}

impl sealed::Sealed for Public {}

impl Door for Public {
    type Who = ();

    async fn admit(&self, _: &Parts, _: &Identities) -> Result<(), Problem> {
        Ok(())
    }

    fn ready(&self, _: &Identities) -> anyhow::Result<()> {
        ensure!(
            !self.because.trim().is_empty(),
            "a public route says why it is public"
        );
        Ok(())
    }

    fn security(&self) -> Option<(&'static str, Vec<String>)> {
        None
    }

    fn because(&self) -> Option<&'static str> {
        Some(self.because)
    }

    fn needs_key(&self) -> bool {
        false
    }

    fn name((): &()) -> Option<String> {
        None
    }
}

/// Someone with a member's sign-in token, who may be no member yet, or no longer.
#[derive(Clone, Copy, Debug)]
pub struct SignedIn;

/// The caller behind [`SignedIn`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Subject {
    /// The token's subject.
    pub subject: String,
}

impl sealed::Sealed for SignedIn {}

impl Door for SignedIn {
    type Who = Subject;

    async fn admit(&self, request: &Parts, identities: &Identities) -> Result<Subject, Problem> {
        let VerifiedMember { subject, .. } =
            verified(request, identities.member_tokens.as_deref()).await?;
        Ok(Subject { subject })
    }

    fn ready(&self, identities: &Identities) -> anyhow::Result<()> {
        ensure!(
            identities.member_tokens.is_some(),
            "a member's door needs member_tokens"
        );
        Ok(())
    }

    fn security(&self) -> Option<(&'static str, Vec<String>)> {
        Some(("memberToken", Vec::new()))
    }

    fn name(who: &Subject) -> Option<String> {
        Some(format!("login:{}", who.subject))
    }
}

/// A member who may act now: verified, not left and not suspended. Asked at every request.
#[derive(Clone, Copy, Debug)]
pub struct Member;

/// The caller behind [`Member`], [`MemberEvenSuspended`] and [`Joined`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActingMember {
    /// The member.
    pub member_id: Uuid,
    /// The subject they signed in as.
    pub subject: String,
}

impl sealed::Sealed for Member {}

impl Door for Member {
    type Who = ActingMember;

    async fn admit(
        &self,
        request: &Parts,
        identities: &Identities,
    ) -> Result<ActingMember, Problem> {
        match member(request, identities).await? {
            (member, Standing::Acting) => Ok(member),
            (_, standing) => Err(standing.refusal()),
        }
    }

    fn ready(&self, identities: &Identities) -> anyhow::Result<()> {
        ensure!(
            identities.members.is_some(),
            "a member's door needs members"
        );
        SignedIn.ready(identities)
    }

    fn security(&self) -> Option<(&'static str, Vec<String>)> {
        SignedIn.security()
    }

    fn name(who: &ActingMember) -> Option<String> {
        Some(format!("member:{}", who.member_id))
    }
}

/// The member who makes `request`, whether they may act or not.
async fn member(
    request: &Parts,
    identities: &Identities,
) -> Result<(ActingMember, Standing), Problem> {
    let Subject { subject } = SignedIn.admit(request, identities).await?;
    let members = identities.members.as_ref().ok_or_else(unready)?;
    let (member_id, standing) = members.known(&subject).await?.ok_or_else(|| {
        Problem::new(
            StatusCode::NOT_FOUND,
            "not_a_member",
            "이 로그인의 회원이 없습니다.",
        )
    })?;
    Ok((ActingMember { member_id, subject }, standing))
}

/// A member who acts or did until they were suspended: what is their own to see and to end.
#[derive(Clone, Copy, Debug)]
pub struct MemberEvenSuspended;

impl sealed::Sealed for MemberEvenSuspended {}

impl Door for MemberEvenSuspended {
    type Who = ActingMember;

    async fn admit(
        &self,
        request: &Parts,
        identities: &Identities,
    ) -> Result<ActingMember, Problem> {
        match member(request, identities).await? {
            (member, Standing::Acting | Standing::Suspended) => Ok(member),
            (_, standing) => Err(standing.refusal()),
        }
    }

    fn ready(&self, identities: &Identities) -> anyhow::Result<()> {
        Member.ready(identities)
    }

    fn security(&self) -> Option<(&'static str, Vec<String>)> {
        SignedIn.security()
    }

    fn name(who: &ActingMember) -> Option<String> {
        Member::name(who)
    }
}

/// A member who has not left, verified or not: what they need to become one who acts, and to leave.
#[derive(Clone, Copy, Debug)]
pub struct Joined {
    /// Whether a suspended member comes in too.
    pub even_suspended: bool,
}

impl sealed::Sealed for Joined {}

impl Door for Joined {
    type Who = ActingMember;

    async fn admit(
        &self,
        request: &Parts,
        identities: &Identities,
    ) -> Result<ActingMember, Problem> {
        match member(request, identities).await? {
            (member, Standing::Acting | Standing::Unverified) => Ok(member),
            (member, Standing::Suspended) if self.even_suspended => Ok(member),
            (_, standing) => Err(standing.refusal()),
        }
    }

    fn ready(&self, identities: &Identities) -> anyhow::Result<()> {
        Member.ready(identities)
    }

    fn security(&self) -> Option<(&'static str, Vec<String>)> {
        SignedIn.security()
    }

    fn name(who: &ActingMember) -> Option<String> {
        Member::name(who)
    }
}

/// A member by the pass they were given, not by their token. The route uses the pass up.
#[derive(Clone, Copy, Debug)]
pub struct WithPass;

/// The caller behind [`WithPass`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PassHolder {
    /// The member it was given to.
    pub member: ActingMember,
    /// What the service keeps the pass by, never the pass.
    pub pass: Vec<u8>,
}

impl sealed::Sealed for WithPass {}

impl Door for WithPass {
    type Who = PassHolder;

    async fn admit(&self, request: &Parts, identities: &Identities) -> Result<PassHolder, Problem> {
        let pass = bearer(&request.headers).ok_or_else(signed_out)?;
        let passes = identities.passes.as_ref().ok_or_else(unready)?;
        passes.holder(pass).await?.ok_or_else(signed_out)
    }

    fn ready(&self, identities: &Identities) -> anyhow::Result<()> {
        ensure!(identities.passes.is_some(), "a pass's door needs passes");
        Ok(())
    }

    fn security(&self) -> Option<(&'static str, Vec<String>)> {
        Some(("memberPass", Vec::new()))
    }

    fn name(who: &PassHolder) -> Option<String> {
        Member::name(&who.member)
    }
}

/// Anyone, and which member they are when they are one who may act.
///
/// For what the public reads, and a member reads more of. One who signed in and is no member yet, or may not act, is a
/// guest: they see what anyone sees. A token that does not verify is refused, so that a member whose sign-in ended is
/// told so, not shown less.
#[derive(Clone, Copy, Debug)]
pub struct GuestOrMember;

/// The caller behind [`GuestOrMember`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Visitor {
    /// The member, none for a guest.
    pub member: Option<ActingMember>,
}

impl sealed::Sealed for GuestOrMember {}

impl Door for GuestOrMember {
    type Who = Visitor;

    async fn admit(&self, request: &Parts, identities: &Identities) -> Result<Visitor, Problem> {
        if !request.headers.contains_key(AUTHORIZATION) {
            return Ok(Visitor { member: None });
        }
        let Subject { subject } = SignedIn.admit(request, identities).await?;
        let members = identities.members.as_ref().ok_or_else(unready)?;
        let member = match members.known(&subject).await? {
            Some((member_id, Standing::Acting)) => Some(ActingMember { member_id, subject }),
            _ => None,
        };
        Ok(Visitor { member })
    }

    fn ready(&self, identities: &Identities) -> anyhow::Result<()> {
        Member.ready(identities)
    }

    fn security(&self) -> Option<(&'static str, Vec<String>)> {
        SignedIn.security()
    }

    fn or_no_one(&self) -> bool {
        true
    }

    fn name(who: &Visitor) -> Option<String> {
        who.member.as_ref().and_then(Member::name)
    }
}

/// Staff who hold one of the roles a contract names, or any of staff.
///
/// Whatever they are answered is on record: the event the handler wrote, or else one the door writes of the route and the
/// ids in it. A route none of whose answers show a person says so ([`Self::unrecorded`]).
#[derive(Clone, Debug)]
pub struct Staff {
    /// None for any of staff.
    roles: Option<Arc<[String]>>,
    unrecorded: Option<&'static str>,
}

impl Staff {
    /// Staff who hold one of `roles`.
    #[must_use]
    pub fn any_of<R: Into<String>>(roles: impl IntoIterator<Item = R>) -> Self {
        Self {
            roles: Some(roles.into_iter().map(Into::into).collect()),
            unrecorded: None,
        }
    }

    /// Any of staff, whatever roles they hold: for an answer that holds what their roles open.
    #[must_use]
    pub const fn any() -> Self {
        Self {
            roles: None,
            unrecorded: None,
        }
    }

    /// The same door, whose looks are not kept, and why. It is in the published document.
    #[must_use]
    pub const fn unrecorded(mut self, because: &'static str) -> Self {
        self.unrecorded = Some(because);
        self
    }
}

/// The caller behind [`Staff`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StaffMember {
    /// The staff member's Zitadel user number.
    pub staff_id: String,
    /// Their name as an administrator gave it, for what is told to somebody else; none until one did.
    pub staff_name: Option<String>,
    /// The roles they hold.
    pub roles: BTreeSet<String>,
}

impl sealed::Sealed for Staff {}

impl Door for Staff {
    type Who = StaffMember;

    async fn admit(
        &self,
        request: &Parts,
        identities: &Identities,
    ) -> Result<StaffMember, Problem> {
        let staff = verified(request, identities.staff_tokens.as_deref()).await?;
        let holds = |roles: &Arc<[String]>| roles.iter().any(|role| staff.roles.contains(role));
        if self.roles.as_ref().is_none_or(holds) {
            Ok(StaffMember {
                staff_id: staff.subject,
                staff_name: staff.staff_name,
                roles: staff.roles,
            })
        } else {
            Err(Problem::new(
                StatusCode::FORBIDDEN,
                "role_missing",
                "이 일을 할 역할이 없습니다.",
            ))
        }
    }

    fn ready(&self, identities: &Identities) -> anyhow::Result<()> {
        ensure!(
            self.roles.as_ref().is_none_or(|roles| !roles.is_empty()),
            "a staff door names a role"
        );
        ensure!(
            identities.staff_tokens.is_some(),
            "a staff door needs staff_tokens"
        );
        match self.unrecorded {
            Some(because) => ensure!(
                !because.trim().is_empty(),
                "a staff door that keeps no look says why"
            ),
            None => ensure!(
                identities.looks.is_some(),
                "a staff door needs where looks are kept"
            ),
        }
        Ok(())
    }

    fn looker(&self, who: &StaffMember) -> Option<String> {
        self.unrecorded.is_none().then(|| who.staff_id.clone())
    }

    fn why_unrecorded(&self) -> Option<&'static str> {
        self.unrecorded
    }

    fn security(&self) -> Option<(&'static str, Vec<String>)> {
        let roles = self.roles.as_ref().map(|roles| roles.to_vec());
        Some(("staffToken", roles.unwrap_or_default()))
    }

    fn name(who: &StaffMember) -> Option<String> {
        Some(format!("staff:{}", who.staff_id))
    }
}

/// One of our own services, by the role it runs as.
#[derive(Clone, Copy, Debug)]
pub struct Service(pub &'static str);

/// The caller behind [`Service`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CallingService(pub &'static str);

impl sealed::Sealed for Service {}

impl Door for Service {
    type Who = CallingService;

    async fn admit(
        &self,
        request: &Parts,
        identities: &Identities,
    ) -> Result<CallingService, Problem> {
        let services = identities.services.as_deref().ok_or_else(unready)?;
        let role = services.roles.get(self.0).ok_or_else(unready)?;
        let sent = bearer(&request.headers).ok_or_else(signed_out)?;
        if services
            .secrets
            .get(self.0)
            .is_some_and(|secret| bool::from(sent.as_bytes().ct_eq(secret.as_bytes())))
        {
            tracing::info!(service = self.0, "a service came by its secret");
            return Ok(CallingService(self.0));
        }
        let caller = verified(request, Some(&*services.tokens)).await?;
        if caller.subject == *role {
            Ok(CallingService(self.0))
        } else {
            tracing::warn!(wanted = self.0, "another role's token was refused");
            Err(signed_out())
        }
    }

    fn ready(&self, identities: &Identities) -> anyhow::Result<()> {
        let services = identities
            .services
            .as_deref()
            .context("a service's door needs services")?;
        ensure!(
            services.roles.contains_key(self.0),
            "a route is for the service {}, which does not say it calls this one (its service.json)",
            self.0
        );
        ensure!(
            services
                .secrets
                .get(self.0)
                .is_none_or(|secret| secret.len() >= 32),
            "the secret of the service {} is shorter than 32 characters",
            self.0
        );
        Ok(())
    }

    fn security(&self) -> Option<(&'static str, Vec<String>)> {
        Some(("serviceSecret", vec![self.0.to_owned()]))
    }

    fn needs_key(&self) -> bool {
        false
    }

    fn name(who: &CallingService) -> Option<String> {
        Some(format!("service:{}", who.0))
    }
}

/// The token of `Authorization: Bearer <token>`.
fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (scheme, token) = headers.get(AUTHORIZATION)?.to_str().ok()?.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

async fn verified(request: &Parts, tokens: Option<&dyn Tokens>) -> Result<VerifiedMember, Problem> {
    let token = bearer(&request.headers).ok_or_else(signed_out)?;
    tokens
        .ok_or_else(unready)?
        .verify(token)
        .await
        .map_err(|error| match error {
            IdentityTokenVerificationError::Unauthorized => signed_out(),
            IdentityTokenVerificationError::Infrastructure => Problem::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "sign_in_unavailable",
                "지금 로그인을 확인할 수 없습니다.",
            )
            .caused_by("the identity provider's keys could not be read"),
        })
}

/// The one refusal of a caller who is not signed in: it does not say what was wrong with the token.
#[must_use]
pub fn signed_out() -> Problem {
    Problem::new(
        StatusCode::UNAUTHORIZED,
        "signed_out",
        "로그인이 필요합니다.",
    )
}

/// A door asked for what the service was not given; [`Door::ready`] refuses the start, so no request comes here.
fn unready() -> Problem {
    Problem::internal("a door lacks what it knows callers by")
}

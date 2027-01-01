//! The role's credentials and signatures. Every key is made as the test runs.

use std::sync::atomic::{AtomicUsize, Ordering};

use aws_credential_types::provider::future;
use uuid::Uuid;

use super::*;

/// The address a task asks for its role's credentials: it gives new ones `gives` times, then refuses.
#[derive(Debug)]
struct Address {
    asked: Arc<AtomicUsize>,
    gives: usize,
    lasts: Duration,
}

impl ProvideCredentials for Address {
    fn provide_credentials<'a>(&'a self) -> future::ProvideCredentials<'a>
    where
        Self: 'a,
    {
        let made = || Uuid::new_v4().simple().to_string();
        let given = if self.asked.fetch_add(1, Ordering::SeqCst) < self.gives {
            let until = SystemTime::now() + self.lasts;
            Ok(Credentials::new(
                made(),
                made(),
                Some(made()),
                Some(until),
                "fixture",
            ))
        } else {
            Err(CredentialsError::not_loaded("the address refused"))
        };
        future::ProvideCredentials::ready(given)
    }
}

fn role(gives: usize, lasts: Duration) -> (TaskRole, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let address = Address {
        asked: Arc::clone(&asked),
        gives,
        lasts,
    };
    let role = TaskRole::asking(SharedCredentialsProvider::new(address));
    (role, asked)
}

/// A session that signs for Glue with a role's credentials made here.
pub(crate) fn signing() -> RoleSession {
    RoleSession {
        role: role(1, Duration::from_hours(1)).0,
        region: "ap-northeast-2".to_owned(),
        service: GLUE.to_owned(),
    }
}

/// Whether `received` arrived as `session` signed it: AWS signs what it receives again, over the headers the
/// signature names, and refuses a request whose signature is another.
pub(crate) async fn arrived_as_signed(
    session: &RoleSession,
    received: &wiremock::Request,
) -> anyhow::Result<bool> {
    let text = |name: &str| {
        let value = received.headers.get(name);
        let value = value.with_context(|| format!("the request came without {name}"))?;
        anyhow::Ok(value.to_str()?.to_owned())
    };
    let authorization = text("authorization")?;
    let named = authorization
        .split_once("SignedHeaders=")
        .and_then(|(_, rest)| rest.split_once(','))
        .context("the signature names its headers")?
        .0;
    let at = chrono::NaiveDateTime::parse_from_str(&text("x-amz-date")?, "%Y%m%dT%H%M%SZ")?;
    let mut again = reqwest::Request::new(received.method.clone(), received.url.clone());
    for name in named.split(';').filter(|name| !name.starts_with("x-amz-")) {
        let value = HeaderValue::from_str(&text(name)?)?;
        again
            .headers_mut()
            .insert(HeaderName::try_from(name)?, value);
    }
    *again.body_mut() = Some(received.body.clone().into());
    let signed = session.signature(
        session.role.credentials().await?,
        at.and_utc().into(),
        &HttpRequest::new(again),
    )?;
    let expected = signed.iter().find(|(name, _)| name == "authorization");
    Ok(expected.is_some_and(|(_, value)| value.as_bytes() == authorization.as_bytes()))
}

#[tokio::test]
async fn credentials_are_asked_for_again_only_shortly_before_they_expire() -> anyhow::Result<()> {
    let (hour, minutes) = (Duration::from_hours(1), Duration::from_mins(4));
    // The second call's credentials: the first's, others, or none.
    for (gives, lasts, asks, kept) in [
        (2, hour, 1, Some(true)),
        (2, minutes, 2, Some(false)),
        // The address refuses: the ones held go on while they last.
        (1, minutes, 2, Some(true)),
        (1, Duration::ZERO, 2, None),
    ] {
        let (role, asked) = role(gives, lasts);
        let first = role.credentials().await?;
        let second = role.credentials().await.ok();
        let same = second.map(|second| second.access_key_id() == first.access_key_id());
        assert_eq!(
            (same, asked.load(Ordering::SeqCst)),
            (kept, asks),
            "{gives} {lasts:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_file_is_opened_with_the_credentials_the_requests_are_signed_with() -> anyhow::Result<()>
{
    let (role, asked) = role(2, Duration::from_hours(1));
    let signs = role.credentials().await?;
    let opens = role
        .provide_credential(&reqsign_core::Context::new())
        .await?
        .context("the role opens files")?;
    assert_eq!(opens.access_key_id, signs.access_key_id());
    assert_eq!(opens.secret_access_key, signs.secret_access_key());
    assert_eq!(opens.session_token.as_deref(), signs.session_token());
    assert!(opens.expires_in.is_some());
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn a_catalog_is_signed_only_where_its_properties_say_for_what() -> anyhow::Result<()> {
    assert!(RoleSession::asked_by(&HashMap::new()).await?.is_none());
    let mut asked: HashMap<String, String> = properties("ap-northeast-2").into();
    assert!(RoleSession::asked_by(&asked).await?.is_some());
    asked.remove(SIGNING_REGION);
    let refused = RoleSession::asked_by(&asked).await.err();
    assert!(refused.is_some_and(|error| error.to_string().contains(SIGNING_REGION)));
    Ok(())
}

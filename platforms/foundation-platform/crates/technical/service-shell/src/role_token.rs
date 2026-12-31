//! What this service shows another of ours: a token AWS signs for its task's role, for that one service alone.

use std::time::{Duration, SystemTime};

use anyhow::Context as _;
use aws_sdk_sts::Client;
use tokio::sync::Mutex;

/// How long one token is good for, in seconds: the roles may ask for no longer (`infra/aws/service-callers.tf`).
const LASTS_S: i32 = 300;
/// A token this close to its end is not sent.
const SPARE: Duration = Duration::from_secs(60);

/// This service's proof of who it is to one other service. AWS makes it for the role the task runs as, so no secret is
/// kept, and the other checks it at the [`Service`](crate::Service) door.
// No `Debug`: whoever has the token is this service until it ends.
pub struct RoleToken {
    sts: Client,
    audience: &'static str,
    held: Mutex<Option<Held>>,
}

struct Held {
    token: String,
    until: SystemTime,
}

impl RoleToken {
    /// The proof to the service named `audience`, asked of `sts`.
    #[must_use]
    pub fn new(sts: Client, audience: &'static str) -> Self {
        Self {
            sts,
            audience,
            held: Mutex::new(None),
        }
    }

    /// The same, asked as the role this task runs as.
    pub async fn of_this_task(audience: &'static str) -> Self {
        let aws = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .timeout_config(
                aws_config::timeout::TimeoutConfig::builder()
                    .operation_timeout(Duration::from_secs(3))
                    .build(),
            )
            .load()
            .await;
        Self::new(Client::new(&aws), audience)
    }

    /// A token good for a minute or more: the held one, or a new one.
    ///
    /// # Errors
    /// AWS gave none.
    pub async fn get(&self) -> anyhow::Result<String> {
        let mut held = self.held.lock().await;
        if let Some(held) = held
            .as_ref()
            .filter(|held| SystemTime::now() + SPARE < held.until)
        {
            return Ok(held.token.clone());
        }
        let given = self
            .sts
            .get_web_identity_token()
            .audience(self.audience)
            .signing_algorithm("ES384")
            .duration_seconds(LASTS_S)
            .send()
            .await
            .context("AWS gave this service's role no token")?;
        let token = given
            .web_identity_token
            .context("AWS answered without a token")?;
        let until = given
            .expiration
            .context("AWS answered without the token's end")?
            .try_into()
            .context("the token's end is not a time")?;
        *held = Some(Held {
            token: token.clone(),
            until,
        });
        drop(held);
        Ok(token)
    }
}

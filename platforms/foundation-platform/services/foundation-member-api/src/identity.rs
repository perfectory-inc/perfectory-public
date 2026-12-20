//! A member's identity verification (본인인증).
//!
//! The web hands the verification's result token to the service, and the service redeems it with the verification
//! agency, server to server, for the person's CI and name. Neither is kept: the CI becomes its HMAC
//! (`Vault::identity`) and the name is only compared.

use async_trait::async_trait;

/// The person a verification names. No `Debug`: both values are personal and stay in memory.
pub struct VerifiedPerson {
    /// The CI (연계정보) the agency returned.
    pub ci: String,
    /// The real name the agency returned.
    pub name: String,
}

/// Why a verification token gave no person.
#[derive(Debug)]
pub enum IdentityError {
    /// The agency refused the token: forged, used or expired.
    Refused,
    /// The agency could not be asked.
    Unavailable(String),
}

impl std::fmt::Display for IdentityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused => write!(f, "the identity verification token was refused"),
            Self::Unavailable(why) => write!(
                f,
                "the identity verification agency could not be asked: {why}"
            ),
        }
    }
}

impl std::error::Error for IdentityError {}

/// Redeems a verification's result token.
#[async_trait]
pub trait IdentityVerifier: Send + Sync {
    /// The person `token` names.
    ///
    /// # Errors
    /// The agency refused the token or could not be asked.
    async fn verify(&self, token: &str) -> Result<VerifiedPerson, IdentityError>;
}

//! A company agent's side of a business claim and a member's documents (`BusinessAgent`, `BusinessDocument` of the
//! member contract): an agent's, and a direct listing's title deed.

use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};

use super::{Call, CallBody, MemberApiClient, MemberApiError};

/// A company agent's side of a business claim (`BusinessAgent` of the member contract): the tax office is asked with
/// the 대표's name, and staff check the documents.
#[derive(Debug, Clone, Copy)]
pub struct BusinessAgent<'a> {
    /// The 대표's name as the certificate writes it.
    pub representative_name: &'a str,
    /// The uploaded power of attorney's id.
    pub power_of_attorney: &'a str,
    /// The uploaded seal certificate's id.
    pub seal_certificate: &'a str,
}

/// A company agent's document the member API kept (`BusinessDocument` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusinessDocumentKept {
    /// Its id, for the claim's agent.
    pub document_id: String,
    /// `power_of_attorney` or `seal_certificate`: the same file kept before keeps its first kind.
    pub kind: String,
}

/// What a company agent's document upload came to (`uploadBusinessDocument`'s answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentUploaded {
    /// Kept (201).
    Kept(BusinessDocumentKept),
    /// The sign-in has no member, or they left (404).
    NotAMember,
    /// Nothing kept (422): `kind`, `listing` (a title deed without the member's own listing) or `empty`.
    Refused(String),
    /// The member's uploads of the day are used up (429).
    TooMany,
    /// Not a JPEG, PNG or PDF (415).
    Unsupported,
    /// Past the member API's size (413).
    TooLarge,
}

impl MemberApiClient {
    /// Uploads the member `token` signs in as's photo of a document of `kind` (`power_of_attorney`, `seal_certificate`
    /// or `title_deed`; `bytes`, as `media_type`), for their listing `listing_id` if one (a title deed's always): the
    /// member API keeps it for staff, and reads a title deed.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn upload_business_document(
        &self,
        token: &str,
        (kind, listing_id): (&str, Option<&str>),
        media_type: &str,
        bytes: &[u8],
    ) -> Result<DocumentUploaded, MemberApiError> {
        #[derive(Deserialize)]
        struct Refusal {
            result: String,
        }
        let response = self
            .send(Call {
                operation: "upload_business_document",
                method: Method::POST,
                path: "v1/members/me/business-documents",
                query: &std::iter::once(("kind", kind.to_owned()))
                    .chain(listing_id.map(|id| ("listing_id", id.to_owned())))
                    .collect::<Vec<_>>(),
                token,
                body: Some(CallBody::Bytes(media_type, bytes)),
                retry: false,
            })
            .await?;
        match response.status() {
            StatusCode::CREATED => Ok(DocumentUploaded::Kept(Self::decode(response).await?)),
            StatusCode::NOT_FOUND => Ok(DocumentUploaded::NotAMember),
            StatusCode::TOO_MANY_REQUESTS => Ok(DocumentUploaded::TooMany),
            StatusCode::UNSUPPORTED_MEDIA_TYPE => Ok(DocumentUploaded::Unsupported),
            StatusCode::PAYLOAD_TOO_LARGE => Ok(DocumentUploaded::TooLarge),
            StatusCode::UNPROCESSABLE_ENTITY => Ok(DocumentUploaded::Refused(
                Self::decode::<Refusal>(response).await?.result,
            )),
            status => Err(MemberApiError::Status(status)),
        }
    }
}

//! The contract's resources by name, for the routes' document.
//!
//! `config/member.contract.json` alone says what each holds: a route names one here, and [`document`] puts the
//! contract's own definition under the name.

use anyhow::{ensure, Context as _};
use serde_json::{json, Value};
use utoipa::{
    openapi::{schema::Schema, KnownFormat, ObjectBuilder, Ref, RefOr, SchemaFormat, Type},
    PartialSchema, ToSchema,
};

macro_rules! resources {
    ($($name:ident),* $(,)?) => {
        $(
            #[doc = concat!("The contract's `", stringify!($name), "`.")]
            pub enum $name {}

            impl PartialSchema for $name {
                fn schema() -> RefOr<Schema> {
                    RefOr::T(Schema::default())
                }
            }

            impl ToSchema for $name {}
        )*

        /// The names a route may use, each the contract's.
        const RESOURCES: &[&str] = &[$(stringify!($name)),*];
    };
}

resources! {
    Brokerage, BrokerageClaim, BrokerageInvite, BrokerageJoin, BrokerageMembership, BrokerageRoleChange,
    BusinessCertificate, BusinessClaim, BusinessClaimState, BusinessDocument, BusinessMembership, BusinessRequest,
    Consent, ConsentAction, ConsentTerms, IdentityRecord, IdentityVerification, IdentityVerificationStart, Interest,
    InvitedBrokerage, Member, MemberRef, MemberSuspension, NewConsent, NewMember, Notification, NotificationsMarked,
    OfficeMember, StaffBrokerageMembership, StaffBrokeragePlacement, StaffBrokerageRemoval, StaffBusinessCertificate,
    StaffBusinessDecision, StaffBusinessDocument, StaffBusinessPlacement, StaffBusinessRemoval, StaffInquiry,
    StaffInquiryPage, StaffMemberLookup, StaffMemberSuspension, StaffOwnershipDocument, StaffPaperMask, StaffSession,
    StaffWaitingPaper, TermsDecision, TermsDraft, UnreadNotifications,
}

/// What an interest is in (`Interest.target_kind`).
pub enum TargetKind {}

impl PartialSchema for TargetKind {
    fn schema() -> RefOr<Schema> {
        Ref::new("#/components/schemas/Interest/properties/target_kind").into()
    }
}

/// What a notification tells of (`Notification.kind`).
pub enum NotificationKind {}

impl PartialSchema for NotificationKind {
    fn schema() -> RefOr<Schema> {
        Ref::new("#/components/schemas/Notification/properties/kind").into()
    }
}

/// A photo's or a document's bytes.
pub enum Photo {}

impl PartialSchema for Photo {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(Type::String)
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary)))
            .into()
    }
}

impl ToSchema for Photo {}

/// `document`, the routes', as it is published (`generated/openapi/member.v1.json`): the contract's definitions under
/// their names, its `x-` keys and notes left out, and the operations of our own services left out.
///
/// # Errors
/// The contract defines no resource a route names.
pub fn document(mut document: Value, contract: &Value) -> anyhow::Result<Value> {
    let mut defined = contract["$defs"].clone();
    publish(&mut defined);
    let defined = defined
        .as_object()
        .context("config/member.contract.json has no $defs")?;
    for name in RESOURCES {
        ensure!(
            defined.contains_key(*name),
            "a route names {name}, which config/member.contract.json does not define"
        );
    }
    document["info"] = json!({ "title": "Perfectory member API", "version": "1" });
    document["components"]["schemas"]
        .as_object_mut()
        .context("the routes' document has no schemas")?
        .extend(defined.clone());
    let paths = document["paths"]
        .as_object_mut()
        .context("the routes' document has no paths")?;
    for operations in paths.values_mut().filter_map(Value::as_object_mut) {
        operations.retain(|_, operation| {
            operation["security"] != json!([{ "serviceSecret": [crate::LISTING] }])
        });
    }
    paths.retain(|_, operations| {
        operations
            .as_object()
            .is_none_or(|operations| !operations.is_empty())
    });
    Ok(document)
}

/// Leaves out the contract's `x-` keys and notes and points its `$defs` references at the components.
fn publish(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !key.starts_with("x-") && key != "$comment");
            if let Some(Value::String(reference)) = map.get_mut("$ref") {
                *reference = reference.replace("#/$defs/", "#/components/schemas/");
            }
            map.values_mut().for_each(publish);
        }
        Value::Array(items) => items.iter_mut().for_each(publish),
        _ => {}
    }
}

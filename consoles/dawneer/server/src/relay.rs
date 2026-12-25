//! The Foundation routes the console may reach, and nothing else.
//!
//! The browser asks `/api/foundation/<path>`; only a method and path on this list is relayed to
//! `<foundation>/catalog/v1/<path>`. Everything is decided by Foundation and the Identity
//! Platform — this list only narrows what a signed-in browser can even ask for.

use axum::http::Method;

/// One segment of an allowed route.
enum Segment {
    Literal(&'static str),
    Uuid,
    OneOf(&'static [&'static str]),
    /// An AWS lane's id: `[a-z][a-z0-9_]*`, as orchestration/jobs.v1.json names it.
    LaneId,
    /// A person's id at the issuer: digits.
    AccountId,
    /// The id Amazon SES gives a mail it receives: letters, digits and hyphens.
    MailId,
    /// A message's place in its conversation.
    Number,
}

use Segment::{AccountId, LaneId, Literal, MailId, Number, OneOf, Uuid};

/// The relayed Foundation routes: the steward API and read-only status views.
const ROUTES: &[(Method, &[Segment])] = &[
    // Every dataset and what feeds it. Read-only.
    (Method::GET, &[Literal("pipeline-graph")]),
    // The canonical industrial complexes, read-only; edits stay with their owners.
    (Method::GET, &[Literal("complexes")]),
    (Method::GET, &[Literal("complexes"), Uuid]),
    (Method::GET, &[Literal("lineage-review"), Literal("items")]),
    (
        Method::GET,
        &[Literal("lineage-review"), Literal("items"), Uuid],
    ),
    (
        Method::POST,
        &[
            Literal("lineage-review"),
            Literal("items"),
            Uuid,
            OneOf(&["claim", "release", "decisions"]),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("lineage-review"),
            Literal("decisions"),
            Uuid,
            Literal("approval"),
        ],
    ),
];

fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// The data catalog routes: the browser asks `/api/data-catalog/<path>` and only
/// these are relayed to `<foundation>/data-catalog/v1/<path>`: reads, and the one write an operator
/// makes, running one AWS lane once now, which Foundation authorizes per lane.
const DATA_CATALOG_ROUTES: &[(Method, &[Segment])] = &[
    (Method::GET, &[Literal("entity")]),
    // The AWS lanes the job list declares; their runs are Dagster's own screen.
    (Method::GET, &[Literal("lanes")]),
    // Every source's state, as Dagster last judged it.
    (Method::GET, &[Literal("data-status")]),
    // Run one lane once now.
    (
        Method::POST,
        &[Literal("lanes"), LaneId, Literal("run-now")],
    ),
    // The audit chain: read by account, object and time, exported, and its importers. Read
    // only: the chain is written by the actions it records.
    (Method::GET, &[Literal("audit"), Literal("events")]),
    (
        Method::GET,
        &[Literal("audit"), Literal("events"), Literal("export")],
    ),
    (Method::GET, &[Literal("audit"), Literal("import-status")]),
];

/// The listing review routes: the browser asks `/api/listing/<path>` and only these are
/// relayed to `<listing>/v1/<path>`: the listings and the reports that wait, and one listing's case, read and decided. The
/// listing API checks the reviewer's role; this list only narrows what a signed-in browser can ask for.
const LISTING_ROUTES: &[(Method, &[Segment])] = &[
    (
        Method::GET,
        &[Literal("staff"), OneOf(&["listings", "reports"])],
    ),
    (
        Method::GET,
        &[Literal("staff"), Literal("cases"), Literal("listing"), Uuid],
    ),
    (
        Method::POST,
        &[Literal("staff"), Literal("cases"), Literal("listing"), Uuid],
    ),
    // The public record of a parcel a listing leaves out: its number and area.
    (
        Method::GET,
        &[Literal("places"), Uuid, Literal("building-sites")],
    ),
    // An owner's listing passed to the brokerage under the contract they signed, and given back.
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("listings"),
            Uuid,
            OneOf(&["entrust", "release"]),
        ],
    ),
    // The public names of the regions codes stand for.
    (Method::GET, &[Literal("regions:lookup")]),
];

/// The member service's terms: the browser asks `/api/member/<path>` and only these are relayed to
/// `<api edge>/v1/<path>`: the published versions, and the drafts staff write and another staff member
/// approves; and members' claims to an office or a business, their places in them and the documents they uploaded,
/// which staff check and decide; customers' mail to the inquiry address, read alone; members' requests for help buying,
/// which the brokerage's agents take; and what members write to the brokerage, which they answer. The member
/// API checks the staff roles and the two-person rule; this list only narrows what a signed-in browser can ask for.
const MEMBER_ROUTES: &[(Method, &[Segment])] = &[
    (Method::GET, &[Literal("terms"), Literal("versions")]),
    (Method::GET, &[Literal("staff"), Literal("terms")]),
    (Method::POST, &[Literal("staff"), Literal("terms")]),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("terms"),
            Uuid,
            OneOf(&["revisions", "decision"]),
        ],
    ),
    (
        Method::POST,
        &[Literal("staff"), Literal("members"), Literal("lookup")],
    ),
    // A member's places, one ended, and their documents.
    (
        Method::GET,
        &[
            Literal("staff"),
            Literal("members"),
            Uuid,
            OneOf(&["memberships", "documents"]),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("members"),
            Uuid,
            Literal("memberships"),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("members"),
            Uuid,
            Literal("memberships"),
            Uuid,
            Literal("end"),
        ],
    ),
    // The roster's offices with a registration number, to put a member in one.
    (Method::GET, &[Literal("staff"), Literal("broker-offices")]),
    // A member suspended for breaking a rule of the terms, and the suspension lifted.
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("members"),
            Uuid,
            Literal("suspension"),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("members"),
            Uuid,
            Literal("suspension"),
            Literal("end"),
        ],
    ),
    // Claims to an office or a business: the list, one opened and decided, its earlier representatives asked about.
    (Method::GET, &[Literal("staff"), Literal("claims")]),
    (Method::GET, &[Literal("staff"), Literal("claims"), Uuid]),
    (Method::POST, &[Literal("staff"), Literal("claims"), Uuid]),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("claims"),
            Uuid,
            Literal("ask-representatives"),
        ],
    ),
    // A direct listing's ownership documents, a title deed read and compared (owner 2026-12-21).
    (
        Method::GET,
        &[
            Literal("staff"),
            Literal("listings"),
            Uuid,
            Literal("ownership"),
        ],
    ),
    // Members' uploaded documents: the list, one opened, its numbers painted over, read again.
    (Method::GET, &[Literal("staff"), Literal("documents")]),
    (Method::GET, &[Literal("staff"), Literal("documents"), Uuid]),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("documents"),
            Uuid,
            OneOf(&["mask", "reading"]),
        ],
    ),
    // Customers' mail to the inquiry address: a page of the list, and one mail as text.
    (Method::GET, &[Literal("staff"), Literal("inquiries")]),
    (
        Method::GET,
        &[Literal("staff"), Literal("inquiries"), MailId],
    ),
    // Members' requests for help buying: the list, one opened with the listings that may be sent, its member's contact,
    // a listing sent, what an agent does, and who lists a listing the member left to them.
    (Method::GET, &[Literal("staff"), Literal("deal-requests")]),
    // How many each agent has, and those of one who goes given back to no one.
    (
        Method::GET,
        &[
            Literal("staff"),
            Literal("deal-requests"),
            Literal("assignees"),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("deal-assignees"),
            AccountId,
            Literal("release"),
        ],
    ),
    (
        Method::GET,
        &[Literal("staff"), Literal("deal-requests"), Uuid],
    ),
    (
        Method::GET,
        &[
            Literal("staff"),
            Literal("deal-requests"),
            Uuid,
            Literal("listings"),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("deal-requests"),
            Uuid,
            OneOf(&[
                "contact",
                "sends",
                "steps",
                "seller-contact",
                "seller-conversation",
            ]),
        ],
    ),
    // The listings the brokerage has under a contract.
    (
        Method::GET,
        &[Literal("staff"), Literal("listings-under-contract")],
    ),
    // What members write to the brokerage: the list, one and its messages, an answer, and that they were read.
    (Method::GET, &[Literal("staff"), Literal("conversations")]),
    (
        Method::GET,
        &[Literal("staff"), Literal("conversations"), Uuid],
    ),
    (
        Method::GET,
        &[
            Literal("staff"),
            Literal("conversations"),
            Uuid,
            Literal("messages"),
        ],
    ),
    (
        Method::GET,
        &[
            Literal("staff"),
            Literal("conversations"),
            Uuid,
            Literal("messages"),
            Literal("search"),
        ],
    ),
    // What the asker often writes there: their own list, read and changed whole.
    (Method::GET, &[Literal("staff"), Literal("saved-replies")]),
    (Method::PUT, &[Literal("staff"), Literal("saved-replies")]),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("conversations"),
            Uuid,
            OneOf(&["messages", "read", "visits"]),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("conversations"),
            Uuid,
            Literal("visits"),
            Number,
            OneOf(&["agree", "cancel"]),
        ],
    ),
    // A photo of one, and a message its own writer takes back.
    (
        Method::GET,
        &[
            Literal("staff"),
            Literal("conversations"),
            Uuid,
            Literal("photos"),
            Uuid,
        ],
    ),
    (
        Method::DELETE,
        &[
            Literal("staff"),
            Literal("conversations"),
            Uuid,
            Literal("messages"),
            Number,
        ],
    ),
    // Messages that members reported: the list, one with what was written around it and its photos, and the decision.
    (
        Method::GET,
        &[Literal("staff"), Literal("conversation-reports")],
    ),
    (
        Method::GET,
        &[Literal("staff"), Literal("conversation-reports"), Uuid],
    ),
    (
        Method::GET,
        &[
            Literal("staff"),
            Literal("conversation-reports"),
            Uuid,
            Literal("photos"),
            Uuid,
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("conversation-reports"),
            Uuid,
            Literal("decision"),
        ],
    ),
];

/// The identity routes: the browser asks `/api/identity/<path>` and only these are relayed to
/// `<identity>/identity/v1/<path>`: what the person may do themselves, the names of the staff, and the staff's accounts
/// and roles, which an administrator alone reads and changes. The identity API checks who asks.
const IDENTITY_ROUTES: &[(Method, &[Segment])] = &[
    (Method::POST, &[Literal("policy"), Literal("decisions")]),
    (Method::GET, &[Literal("staff-names")]),
    (Method::GET, &[Literal("staff-accounts")]),
    (Method::POST, &[Literal("staff-accounts")]),
    (
        Method::PUT,
        &[
            Literal("staff-accounts"),
            AccountId,
            OneOf(&["name", "roles"]),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff-accounts"),
            AccountId,
            OneOf(&["deactivate", "password-link"]),
        ],
    ),
];

/// Whether `method path` (path relative to `/catalog/v1/`) may be relayed.
#[must_use]
pub fn allowed(method: &Method, path: &str) -> bool {
    matches(ROUTES, method, path)
}

/// Whether `method path` (path relative to `/data-catalog/v1/`) may be relayed.
#[must_use]
pub fn data_catalog_allowed(method: &Method, path: &str) -> bool {
    matches(DATA_CATALOG_ROUTES, method, path)
}

/// Whether `method path` (path relative to the listing API's `/v1/`) may be relayed.
#[must_use]
pub fn listing_allowed(method: &Method, path: &str) -> bool {
    matches(LISTING_ROUTES, method, path)
}

/// Whether `method path` (path relative to the member API's `/v1/`) may be relayed.
#[must_use]
pub fn member_allowed(method: &Method, path: &str) -> bool {
    matches(MEMBER_ROUTES, method, path)
}

/// Whether `method path` (path relative to `/identity/v1/`) may be relayed.
#[must_use]
pub fn identity_allowed(method: &Method, path: &str) -> bool {
    matches(IDENTITY_ROUTES, method, path)
}

fn is_account_id(value: &str) -> bool {
    (1..=40).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
}

fn is_lane_id(value: &str) -> bool {
    let mut bytes = value.bytes();
    bytes.next().is_some_and(|first| first.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_mail_id(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn is_number(value: &str) -> bool {
    (1..=10).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
}

fn matches(routes: &[(Method, &[Segment])], method: &Method, path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    routes.iter().any(|(m, segments)| {
        m == method
            && segments.len() == parts.len()
            && segments
                .iter()
                .zip(&parts)
                .all(|(segment, part)| match segment {
                    Literal(literal) => literal == part,
                    Uuid => is_uuid(part),
                    AccountId => is_account_id(part),
                    LaneId => is_lane_id(part),
                    MailId => is_mail_id(part),
                    Number => is_number(part),
                    OneOf(options) => options.contains(part),
                })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-5000-8000-000000000001";

    #[test]
    fn only_the_listed_routes_are_relayed() {
        assert!(allowed(&Method::GET, "lineage-review/items"));
        assert!(allowed(&Method::GET, &format!("lineage-review/items/{ID}")));
        assert!(allowed(
            &Method::POST,
            &format!("lineage-review/items/{ID}/decisions")
        ));
        assert!(allowed(
            &Method::POST,
            &format!("lineage-review/decisions/{ID}/approval")
        ));

        assert!(
            !allowed(&Method::DELETE, "lineage-review/items"),
            "another method"
        );
        assert!(
            !allowed(&Method::POST, "lineage-review/items"),
            "another method"
        );
        assert!(
            allowed(&Method::GET, "pipeline-graph"),
            "the data flow map reads it"
        );
        assert!(
            !allowed(&Method::POST, "pipeline-graph"),
            "status views are read-only"
        );
        assert!(allowed(&Method::GET, "complexes"));
        assert!(allowed(&Method::GET, &format!("complexes/{ID}")));
        assert!(
            !allowed(&Method::POST, "complexes"),
            "registering a complex is not the console's"
        );
        assert!(
            !allowed(&Method::GET, &format!("complexes/{ID}/attachments")),
            "another route"
        );
        assert!(!allowed(
            &Method::POST,
            &format!("lineage-review/items/{ID}/delete")
        ));
        assert!(
            !allowed(&Method::GET, "lineage-review/items/../../internal"),
            "not an id"
        );
        assert!(
            !allowed(&Method::GET, &format!("lineage-review/items/{ID}/")),
            "trailing segment"
        );
    }

    #[test]
    fn an_operator_runs_one_listed_kind_of_lane_id_and_nothing_else() {
        // The one data catalog write; Foundation decides who may, per lane.
        assert!(data_catalog_allowed(
            &Method::POST,
            "lanes/admin_boundary_release/run-now"
        ));
        for path in [
            "lanes/Admin/run-now",
            "lanes/../run-now",
            "lanes/admin-boundary/run-now",
            "lanes//run-now",
            "lanes/1lane/run-now",
            "lanes/admin_boundary_release/run-now/x",
            "lanes/admin_boundary_release",
        ] {
            assert!(!data_catalog_allowed(&Method::POST, path), "{path}");
        }
        assert!(
            !data_catalog_allowed(&Method::GET, "lanes/admin_boundary_release/run-now"),
            "only the write is listed"
        );
    }

    #[test]
    fn staff_review_a_listing_and_sell_an_owners_and_nothing_else() {
        let case = format!("staff/cases/listing/{ID}");
        for (method, path) in [
            (Method::GET, "staff/listings"),
            (Method::GET, "staff/reports"),
            (Method::GET, &case),
            (Method::POST, &case),
            (Method::GET, &format!("places/{ID}/building-sites")),
            (Method::POST, &format!("staff/listings/{ID}/entrust")),
            (Method::POST, &format!("staff/listings/{ID}/release")),
            (Method::GET, "regions:lookup"),
        ] {
            assert!(listing_allowed(&method, path), "{method} {path}");
        }
        for (method, path) in [
            (Method::GET, format!("places/{ID}")),
            (Method::POST, "staff/cases/listing/x".to_owned()),
            (Method::POST, format!("listings/{ID}/reports")),
            (Method::POST, format!("listings/{ID}/submit")),
            (Method::PUT, format!("listings/{ID}")),
            (Method::GET, "listings".to_owned()),
        ] {
            assert!(!listing_allowed(&method, &path), "{method} {path}");
        }
        assert!(
            !allowed(&Method::GET, "staff/listings"),
            "the catalog list does not open listing paths"
        );
    }

    #[test]
    fn the_data_catalog_reads_are_read_only() {
        assert!(data_catalog_allowed(&Method::GET, "entity"));
        assert!(data_catalog_allowed(&Method::GET, "lanes"));
        assert!(!data_catalog_allowed(&Method::POST, "entity"), "read-only");
        assert!(
            !data_catalog_allowed(&Method::POST, "lanes"),
            "reading the lanes never starts one"
        );
        assert!(
            !data_catalog_allowed(&Method::GET, "scheduled-jobs"),
            "the host's scheduled jobs are retired"
        );
        assert!(
            !data_catalog_allowed(&Method::GET, "graphql"),
            "no pass-through"
        );
        assert!(
            !allowed(&Method::GET, "entity"),
            "the catalog list does not open data catalog paths"
        );
    }

    /// DW-2: the cut-over tab called a route this list did not hold, and the relay answered 404.
    #[test]
    fn staff_read_versions_and_write_drafts() {
        assert!(member_allowed(&Method::GET, "terms/versions"));
        assert!(member_allowed(&Method::GET, "staff/terms"));
        assert!(member_allowed(&Method::POST, "staff/terms"));
        let draft = "staff/terms/01937c00-0000-7000-8000-000000000001";
        assert!(member_allowed(&Method::POST, &format!("{draft}/revisions")));
        assert!(member_allowed(&Method::POST, &format!("{draft}/decision")));
        assert!(
            !member_allowed(&Method::POST, "terms/versions"),
            "versions are published only by approving a draft"
        );
        assert!(
            !member_allowed(&Method::POST, "staff/terms/not-a-uuid/decision"),
            "a draft is named by its id"
        );
        assert!(
            !member_allowed(&Method::GET, "me"),
            "a member's own routes are not the console's"
        );
        let member = "00000000-0000-5000-8000-000000000001";
        assert!(member_allowed(
            &Method::POST,
            &format!("staff/members/{member}/memberships/{member}/end")
        ));
        assert!(!member_allowed(
            &Method::GET,
            &format!("staff/members/{member}/suspension")
        ));
        assert!(member_allowed(&Method::GET, "staff/claims"));
        assert!(member_allowed(
            &Method::POST,
            &format!("staff/claims/{member}/ask-representatives")
        ));
        assert!(!member_allowed(&Method::POST, "staff/claims"));
        assert!(member_allowed(
            &Method::GET,
            &format!("staff/listings/{member}/ownership")
        ));
        assert!(!member_allowed(
            &Method::GET,
            "staff/listings/not-an-id/ownership"
        ));
        assert!(member_allowed(&Method::GET, "staff/documents"));
        assert!(member_allowed(
            &Method::GET,
            &format!("staff/documents/{member}")
        ));
        assert!(!member_allowed(&Method::GET, "staff/documents/not-an-id"));
        assert!(member_allowed(
            &Method::POST,
            &format!("staff/documents/{member}/mask")
        ));
        assert!(!member_allowed(&Method::POST, "staff/documents/a/mask"));
        assert!(member_allowed(&Method::GET, "staff/inquiries/abc123"));
        assert!(!member_allowed(&Method::GET, "staff/inquiries/a%2Fb"));
        assert!(!member_allowed(&Method::POST, "staff/inquiries/abc123"));
        assert!(member_allowed(&Method::GET, "staff/deal-requests"));
        assert!(!member_allowed(&Method::POST, "staff/deal-requests"));
        assert!(member_allowed(
            &Method::GET,
            "staff/deal-requests/assignees"
        ));
        assert!(member_allowed(
            &Method::POST,
            "staff/deal-assignees/123/release"
        ));
        assert!(!member_allowed(
            &Method::POST,
            "staff/deal-assignees/../release"
        ));
        let deal = format!("staff/deal-requests/{member}");
        for (method, rest) in [
            (Method::GET, ""),
            (Method::GET, "/listings"),
            (Method::POST, "/contact"),
            (Method::POST, "/sends"),
            (Method::POST, "/steps"),
            (Method::POST, "/seller-contact"),
            (Method::POST, "/seller-conversation"),
        ] {
            assert!(member_allowed(&method, &format!("{deal}{rest}")), "{rest}");
        }
        assert!(
            !member_allowed(&Method::GET, &format!("{deal}/contact")),
            "a contact is opened, never fetched ahead"
        );
        assert!(
            !member_allowed(&Method::POST, "staff/members/not-a-uuid/memberships"),
            "a staff route takes a member id alone"
        );
    }

    #[test]
    fn staff_answer_in_a_conversation() {
        let talk = "staff/conversations/00000000-0000-5000-8000-000000000001";
        assert!(member_allowed(&Method::GET, "staff/conversations"));
        assert!(member_allowed(&Method::GET, talk));
        assert!(member_allowed(&Method::GET, &format!("{talk}/messages")));
        assert!(member_allowed(
            &Method::GET,
            &format!("{talk}/messages/search")
        ));
        assert!(member_allowed(&Method::GET, "staff/saved-replies"));
        assert!(member_allowed(&Method::PUT, "staff/saved-replies"));
        assert!(!member_allowed(&Method::PUT, &format!("{talk}/messages")));
        for rest in [
            "messages",
            "read",
            "visits",
            "visits/3/agree",
            "visits/3/cancel",
        ] {
            assert!(
                member_allowed(&Method::POST, &format!("{talk}/{rest}")),
                "{rest}"
            );
        }
        assert!(!member_allowed(&Method::POST, &format!("{talk}/close")));
        assert!(member_allowed(
            &Method::DELETE,
            &format!("{talk}/messages/12")
        ));
        for rest in ["", "/messages", "/messages/", "/messages/x"] {
            assert!(
                !member_allowed(&Method::DELETE, &format!("{talk}{rest}")),
                "{rest}"
            );
        }
    }

    #[test]
    fn an_administrator_reads_and_changes_staff_accounts_and_nothing_else() {
        assert!(identity_allowed(&Method::POST, "policy/decisions"));
        assert!(identity_allowed(&Method::GET, "staff-names"));
        assert!(identity_allowed(&Method::GET, "staff-accounts"));
        assert!(identity_allowed(&Method::POST, "staff-accounts"));
        // The number the identity API gives a new account is longer than the login server's own.
        for path in [
            "staff-accounts/123/roles",
            "staff-accounts/8123456789012345678901234567/name",
        ] {
            assert!(identity_allowed(&Method::PUT, path), "{path}");
        }
        for action in ["deactivate", "password-link"] {
            assert!(identity_allowed(
                &Method::POST,
                &format!("staff-accounts/123/{action}")
            ));
        }
        for path in [
            "staff-accounts/123/password",
            "staff-accounts/../deactivate",
            "staff-accounts/a1/deactivate",
            "staff-accounts//deactivate",
            "staff/00000000-0000-5000-8000-000000000001/roles",
            "staff/sessions/revoke",
        ] {
            assert!(!identity_allowed(&Method::POST, path), "{path}");
        }
        assert!(
            !identity_allowed(&Method::DELETE, "staff-accounts/123"),
            "an account is turned off, never deleted"
        );
    }

    /// `web/src/api/relayed-routes.json` is every route the web client calls (its own test keeps
    /// it equal to the client); each must be relayed.
    #[test]
    fn every_route_the_web_client_calls_is_relayed() -> Result<(), Box<dyn std::error::Error>> {
        // `cargo test` runs a crate's tests from that crate's directory.
        let text = std::fs::read_to_string("../web/src/api/relayed-routes.json")?;
        let listed: serde_json::Value = serde_json::from_str(&text)?;
        let routes = listed["routes"].as_array().ok_or("no routes array")?;
        assert!(!routes.is_empty());
        for route in routes {
            let method: Method = route["method"].as_str().ok_or("no method")?.parse()?;
            let path = route["path"].as_str().ok_or("no path")?;
            let relayed = match route["api"].as_str() {
                Some("foundation") => allowed(&method, path),
                Some("data-catalog") => data_catalog_allowed(&method, path),
                Some("listing") => listing_allowed(&method, path),
                Some("member") => member_allowed(&method, path),
                Some("identity") => identity_allowed(&method, path),
                other => return Err(format!("unknown relay {other:?}").into()),
            };
            assert!(
                relayed,
                "the web calls {method} {path}, which the relay refuses"
            );
        }
        Ok(())
    }

    #[test]
    fn the_audit_chain_is_read_and_exported_never_written() {
        assert!(data_catalog_allowed(&Method::GET, "audit/events"));
        assert!(data_catalog_allowed(&Method::GET, "audit/events/export"));
        assert!(data_catalog_allowed(&Method::GET, "audit/import-status"));
        for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
            assert!(
                !data_catalog_allowed(&method, "audit/events"),
                "{method} audit/events: the chain is written by the actions it records"
            );
        }
        assert!(!data_catalog_allowed(&Method::GET, "audit"));
        assert!(!data_catalog_allowed(&Method::GET, "audit/events/1"));
    }
}

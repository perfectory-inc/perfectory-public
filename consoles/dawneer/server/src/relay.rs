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
    /// The id Amazon SES gives a mail it receives: letters, digits and hyphens.
    MailId,
    /// A UUID and one of these custom methods after a colon (`<id>:publish`, AIP-136).
    UuidAction(&'static [&'static str]),
}

use Segment::{LaneId, Literal, MailId, OneOf, Uuid, UuidAction};

/// The relayed Foundation routes: the steward API and read-only status views.
const ROUTES: &[(Method, &[Segment])] = &[
    // What the pipeline last collected, loaded and delivered, as Foundation checks it live (the
    // graph's runtime overlay). Read-only.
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
    (Method::GET, &[Literal("search")]),
    (Method::GET, &[Literal("entity")]),
    // The AWS lanes the job list declares; their runs are Dagster's own screen.
    (Method::GET, &[Literal("lanes")]),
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
/// relayed to `<listing>/v1/<path>`: the queue, one listing, and the two transitions a reviewer makes. The listing
/// API checks the reviewer's role; this list only narrows what a signed-in browser can ask for.
const LISTING_ROUTES: &[(Method, &[Segment])] = &[
    (Method::GET, &[Literal("review"), Literal("listings")]),
    (Method::GET, &[Literal("review"), Literal("listings"), Uuid]),
    (
        Method::POST,
        &[Literal("listings"), UuidAction(&["publish", "reject"])],
    ),
    // Members' reports of listings: the waiting queue, one report with its listing, and its one decision.
    (Method::GET, &[Literal("review"), Literal("reports")]),
    (Method::GET, &[Literal("review"), Literal("reports"), Uuid]),
    (
        Method::POST,
        &[
            Literal("review"),
            Literal("reports"),
            UuidAction(&["decide"]),
        ],
    ),
    // The public record of a parcel a listing leaves out: its number and area.
    (
        Method::GET,
        &[Literal("places"), Uuid, Literal("building-sites")],
    ),
];

/// The member service's terms: the browser asks `/api/member/<path>` and only these are relayed to
/// `<api edge>/v1/<path>`: the published versions, and the drafts staff write and another staff member
/// approves; and a member staff put in a brokerage office, or take out, on the documents they checked (their
/// registration certificates among them); and customers' mail to the inquiry address, read alone. The member
/// API checks the staff roles and the two-person rule; this list only narrows what a signed-in browser can ask for.
const MEMBER_ROUTES: &[(Method, &[Segment])] = &[
    (
        Method::GET,
        &[Literal("consents"), Literal("terms"), Literal("versions")],
    ),
    (
        Method::GET,
        &[Literal("consents"), Literal("terms"), Literal("drafts")],
    ),
    (
        Method::POST,
        &[Literal("consents"), Literal("terms"), Literal("drafts")],
    ),
    (
        Method::POST,
        &[
            Literal("consents"),
            Literal("terms"),
            Literal("drafts"),
            Uuid,
            OneOf(&["revisions", "decision"]),
        ],
    ),
    (
        Method::POST,
        &[Literal("staff"), Literal("members"), Literal("lookup")],
    ),
    (
        Method::GET,
        &[
            Literal("staff"),
            Literal("members"),
            Uuid,
            Literal("brokerages"),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("members"),
            Uuid,
            Literal("brokerages"),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("members"),
            Uuid,
            Literal("brokerages"),
            Uuid,
            Literal("remove"),
        ],
    ),
    (
        Method::GET,
        &[
            Literal("staff"),
            Literal("members"),
            Uuid,
            OneOf(&["businesses", "business-certificates", "business-documents"]),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("members"),
            Uuid,
            Literal("businesses"),
        ],
    ),
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("members"),
            Uuid,
            Literal("businesses"),
            Uuid,
            Literal("remove"),
        ],
    ),
    (
        Method::GET,
        &[Literal("staff"), Literal("business-requests")],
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
    (
        Method::POST,
        &[
            Literal("staff"),
            Literal("business-requests"),
            Uuid,
            Literal("decision"),
        ],
    ),
    // The papers whose resident registration numbers staff paint over themselves (owner 2026-12-23).
    // Members' uploaded documents: the list, and one opened.
    (Method::GET, &[Literal("staff"), Literal("documents")]),
    (Method::GET, &[Literal("staff"), Literal("documents"), Uuid]),
    (
        Method::POST,
        &[Literal("staff"), Literal("papers"), Uuid, Literal("mask")],
    ),
    // Customers' mail to the inquiry address: a page of the list, and one mail as text.
    (Method::GET, &[Literal("staff"), Literal("inquiries")]),
    (
        Method::GET,
        &[Literal("staff"), Literal("inquiries"), MailId],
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
                    LaneId => is_lane_id(part),
                    MailId => is_mail_id(part),
                    UuidAction(actions) => part
                        .split_once(':')
                        .is_some_and(|(id, action)| is_uuid(id) && actions.contains(&action)),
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
            "the operations status reads its live runtime overlay"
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
    fn a_reviewer_reads_the_queue_and_publishes_or_rejects_nothing_else() {
        assert!(listing_allowed(&Method::GET, "review/listings"));
        assert!(listing_allowed(
            &Method::GET,
            &format!("review/listings/{ID}")
        ));
        assert!(listing_allowed(
            &Method::POST,
            &format!("listings/{ID}:publish")
        ));
        assert!(listing_allowed(
            &Method::POST,
            &format!("listings/{ID}:reject")
        ));
        assert!(listing_allowed(&Method::GET, "review/reports"));
        assert!(listing_allowed(
            &Method::GET,
            &format!("review/reports/{ID}")
        ));
        assert!(listing_allowed(
            &Method::POST,
            &format!("review/reports/{ID}:decide")
        ));
        assert!(listing_allowed(
            &Method::GET,
            &format!("places/{ID}/building-sites")
        ));
        assert!(!listing_allowed(&Method::GET, &format!("places/{ID}")));
        assert!(
            !listing_allowed(&Method::POST, &format!("listings/{ID}/reports")),
            "reporting is a member's"
        );
        assert!(
            !listing_allowed(&Method::POST, &format!("listings/{ID}:submit")),
            "submitting is the owner's"
        );
        assert!(
            !listing_allowed(&Method::POST, "listings/x:publish"),
            "an id is a UUID"
        );
        assert!(
            !listing_allowed(&Method::PUT, &format!("listings/{ID}")),
            "staff do not edit a listing"
        );
        assert!(
            !listing_allowed(&Method::GET, "listings"),
            "the public list is not the console's"
        );
        assert!(
            !allowed(&Method::GET, "review/listings"),
            "the catalog list does not open listing paths"
        );
    }

    #[test]
    fn the_data_catalog_reads_are_read_only() {
        assert!(data_catalog_allowed(&Method::GET, "search"));
        assert!(data_catalog_allowed(&Method::GET, "entity"));
        assert!(data_catalog_allowed(&Method::GET, "lanes"));
        assert!(!data_catalog_allowed(&Method::POST, "search"), "read-only");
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
            !allowed(&Method::GET, "search"),
            "the catalog list does not open data catalog paths"
        );
    }

    /// DW-2: the cut-over tab called a route this list did not hold, and the relay answered 404.
    #[test]
    fn staff_read_versions_and_write_drafts() {
        assert!(member_allowed(&Method::GET, "consents/terms/versions"));
        assert!(member_allowed(&Method::GET, "consents/terms/drafts"));
        assert!(member_allowed(&Method::POST, "consents/terms/drafts"));
        let draft = "consents/terms/drafts/01937c00-0000-7000-8000-000000000001";
        assert!(member_allowed(&Method::POST, &format!("{draft}/revisions")));
        assert!(member_allowed(&Method::POST, &format!("{draft}/decision")));
        assert!(
            !member_allowed(&Method::POST, "consents/terms/versions"),
            "versions are published only by approving a draft"
        );
        assert!(
            !member_allowed(&Method::POST, "consents/terms/drafts/not-a-uuid/decision"),
            "a draft is named by its id"
        );
        assert!(
            !member_allowed(&Method::GET, "members/me"),
            "a member's own routes are not the console's"
        );
        let member = "00000000-0000-5000-8000-000000000001";
        assert!(member_allowed(
            &Method::POST,
            &format!("staff/members/{member}/brokerages/{member}/remove")
        ));
        assert!(member_allowed(
            &Method::POST,
            &format!("staff/members/{member}/businesses/{member}/remove")
        ));
        assert!(member_allowed(&Method::GET, "staff/business-requests"));
        assert!(member_allowed(
            &Method::GET,
            &format!("staff/members/{member}/business-certificates")
        ));
        assert!(member_allowed(
            &Method::GET,
            &format!("staff/members/{member}/business-documents")
        ));
        assert!(member_allowed(
            &Method::GET,
            &format!("staff/listings/{member}/ownership")
        ));
        assert!(!member_allowed(
            &Method::GET,
            "staff/listings/not-an-id/ownership"
        ));
        assert!(member_allowed(
            &Method::POST,
            &format!("staff/business-requests/{member}/decision")
        ));
        assert!(member_allowed(&Method::GET, "staff/documents"));
        assert!(member_allowed(
            &Method::GET,
            &format!("staff/documents/{member}")
        ));
        assert!(!member_allowed(&Method::GET, "staff/documents/not-an-id"));
        assert!(member_allowed(
            &Method::POST,
            &format!("staff/papers/{member}/mask")
        ));
        assert!(!member_allowed(&Method::POST, "staff/papers/a/mask"));
        assert!(member_allowed(&Method::GET, "staff/inquiries/abc123"));
        assert!(!member_allowed(&Method::GET, "staff/inquiries/a%2Fb"));
        assert!(!member_allowed(&Method::POST, "staff/inquiries/abc123"));
        assert!(
            !member_allowed(&Method::POST, "staff/members/not-a-uuid/brokerages"),
            "a staff route takes a member id alone"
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

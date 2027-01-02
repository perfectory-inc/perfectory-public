//! Whether a step may be taken: whose it is, whether the listing has it, and whether the listing may be out.
//!
//! Nothing here reads a store or knows HTTP. The same facts and the same rules answer the reviewer's screen and the
//! decision made on it.

use chrono::{DateTime, Utc};

use super::state::{next, ClosedReason, Publication, Revision, Step, Way};

/// Who takes a step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum By {
    /// One who holds the listing: its owner, a member of its office or a representative of its business.
    Lister,
    /// A reviewer.
    Reviewer,
    /// The platform brokerage's agent, who has the owner's contract.
    Agent,
    /// Our own program.
    Program,
}

/// What must be known of a listing's lister before it goes out. The lister's, whoever takes the step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Facts {
    /// Whether its office or business is open: trading, with a member who may act and take charge of a listing.
    pub organization_open: bool,
    /// Whether its owner is suspended.
    pub lister_suspended: bool,
    /// Until when a decision keeps its owner, office or business from listing, when one does.
    pub restricted_until: Option<DateTime<Utc>>,
}

/// Why a step is not taken.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// It is not the caller's to take.
    NotTheirs,
    /// A report's decision took the listing down.
    TakenDown,
    /// The listing has no such step now.
    NoSuchStep(Publication, Revision),
    /// The listing's office or business is not open, or has no one now who may take charge of a listing.
    OrganizationNotOpen,
    /// The listing's owner is suspended.
    ListerSuspended,
    /// The listing's owner, office or business may not list until then.
    Restricted(DateTime<Utc>),
}

/// Whether a listing with these facts may be out. Every way out asks this.
///
/// # Errors
/// Why it may not.
pub const fn may_be_public(facts: &Facts) -> Result<(), Refusal> {
    if !facts.organization_open {
        return Err(Refusal::OrganizationNotOpen);
    }
    if facts.lister_suspended {
        return Err(Refusal::ListerSuspended);
    }
    match facts.restricted_until {
        Some(until) => Err(Refusal::Restricted(until)),
        None => Ok(()),
    }
}

/// Where `step` takes the listing when `by` takes it.
///
/// # Errors
/// Why it is not taken.
pub fn step(
    (publication, revision): (Publication, Revision),
    way: Way,
    by: By,
    step: Step,
    facts: &Facts,
) -> Result<(Publication, Revision), Refusal> {
    if !theirs(by, step) {
        return Err(Refusal::NotTheirs);
    }
    if publication == Publication::Closed(ClosedReason::Reported)
        && !matches!(step, Step::Restore(..))
    {
        return Err(Refusal::TakenDown);
    }
    let to =
        next(publication, revision, way, step).ok_or(Refusal::NoSuchStep(publication, revision))?;
    let goes_out = match step {
        Step::Submit | Step::Publish | Step::Approve | Step::Entrust => true,
        // What is written is out at once, or waits for its review.
        Step::Edit { .. } => {
            publication == Publication::Published
                && matches!(to.1, Revision::None | Revision::InReview)
        }
        Step::Reject
        | Step::Withdraw
        | Step::Discard
        | Step::Close(_)
        | Step::TakeDown
        | Step::Erase
        | Step::WindUp
        | Step::Release { .. }
        // It was out already; whether its organization is open is read each time.
        | Step::Restore(..) => false,
    };
    if goes_out {
        may_be_public(facts)?;
    }
    Ok(to)
}

const fn theirs(by: By, step: Step) -> bool {
    match step {
        Step::Edit { .. } | Step::Submit | Step::Publish | Step::Withdraw | Step::Discard => {
            matches!(by, By::Lister)
        }
        Step::Approve | Step::Reject | Step::TakeDown | Step::Restore(..) => {
            matches!(by, By::Reviewer)
        }
        Step::Close(_) => matches!(by, By::Lister | By::Reviewer),
        Step::Erase | Step::WindUp => matches!(by, By::Program),
        Step::Entrust => matches!(by, By::Agent),
        Step::Release { .. } => matches!(by, By::Agent | By::Program),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use chrono::{DateTime, Utc};

    use super::{may_be_public, By, Facts, Refusal};
    use crate::listing::state::{next, ClosedReason, Ending, Publication, Revision, Step, Way};

    const OPEN: Facts = Facts {
        organization_open: true,
        lister_suspended: false,
        restricted_until: None,
    };
    const STEPS: [Step; 17] = [
        Step::Edit {
            reviewed_fields: false,
        },
        Step::Edit {
            reviewed_fields: true,
        },
        Step::Submit,
        Step::Publish,
        Step::Approve,
        Step::Reject,
        Step::Withdraw,
        Step::Discard,
        Step::Close(Ending::Sold),
        Step::Close(Ending::Withdrawn),
        Step::TakeDown,
        Step::Erase,
        Step::WindUp,
        Step::Entrust,
        Step::Release {
            reviewed_fields: false,
        },
        Step::Release {
            reviewed_fields: true,
        },
        Step::Restore(Publication::Published, Revision::None),
    ];
    const PUBLICATIONS: [Publication; 4] = [
        Publication::Unpublished,
        Publication::Published,
        Publication::Closed(ClosedReason::Withdrawn),
        Publication::Closed(ClosedReason::Reported),
    ];
    const REVISIONS: [Revision; 4] = [
        Revision::None,
        Revision::Draft,
        Revision::InReview,
        Revision::Rejected,
    ];

    const fn kept_in() -> [Facts; 3] {
        [
            Facts {
                organization_open: false,
                ..OPEN
            },
            Facts {
                lister_suspended: true,
                ..OPEN
            },
            Facts {
                restricted_until: Some(DateTime::<Utc>::MAX_UTC),
                ..OPEN
            },
        ]
    }

    /// The one who takes `step`, of any who may.
    const fn taker(step: Step) -> By {
        match step {
            Step::Approve | Step::Reject | Step::TakeDown | Step::Restore(..) => By::Reviewer,
            Step::Erase | Step::WindUp => By::Program,
            Step::Entrust | Step::Release { .. } => By::Agent,
            _ => By::Lister,
        }
    }

    #[test]
    fn nothing_new_is_out_while_the_lister_may_not_list() {
        for facts in kept_in() {
            let refused = may_be_public(&facts).expect_err("kept in");
            for publication in PUBLICATIONS {
                for revision in REVISIONS {
                    for way in [Way::Direct, Way::Brokered] {
                        for step in STEPS {
                            let from = (publication, revision);
                            let open = super::step(from, way, taker(step), step, &OPEN);
                            let kept = super::step(from, way, taker(step), step, &facts);
                            let Ok(to) = open else {
                                assert_eq!(kept, open);
                                continue;
                            };
                            let out = to == (Publication::Published, Revision::None)
                                && step != Step::Discard;
                            let to_review = to.1 == Revision::InReview;
                            // One given back or brought back was out already, or waits for its review.
                            let asked = match step {
                                Step::Entrust => true,
                                Step::Release { .. } | Step::Restore(..) => false,
                                _ => out || to_review,
                            };
                            let expected = if asked { Err(refused) } else { open };
                            assert_eq!(kept, expected, "{step:?} of {from:?} {way:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_listing_is_ended_whatever_its_listers_standing() {
        for facts in kept_in() {
            for step in [
                Step::Close(Ending::Sold),
                Step::Close(Ending::Withdrawn),
                Step::TakeDown,
                Step::Erase,
                Step::WindUp,
            ] {
                let from = (Publication::Published, Revision::InReview);
                assert!(super::step(from, Way::Direct, taker(step), step, &facts).is_ok());
            }
        }
    }

    #[test]
    fn a_listing_a_report_took_down_says_so_whatever_is_asked_but_to_bring_it_back() {
        let from = (Publication::Closed(ClosedReason::Reported), Revision::None);
        for step in STEPS {
            let expected = match step {
                Step::Restore(before, changed) => Ok((before, changed)),
                _ => Err(Refusal::TakenDown),
            };
            assert_eq!(
                super::step(from, Way::Brokered, taker(step), step, &OPEN),
                expected
            );
        }
    }

    #[test]
    fn a_lister_approves_nothing_and_a_reviewer_writes_nothing() {
        let review = (Publication::Unpublished, Revision::InReview);
        for step in [
            Step::Approve,
            Step::Reject,
            Step::TakeDown,
            Step::Restore(Publication::Published, Revision::None),
            Step::Erase,
            Step::WindUp,
            Step::Entrust,
            Step::Release {
                reviewed_fields: false,
            },
        ] {
            assert_eq!(
                super::step(review, Way::Direct, By::Lister, step, &OPEN),
                Err(Refusal::NotTheirs)
            );
        }
        for step in STEPS {
            let theirs = matches!(
                step,
                Step::Approve | Step::Reject | Step::TakeDown | Step::Close(_) | Step::Restore(..)
            );
            let answer = super::step(review, Way::Direct, By::Reviewer, step, &OPEN);
            assert_eq!(answer != Err(Refusal::NotTheirs), theirs, "{step:?}");
        }
    }

    #[test]
    fn a_step_the_listing_does_not_have_names_the_state_it_is_in() {
        let from = (Publication::Published, Revision::None);
        assert_eq!(next(from.0, from.1, Way::Direct, Step::Approve), None);
        assert_eq!(
            super::step(from, Way::Direct, By::Reviewer, Step::Approve, &OPEN),
            Err(Refusal::NoSuchStep(from.0, from.1))
        );
    }
}

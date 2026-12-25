//! What a listing is: what the public is shown of it, and what is being changed.
//!
//! The two are apart, so a change that waits for its review leaves what is published published. [`next`] is every step
//! there is; who may take one, and what must hold before a listing goes out, is [`super::rules`].

use serde::Serialize;
use utoipa::ToSchema;

/// What the public is shown of a listing.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Publication {
    /// It has never been out, or waits for the review it needs to be its owner's again.
    Unpublished,
    /// Its published version is out, while its organization is open.
    Published,
    /// It is over, and why.
    Closed(ClosedReason),
}

/// 매물이 밖에 나와 있나.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = Publication)]
pub enum PublicationWord {
    /// 나온 적이 없다.
    Unpublished,
    /// 공개되었다.
    Published,
    /// 끝났다.
    Closed,
}

impl Publication {
    /// Its word, the reason left out.
    #[must_use]
    pub const fn word(self) -> PublicationWord {
        match self {
            Self::Unpublished => PublicationWord::Unpublished,
            Self::Published => PublicationWord::Published,
            Self::Closed(_) => PublicationWord::Closed,
        }
    }

    /// Why it is over, when it is.
    #[must_use]
    pub const fn closed_reason(self) -> Option<ClosedReason> {
        match self {
            Self::Closed(reason) => Some(reason),
            Self::Unpublished | Self::Published => None,
        }
    }

    /// What `word` and `closed_reason` say together, none when they say no such thing.
    #[must_use]
    pub const fn of(word: PublicationWord, closed_reason: Option<ClosedReason>) -> Option<Self> {
        match (word, closed_reason) {
            (PublicationWord::Unpublished, None) => Some(Self::Unpublished),
            (PublicationWord::Published, None) => Some(Self::Published),
            (PublicationWord::Closed, Some(reason)) => Some(Self::Closed(reason)),
            _ => None,
        }
    }
}

/// 매물이 끝난 까닭.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum ClosedReason {
    /// Its lister sold or let it.
    Sold,
    /// Its lister, or a reviewer, took it back.
    Withdrawn,
    /// A report's decision took it down. Only staff bring it back.
    Reported,
    /// Its owner left, and it was of no office or business.
    MemberLeft,
    /// Its office or business closed for good, or no one was left in it.
    OrganizationClosed,
    /// It was given up before it was ever out.
    Discarded,
}

/// 공개된 것 옆에서 고치는 중인 것.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Revision {
    /// Nothing.
    None,
    /// Its lister is changing it.
    Draft,
    /// The change waits for a reviewer.
    InReview,
    /// A reviewer sent the change back.
    Rejected,
}

/// Who sells it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Way {
    /// The business that owns it: it goes out by a reviewer's approval.
    Direct,
    /// An office, which answers for what it lists by law: it goes out at once.
    Brokered,
}

/// How its lister ends a listing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ending {
    /// It was sold or let.
    Sold,
    /// It is offered no more.
    Withdrawn,
}

/// What is done to a listing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// Its fields are written again.
    Edit {
        /// Whether one of them is a field a review checks: where the property is.
        reviewed_fields: bool,
    },
    /// The change is given to a reviewer.
    Submit,
    /// The change goes out without a review.
    Publish,
    /// A reviewer lets the change out.
    Approve,
    /// A reviewer sends the change back.
    Reject,
    /// The change is taken back from the reviewer.
    Withdraw,
    /// The change is given up.
    Discard,
    /// The listing ends.
    Close(Ending),
    /// A report's decision ends it for good.
    TakeDown,
    /// Its owner's leaving ends it.
    Erase,
    /// Its office's or business's closing for good ends it.
    WindUp,
    /// Its owner has the platform's brokerage sell it, under a contract its agent wrote down.
    Entrust,
    /// The brokerage gives it back to its owner.
    Release {
        /// Whether where the property is changed since the owner's last version: a review checks it before it is theirs
        /// to show.
        reviewed_fields: bool,
    },
    /// Staff take back that they took it down: it is again what it was before, which its versions say.
    Restore(Publication, Revision),
}

/// Where `step` takes a listing sold by `way`, or `None` when there is no such step from here.
#[must_use]
pub const fn next(
    publication: Publication,
    revision: Revision,
    way: Way,
    step: Step,
) -> Option<(Publication, Revision)> {
    use ClosedReason::{Discarded, MemberLeft, OrganizationClosed, Reported, Sold};
    use Publication::{Closed, Published, Unpublished};
    use Revision::{Draft, InReview, Rejected};

    if matches!(publication, Closed(Reported)) && !matches!(step, Step::Restore(..)) {
        return None;
    }
    Some(match (step, publication, revision) {
        (Step::Edit { .. }, _, Draft | Rejected)
        | (Step::Edit { .. }, Closed(_), Revision::None)
        | (Step::Withdraw, _, InReview) => (publication, Draft),
        (Step::Edit { reviewed_fields }, Published, Revision::None) => match way {
            Way::Direct if reviewed_fields => (Published, InReview),
            Way::Direct | Way::Brokered => (Published, Revision::None),
        },

        (Step::Submit, _, Draft) if matches!(way, Way::Direct) => (publication, InReview),
        (Step::Publish, _, Draft) if matches!(way, Way::Brokered) => (Published, Revision::None),
        // An owner's passes to the brokerage with nothing being changed.
        (Step::Approve, _, InReview) | (Step::Entrust, Published, Revision::None) => {
            (Published, Revision::None)
        }
        (Step::Reject, _, InReview) => (publication, Rejected),

        (Step::Discard, Unpublished, Draft | Rejected) => (Closed(Discarded), Revision::None),
        (Step::Discard, _, Draft | Rejected)
        | (Step::Erase | Step::WindUp, Closed(_), Draft | InReview | Rejected) => {
            (publication, Revision::None)
        }

        // Whatever is being changed ends with it: approved afterwards, it would bring the listing back.
        (Step::Close(Ending::Sold), Published, _) => (Closed(Sold), Revision::None),
        (Step::Close(Ending::Withdrawn), Published, _) => {
            (Closed(ClosedReason::Withdrawn), Revision::None)
        }
        // One its lister closed before the decision too, or they would publish it again.
        (Step::TakeDown, Published | Closed(_), _) => (Closed(Reported), Revision::None),
        (Step::Erase, Unpublished | Published, _) => (Closed(MemberLeft), Revision::None),
        (Step::WindUp, Unpublished | Published, _) => (Closed(OrganizationClosed), Revision::None),

        // The brokerage's own, or one whose contract is written again, stays as it is.
        (Step::Entrust, Published, _) if matches!(way, Way::Brokered) => (Published, revision),
        // What the brokerage was still changing is given up: the owner has what was out.
        (Step::Release { reviewed_fields }, Published, _) if matches!(way, Way::Brokered) => {
            if reviewed_fields {
                (Unpublished, InReview)
            } else {
                (Published, Revision::None)
            }
        }
        // One it took off the market goes back so: its owner puts it out again, through a review.
        (Step::Release { .. }, Closed(ClosedReason::Withdrawn), _)
            if matches!(way, Way::Brokered) =>
        {
            (publication, Revision::None)
        }
        (Step::Restore(before, changed), Closed(ClosedReason::Withdrawn | Reported), _) => {
            (before, changed)
        }

        _ => return None,
    })
}

/// A listing's state with the versions it names: a version is the public's, or the lister's and the reviewer's, because
/// it is named here and not because it is the newest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct State {
    /// What the public is shown.
    pub publication: Publication,
    /// What is being changed.
    pub revision: Revision,
    /// The version the public is shown, of a published listing.
    pub published_version: Option<i32>,
    /// The version being changed, while one is.
    pub revision_version: Option<i32>,
}

impl State {
    /// A listing just made: its first version is a draft.
    pub const MADE: Self = Self {
        publication: Publication::Unpublished,
        revision: Revision::Draft,
        published_version: None,
        revision_version: Some(1),
    };

    /// The state after a step appended `version` and led to `publication` and `revision`.
    #[must_use]
    pub const fn after(self, version: i32, publication: Publication, revision: Revision) -> Self {
        let changing = !matches!(revision, Revision::None);
        Self {
            publication,
            revision,
            published_version: match publication {
                Publication::Published if changing => self.published_version,
                Publication::Published => Some(version),
                Publication::Unpublished | Publication::Closed(_) => None,
            },
            revision_version: if changing { Some(version) } else { None },
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use std::collections::BTreeSet;

    use super::{ClosedReason, Ending, Publication, Revision, State, Step, Way};

    const STEPS: [(&str, Step); 17] = [
        (
            "edit",
            Step::Edit {
                reviewed_fields: false,
            },
        ),
        (
            "edit where",
            Step::Edit {
                reviewed_fields: true,
            },
        ),
        ("submit", Step::Submit),
        ("publish", Step::Publish),
        ("approve", Step::Approve),
        ("reject", Step::Reject),
        ("withdraw", Step::Withdraw),
        ("discard", Step::Discard),
        ("sold", Step::Close(Ending::Sold)),
        ("close", Step::Close(Ending::Withdrawn)),
        ("take down", Step::TakeDown),
        ("erase", Step::Erase),
        ("wind up", Step::WindUp),
        ("entrust", Step::Entrust),
        (
            "release",
            Step::Release {
                reviewed_fields: false,
            },
        ),
        (
            "release where",
            Step::Release {
                reviewed_fields: true,
            },
        ),
        (
            "restore",
            Step::Restore(Publication::Published, Revision::None),
        ),
    ];

    /// Every step of every state, the rest being none. `direct` and `brokered` are the steps of one way alone.
    const TABLE: &str = "
        unpublished draft    | edit, edit where -> unpublished draft
        unpublished draft    | direct submit    -> unpublished in_review
        unpublished draft    | brokered publish -> published none
        unpublished draft    | discard          -> discarded none
        unpublished draft    | erase            -> member_left none
        unpublished draft    | wind up          -> organization_closed none

        unpublished in_review | approve  -> published none
        unpublished in_review | reject   -> unpublished rejected
        unpublished in_review | withdraw -> unpublished draft
        unpublished in_review | erase    -> member_left none
        unpublished in_review | wind up  -> organization_closed none

        unpublished rejected | edit, edit where -> unpublished draft
        unpublished rejected | discard          -> discarded none
        unpublished rejected | erase            -> member_left none
        unpublished rejected | wind up          -> organization_closed none

        published none | edit                -> published none
        published none | brokered edit where -> published none
        published none | direct edit where   -> published in_review
        published none | sold                -> sold none
        published none | close               -> withdrawn none
        published none | take down           -> reported none
        published none | erase               -> member_left none
        published none | wind up             -> organization_closed none
        published none | entrust                -> published none
        published none | brokered release       -> published none
        published none | brokered release where -> unpublished in_review

        published draft | edit, edit where -> published draft
        published draft | direct submit    -> published in_review
        published draft | brokered publish -> published none
        published draft | discard          -> published none
        published draft | sold             -> sold none
        published draft | close            -> withdrawn none
        published draft | take down        -> reported none
        published draft | erase            -> member_left none
        published draft | wind up          -> organization_closed none
        published draft | brokered entrust       -> published draft
        published draft | brokered release       -> published none
        published draft | brokered release where -> unpublished in_review

        published in_review | approve   -> published none
        published in_review | reject    -> published rejected
        published in_review | withdraw  -> published draft
        published in_review | sold      -> sold none
        published in_review | close     -> withdrawn none
        published in_review | take down -> reported none
        published in_review | erase     -> member_left none
        published in_review | wind up   -> organization_closed none
        published in_review | brokered entrust       -> published in_review
        published in_review | brokered release       -> published none
        published in_review | brokered release where -> unpublished in_review

        published rejected | edit, edit where -> published draft
        published rejected | discard          -> published none
        published rejected | sold             -> sold none
        published rejected | close            -> withdrawn none
        published rejected | take down        -> reported none
        published rejected | erase            -> member_left none
        published rejected | wind up          -> organization_closed none
        published rejected | brokered entrust       -> published rejected
        published rejected | brokered release       -> published none
        published rejected | brokered release where -> unpublished in_review

        withdrawn none | edit, edit where -> withdrawn draft
        withdrawn none | take down        -> reported none
        withdrawn none | brokered release, release where -> withdrawn none
        withdrawn none | restore          -> published none

        withdrawn draft | edit, edit where -> withdrawn draft
        withdrawn draft | direct submit    -> withdrawn in_review
        withdrawn draft | brokered publish -> published none
        withdrawn draft | discard, erase, wind up -> withdrawn none
        withdrawn draft | take down        -> reported none
        withdrawn draft | brokered release, release where -> withdrawn none
        withdrawn draft | restore          -> published none

        withdrawn in_review | approve   -> published none
        withdrawn in_review | reject    -> withdrawn rejected
        withdrawn in_review | withdraw  -> withdrawn draft
        withdrawn in_review | erase, wind up -> withdrawn none
        withdrawn in_review | take down -> reported none
        withdrawn in_review | brokered release, release where -> withdrawn none
        withdrawn in_review | restore   -> published none

        withdrawn rejected | edit, edit where -> withdrawn draft
        withdrawn rejected | discard, erase, wind up -> withdrawn none
        withdrawn rejected | take down        -> reported none
        withdrawn rejected | brokered release, release where -> withdrawn none
        withdrawn rejected | restore          -> published none

        reported none | restore      -> published none
        reported draft | restore     -> published none
        reported in_review | restore -> published none
        reported rejected | restore  -> published none
    ";

    type Pair = (Publication, Revision);

    fn pair(words: &str) -> Pair {
        let (publication, revision) = words.trim().split_once(' ').expect("two words");
        (
            match publication {
                "unpublished" => Publication::Unpublished,
                "published" => Publication::Published,
                "sold" => Publication::Closed(ClosedReason::Sold),
                "withdrawn" => Publication::Closed(ClosedReason::Withdrawn),
                "reported" => Publication::Closed(ClosedReason::Reported),
                "member_left" => Publication::Closed(ClosedReason::MemberLeft),
                "organization_closed" => Publication::Closed(ClosedReason::OrganizationClosed),
                "discarded" => Publication::Closed(ClosedReason::Discarded),
                other => panic!("{other} is no publication"),
            },
            match revision.trim() {
                "none" => Revision::None,
                "draft" => Revision::Draft,
                "in_review" => Revision::InReview,
                "rejected" => Revision::Rejected,
                other => panic!("{other} is no revision"),
            },
        )
    }

    /// Where the table says `step` leads, `None` when it has no such line.
    fn tabled(from: Pair, way: Way, step: &str) -> Option<Pair> {
        let mut found = TABLE
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| {
                let (state, rest) = line.split_once('|').expect("a state");
                let (steps, to) = rest.split_once("->").expect("where to");
                let steps = steps.trim();
                let (only, steps) = steps
                    .strip_prefix("direct ")
                    .map(|steps| (Some(Way::Direct), steps))
                    .or_else(|| {
                        let steps = steps.strip_prefix("brokered ")?;
                        Some((Some(Way::Brokered), steps))
                    })
                    .unwrap_or((None, steps));
                let named: Vec<&str> = steps.split(',').map(str::trim).collect();
                for name in &named {
                    assert!(STEPS.iter().any(|(step, _)| step == name), "{name}");
                }
                (pair(state) == from
                    && only.is_none_or(|only| only == way)
                    && named.contains(&step))
                .then(|| pair(to))
            });
        let to = found.next();
        assert_eq!(
            found.next(),
            None,
            "two lines for {step} of {from:?} {way:?}"
        );
        to
    }

    const WAYS: [Way; 2] = [Way::Direct, Way::Brokered];

    /// Every state a listing of `way` can come to.
    fn reached(way: Way) -> BTreeSet<Pair> {
        let made = (State::MADE.publication, State::MADE.revision);
        let mut found = BTreeSet::from([made]);
        let mut left = vec![made];
        while let Some((publication, revision)) = left.pop() {
            for (_, step) in STEPS {
                if let Some(to) = super::next(publication, revision, way, step) {
                    if found.insert(to) {
                        left.push(to);
                    }
                }
            }
        }
        found
    }

    #[test]
    fn every_step_leads_where_the_table_says_and_nowhere_else() {
        let revisions = ["none", "draft", "in_review", "rejected"];
        for publication in ["unpublished", "published", "withdrawn", "reported"] {
            for revision in revisions {
                let from = pair(&format!("{publication} {revision}"));
                for way in WAYS {
                    for (name, step) in STEPS {
                        if from == (Publication::Unpublished, Revision::None) {
                            continue;
                        }
                        assert_eq!(
                            super::next(from.0, from.1, way, step),
                            tabled(from, way, name),
                            "{name} of {from:?} {way:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_listing_closed_for_any_reason_but_a_report_goes_on_as_a_withdrawn_one_but_back() {
        let withdrawn = Publication::Closed(ClosedReason::Withdrawn);
        for reason in [
            ClosedReason::Sold,
            ClosedReason::MemberLeft,
            ClosedReason::OrganizationClosed,
            ClosedReason::Discarded,
        ] {
            let closed = Publication::Closed(reason);
            let same = |(publication, revision): Pair| {
                let publication = if publication == withdrawn {
                    closed
                } else {
                    publication
                };
                (publication, revision)
            };
            for revision in [
                Revision::None,
                Revision::Draft,
                Revision::InReview,
                Revision::Rejected,
            ] {
                for way in WAYS {
                    for (_, step) in STEPS {
                        if matches!(step, Step::Release { .. } | Step::Restore(..)) {
                            assert_eq!(super::next(closed, revision, way, step), None);
                            continue;
                        }
                        assert_eq!(
                            super::next(closed, revision, way, step),
                            super::next(withdrawn, revision, way, step).map(same)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_published_listing_can_always_be_ended_whatever_is_being_changed() {
        for way in WAYS {
            for (publication, revision) in reached(way) {
                if publication != Publication::Published {
                    continue;
                }
                for step in [
                    Step::Close(Ending::Sold),
                    Step::Close(Ending::Withdrawn),
                    Step::TakeDown,
                    Step::Erase,
                    Step::WindUp,
                ] {
                    let to = super::next(publication, revision, way, step);
                    assert!(
                        matches!(to, Some((Publication::Closed(_), Revision::None))),
                        "{step:?} of {publication:?} {revision:?} {way:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_direct_listing_comes_out_by_an_approval_alone_or_back_as_it_was() {
        for (publication, revision) in reached(Way::Direct) {
            for (_, step) in STEPS {
                let to = super::next(publication, revision, Way::Direct, step);
                let comes_out = publication != Publication::Published
                    && to.is_some_and(|(to, _)| to == Publication::Published);
                let change_out = matches!(revision, Revision::Draft | Revision::InReview)
                    && to == Some((Publication::Published, Revision::None))
                    && step != Step::Discard;
                assert!(
                    !(comes_out || change_out) || matches!(step, Step::Approve | Step::Restore(..)),
                    "{step:?} of {publication:?} {revision:?}"
                );
            }
        }
    }

    #[test]
    fn a_listing_a_report_took_down_only_comes_back_and_any_other_has_a_step() {
        for way in WAYS {
            for (publication, revision) in reached(way) {
                let lives = STEPS.iter().any(|(_, step)| {
                    !matches!(
                        step,
                        Step::Erase | Step::WindUp | Step::TakeDown | Step::Restore(..)
                    ) && super::next(publication, revision, way, *step).is_some()
                });
                assert_eq!(
                    lives,
                    publication != Publication::Closed(ClosedReason::Reported),
                    "{publication:?} {revision:?} {way:?}"
                );
                assert_ne!(
                    (publication, revision),
                    (Publication::Unpublished, Revision::None)
                );
            }
        }
    }

    #[test]
    fn a_change_in_review_leaves_the_published_version_out_until_it_is_approved() {
        let steps = |way, steps: &[Step]| {
            let mut state = State::MADE;
            for (version, step) in (2..).zip(steps) {
                let (publication, revision) =
                    super::next(state.publication, state.revision, way, *step).expect("a step");
                state = state.after(version, publication, revision);
            }
            (state.published_version, state.revision_version)
        };
        let moved = Step::Edit {
            reviewed_fields: true,
        };
        let out = [Step::Submit, Step::Approve];
        assert_eq!(steps(Way::Direct, &out), (Some(3), None));
        assert_eq!(
            steps(Way::Direct, &[out[0], out[1], moved]),
            (Some(3), Some(4))
        );
        assert_eq!(
            steps(Way::Direct, &[out[0], out[1], moved, Step::Reject]),
            (Some(3), Some(5))
        );
        assert_eq!(
            steps(Way::Direct, &[out[0], out[1], moved, Step::Approve]),
            (Some(5), None)
        );
        assert_eq!(
            steps(Way::Brokered, &[Step::Publish, moved]),
            (Some(3), None)
        );
        assert_eq!(
            steps(Way::Brokered, &[Step::Publish, Step::TakeDown]),
            (None, None)
        );
    }
}

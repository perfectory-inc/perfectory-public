//! What a claim comes to. No store and no request is known here: what was found out goes in, one outcome comes out.

use super::{Claimant, EndReason, PaperAsked, RefusalReason, State, StillRepresents, WaitReason};
use crate::document::Kind;

/// How many months before its upload a seal certificate may be issued.
pub const SEAL_ISSUED_WITHIN_MONTHS: u32 = 3;

/// The papers a claim of `claimant` is asked for.
#[must_use]
pub const fn papers(claimant: Claimant) -> &'static [PaperAsked] {
    const CERTIFICATE: PaperAsked = PaperAsked {
        kind: Kind::BusinessCertificate,
        required: false,
        issued_within_months: None,
    };
    match claimant {
        Claimant::BrokerageRepresentative => &[],
        Claimant::BusinessRepresentative => &[CERTIFICATE],
        Claimant::BusinessAgent => &[
            CERTIFICATE,
            PaperAsked {
                kind: Kind::PowerOfAttorney,
                required: true,
                issued_within_months: None,
            },
            PaperAsked {
                kind: Kind::SealCertificate,
                required: true,
                issued_within_months: Some(SEAL_ISSUED_WITHIN_MONTHS),
            },
        ],
    }
}

/// What the roster says of the building a business claim's address is in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Building {
    /// The address could not be placed.
    Unplaced,
    /// No open broker office of the claim is there.
    NoOffice,
    /// An open broker office is there, and the trade name is a broker office's.
    OfficeOfThatName,
    /// An open broker office is there whose 대표 is the claimant, no 호·동 setting the two apart.
    OfficeOfThatPerson,
}

/// What was found out about a claim to a business the tax office confirmed.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct Found<'a> {
    /// The 업태 or 종목 the tax office confirmed is a broker office's.
    pub broker_sector: bool,
    /// What is at its address.
    pub building: Building,
    /// The trade name has a broker office's word, or the roster has the claimant's name as a 대표's where the claim's
    /// address may be: in its 시군구, or anywhere when that is not known.
    pub broker_signs: bool,
    /// A company's agent claims, with the 대표's papers.
    pub delegated: bool,
    /// The tax office confirmed another 대표's name on the certificate, which has the claimant's too.
    pub co_representative: bool,
    /// The claimant is a test member: no name of theirs was verified.
    pub test_member: bool,
    /// The tax office did not confirm every field, and the certificate is another business's.
    pub another_certificate: bool,
    /// The tax office did not confirm every field, nor was the certificate read to say each of the others.
    pub unconfirmed: bool,
    /// The claimant's number is a branch's, and the tax office did not confirm them as the 대표 of the head office of the
    /// business it would join them to.
    pub not_at_head_office: bool,
    /// What the tax office says now of each representative the business has.
    pub earlier: &'a [StillRepresents],
}

/// What a claim comes to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// The claimant joins. The earlier representatives the tax office denied ([`StillRepresents::No`]) end, those of a
    /// branch it did not confirm at the head office ([`StillRepresents::NotAtHeadOffice`]) are staff's to look at, and
    /// the others stay.
    Join,
    /// Staff decide, for this reason.
    Wait(WaitReason),
    /// Refused, for this reason.
    Refuse(RefusalReason),
}

/// What a claim to a business comes to, the first that holds.
#[must_use]
pub fn decide(found: &Found<'_>) -> Outcome {
    let unanswered = found
        .earlier
        .iter()
        .any(|says| matches!(says, StillRepresents::NoAnswer | StillRepresents::CannotAsk));
    if found.another_certificate {
        return Outcome::Refuse(RefusalReason::AnotherCertificate);
    }
    if found.broker_sector {
        return Outcome::Refuse(RefusalReason::BrokerOffice);
    }
    match found.building {
        Building::OfficeOfThatPerson => return Outcome::Wait(WaitReason::NamedInBuilding),
        Building::OfficeOfThatName => return Outcome::Refuse(RefusalReason::BrokerOffice),
        Building::Unplaced if found.broker_signs => {
            return Outcome::Wait(WaitReason::AddressUnchecked)
        }
        Building::Unplaced | Building::NoOffice => {}
    }
    if found.delegated {
        Outcome::Wait(WaitReason::Delegated)
    } else if found.co_representative {
        Outcome::Wait(WaitReason::CoRepresentative)
    } else if unanswered || (found.test_member && !found.earlier.is_empty()) {
        Outcome::Wait(WaitReason::OtherRepresentative)
    } else if found.not_at_head_office {
        Outcome::Wait(WaitReason::HeadOffice)
    } else if found.unconfirmed {
        Outcome::Wait(WaitReason::Unconfirmed)
    } else {
        Outcome::Join
    }
}

/// Whether what a claim comes to depends on where its address is: only a claim that shows a broker's sign can be a broker
/// office's by its building, and one refused already is not looked for.
#[must_use]
pub const fn needs_its_place(found: &Found<'_>) -> bool {
    found.broker_signs && !found.broker_sector && !found.another_certificate
}

/// Whether a claim may go from one state to another: a decided one stays so, but a refused one whose papers are
/// replaced waits again.
#[must_use]
pub const fn may_become(from: State, to: State) -> bool {
    matches!(
        (from, to),
        (
            State::Checking,
            State::Waiting | State::Joined | State::Refused
        ) | (State::Waiting, State::Joined | State::Refused)
            | (State::Refused, State::Waiting)
    )
}

/// Which papers a refused claim may be sent again with: the power of attorney, the seal certificate.
#[must_use]
pub const fn replaceable(state: State, refused_for: Option<RefusalReason>) -> (bool, bool) {
    match (state, refused_for) {
        (State::Refused, Some(RefusalReason::PowerOfAttorneyWrong)) => (true, false),
        (State::Refused, Some(RefusalReason::SealCertificateWrong)) => (false, true),
        _ => (false, false),
    }
}

/// The reasons staff may refuse a claim for: the two about an agent's papers only when an agent claims.
#[must_use]
pub fn refusals(delegated: bool) -> Vec<RefusalReason> {
    use RefusalReason as Why;
    let papers: &[Why] = if delegated {
        &[Why::PowerOfAttorneyWrong, Why::SealCertificateWrong]
    } else {
        &[]
    };
    [Why::CertificateUnreadable, Why::AnotherCertificate]
        .iter()
        .chain(papers)
        .chain(&[
            Why::ValuesDiffer,
            Why::RepresentativesNotShown,
            Why::NameDiffers,
            Why::BrokerOffice,
            Why::NotRepresentative,
            Why::NotOpen,
            Why::InOtherKind,
            Why::OtherRepresentative,
            Why::SuspectedFraud,
            Why::Other,
        ])
        .copied()
        .collect()
}

/// Whether staff may end the earlier representatives with an approval: without a reason only when the tax office denied
/// every one of them.
#[must_use]
pub fn may_end_earlier(earlier: &[StillRepresents], reason: Option<EndReason>) -> bool {
    reason.is_some() || earlier.iter().all(|says| *says == StillRepresents::No)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Found<'static> = Found {
        broker_sector: false,
        building: Building::NoOffice,
        broker_signs: false,
        delegated: false,
        co_representative: false,
        test_member: false,
        another_certificate: false,
        unconfirmed: false,
        not_at_head_office: false,
        earlier: &[],
    };

    #[test]
    fn only_an_agents_claim_is_refused_for_an_agents_papers() {
        let papers = [
            RefusalReason::PowerOfAttorneyWrong,
            RefusalReason::SealCertificateWrong,
        ];
        for reason in papers {
            assert!(refusals(true).contains(&reason));
            assert!(!refusals(false).contains(&reason));
        }
        assert_eq!(refusals(true).len(), refusals(false).len() + papers.len());
    }

    #[test]
    // One table: splitting it would only scatter the cases.
    #[allow(clippy::too_many_lines)]
    fn a_claim_comes_to_the_first_that_holds() {
        use StillRepresents::{CannotAsk, No, NoAnswer, NotAtHeadOffice, Yes};
        let other = Outcome::Wait(WaitReason::OtherRepresentative);
        for (found, expected) in [
            (PLAIN, Outcome::Join),
            (
                Found {
                    broker_sector: true,
                    building: Building::OfficeOfThatPerson,
                    ..PLAIN
                },
                Outcome::Refuse(RefusalReason::BrokerOffice),
            ),
            (
                Found {
                    building: Building::OfficeOfThatPerson,
                    delegated: true,
                    ..PLAIN
                },
                Outcome::Wait(WaitReason::NamedInBuilding),
            ),
            (
                Found {
                    building: Building::OfficeOfThatName,
                    ..PLAIN
                },
                Outcome::Refuse(RefusalReason::BrokerOffice),
            ),
            // An address nobody could place passes when nothing says broker.
            (
                Found {
                    building: Building::Unplaced,
                    ..PLAIN
                },
                Outcome::Join,
            ),
            (
                Found {
                    building: Building::Unplaced,
                    broker_signs: true,
                    ..PLAIN
                },
                Outcome::Wait(WaitReason::AddressUnchecked),
            ),
            // The roster having them as a 대표 elsewhere says nothing of a placed address.
            (
                Found {
                    broker_signs: true,
                    ..PLAIN
                },
                Outcome::Join,
            ),
            (
                Found {
                    delegated: true,
                    earlier: &[NoAnswer],
                    ..PLAIN
                },
                Outcome::Wait(WaitReason::Delegated),
            ),
            (
                Found {
                    co_representative: true,
                    ..PLAIN
                },
                Outcome::Wait(WaitReason::CoRepresentative),
            ),
            // Two 대표 the tax office both confirms stay side by side; one it denies ends.
            (
                Found {
                    earlier: &[Yes, No],
                    ..PLAIN
                },
                Outcome::Join,
            ),
            (
                Found {
                    earlier: &[No, NoAnswer],
                    ..PLAIN
                },
                other,
            ),
            (
                Found {
                    earlier: &[CannotAsk],
                    ..PLAIN
                },
                other,
            ),
            (
                Found {
                    test_member: true,
                    earlier: &[No],
                    ..PLAIN
                },
                other,
            ),
            (
                Found {
                    test_member: true,
                    ..PLAIN
                },
                Outcome::Join,
            ),
            (
                Found {
                    another_certificate: true,
                    ..PLAIN
                },
                Outcome::Refuse(RefusalReason::AnotherCertificate),
            ),
            // A clearer photo helps only a claim that nothing else keeps waiting.
            (
                Found {
                    unconfirmed: true,
                    earlier: &[No],
                    ..PLAIN
                },
                Outcome::Wait(WaitReason::Unconfirmed),
            ),
            (
                Found {
                    unconfirmed: true,
                    earlier: &[NoAnswer],
                    ..PLAIN
                },
                other,
            ),
            // A branch's 대표 the tax office does not hold as the head office's is staff's to look at.
            (
                Found {
                    not_at_head_office: true,
                    unconfirmed: true,
                    earlier: &[Yes],
                    ..PLAIN
                },
                Outcome::Wait(WaitReason::HeadOffice),
            ),
            // The head office's 대표 does not wait for one who came by a branch before them.
            (
                Found {
                    earlier: &[NotAtHeadOffice],
                    ..PLAIN
                },
                Outcome::Join,
            ),
        ] {
            assert_eq!(decide(&found), expected, "{found:?}");
        }
    }

    #[test]
    fn a_claim_decided_before_its_address_is_placed_comes_to_what_it_would_after() {
        let bit = |case: u32, at: u32| (case >> at) & 1 == 1;
        for case in 0..256 {
            let earlier: &[StillRepresents] = if bit(case, 7) {
                &[StillRepresents::NoAnswer]
            } else {
                &[]
            };
            let before = Found {
                broker_sector: bit(case, 0),
                building: Building::Unplaced,
                broker_signs: bit(case, 1),
                delegated: bit(case, 2),
                co_representative: bit(case, 3),
                another_certificate: bit(case, 4),
                unconfirmed: bit(case, 5),
                not_at_head_office: bit(case, 6),
                test_member: false,
                earlier,
            };
            // Without a sign no office in its building is its own (`Queries::broker_office`): two answers are left.
            let after: &[Building] = if before.broker_signs {
                &[
                    Building::Unplaced,
                    Building::NoOffice,
                    Building::OfficeOfThatName,
                    Building::OfficeOfThatPerson,
                ]
            } else {
                &[Building::Unplaced, Building::NoOffice]
            };
            let same = after.iter().all(|building| {
                decide(&Found {
                    building: *building,
                    ..before
                }) == decide(&before)
            });
            assert_eq!(same, !needs_its_place(&before), "{before:?}");
        }
    }

    #[test]
    fn a_decided_claim_stays_so_but_for_replaced_papers() {
        use State::{Checking, Joined, Refused, Waiting};
        let allowed = [
            (Checking, Waiting),
            (Checking, Joined),
            (Checking, Refused),
            (Waiting, Joined),
            (Waiting, Refused),
            (Refused, Waiting),
        ];
        for from in [Checking, Waiting, Joined, Refused] {
            for to in [Checking, Waiting, Joined, Refused] {
                assert_eq!(
                    may_become(from, to),
                    allowed.contains(&(from, to)),
                    "{from:?} {to:?}"
                );
            }
        }
    }

    #[test]
    fn only_the_paper_that_was_wrong_is_replaced() {
        let refused = |reason| replaceable(State::Refused, Some(reason));
        assert_eq!(refused(RefusalReason::PowerOfAttorneyWrong), (true, false));
        assert_eq!(refused(RefusalReason::SealCertificateWrong), (false, true));
        assert_eq!(refused(RefusalReason::SuspectedFraud), (false, false));
        assert_eq!(replaceable(State::Waiting, None), (false, false));
    }

    #[test]
    fn an_earlier_representative_the_tax_office_did_not_deny_ends_only_with_a_reason() {
        use StillRepresents::{CannotAsk, No, NoAnswer, NotAtHeadOffice, Yes};
        assert!(may_end_earlier(&[No, No], None));
        for says in [Yes, NoAnswer, CannotAsk, NotAtHeadOffice] {
            assert!(!may_end_earlier(&[No, says], None), "{says:?}");
            assert!(may_end_earlier(
                &[No, says],
                Some(EndReason::NotOnCertificate)
            ));
        }
    }
}

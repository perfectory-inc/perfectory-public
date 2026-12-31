//! Who may be in an organization, in which role, and who may take whom out. No store and no request is known here.

use super::{Duty, Role};
use crate::organization::{Kind, Standing};

/// What a member joins on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ground {
    /// The roster, the tax office or a representative's invite.
    Proven,
    /// The papers staff checked.
    Staff,
}

/// Why a member may not join.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JoinRefusal {
    /// They left or are suspended.
    NotActing,
    /// The organization is closed, or paused and no staff put them in.
    NotOpen,
    /// They are in an organization of the other kind.
    InOtherKind,
}

/// The one door into an organization: asked again at the moment of joining, whatever was seen before.
///
/// # Errors
/// Why the member may not join.
pub fn join(
    acting: bool,
    held: &[Kind],
    (kind, standing): (Kind, Standing),
    ground: Ground,
) -> Result<(), JoinRefusal> {
    if !acting {
        return Err(JoinRefusal::NotActing);
    }
    if held.iter().any(|other| *other != kind) {
        return Err(JoinRefusal::InOtherKind);
    }
    match (standing, ground) {
        (Standing::Open, _) | (Standing::Paused, Ground::Staff) => Ok(()),
        (Standing::Paused, Ground::Proven) | (Standing::Closed, _) => Err(JoinRefusal::NotOpen),
    }
}

/// Whether `role` is one an organization of `kind` has: a business has its 대표 alone.
#[must_use]
pub const fn has_role(kind: Kind, role: Role) -> bool {
    matches!(
        (kind, role),
        (Kind::Brokerage, _) | (Kind::Business, Role::Representative)
    )
}

/// What a member of `role` may do in an organization of `kind`. A 중개보조원 answers for nothing: by law they only help.
#[must_use]
pub const fn duties(kind: Kind, role: Role) -> &'static [Duty] {
    match (kind, role) {
        (Kind::Brokerage, Role::Representative) => &[
            Duty::ManagePeople,
            Duty::WriteListings,
            Duty::TakeCharge,
            Duty::Answer,
            Duty::Offer,
        ],
        (Kind::Brokerage, Role::Broker) => &[
            Duty::WriteListings,
            Duty::TakeCharge,
            Duty::Answer,
            Duty::Offer,
        ],
        (Kind::Brokerage, Role::Assistant) => &[Duty::WriteListings],
        // A business sells what is its own, and has no one but its 대표.
        (Kind::Business, _) => &[Duty::WriteListings, Duty::TakeCharge, Duty::Answer],
    }
}

/// Whether a member of role `by` may give another, now `from`, the role `to`: a representative's to give, and never a
/// representative's own or another's.
#[must_use]
pub const fn may_set_role(by: Role, from: Role, to: Role) -> bool {
    matches!(
        (by, from, to),
        (
            Role::Representative,
            Role::Broker | Role::Assistant,
            Role::Broker | Role::Assistant
        )
    )
}

/// Whether a member of role `by` may take out the member of role `whose`: themself always, another only as a
/// representative, and no other representative.
#[must_use]
pub const fn may_end(by: Role, whose: Role, themself: bool) -> bool {
    themself
        || matches!(
            (by, whose),
            (Role::Representative, Role::Broker | Role::Assistant)
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: [Role; 3] = [Role::Representative, Role::Broker, Role::Assistant];

    #[test]
    fn a_member_joins_one_kind_of_an_open_organization_while_they_act() {
        let open = (Kind::Brokerage, Standing::Open);
        let paused = (Kind::Brokerage, Standing::Paused);
        let closed = (Kind::Brokerage, Standing::Closed);
        for (acting, held, organization, ground, expected) in [
            (true, &[][..], open, Ground::Proven, Ok(())),
            // Another of the same kind is no bar.
            (true, &[Kind::Brokerage][..], open, Ground::Proven, Ok(())),
            (
                true,
                &[Kind::Business][..],
                open,
                Ground::Staff,
                Err(JoinRefusal::InOtherKind),
            ),
            (
                false,
                &[][..],
                open,
                Ground::Staff,
                Err(JoinRefusal::NotActing),
            ),
            (
                true,
                &[][..],
                paused,
                Ground::Proven,
                Err(JoinRefusal::NotOpen),
            ),
            (true, &[][..], paused, Ground::Staff, Ok(())),
            (
                true,
                &[][..],
                closed,
                Ground::Staff,
                Err(JoinRefusal::NotOpen),
            ),
        ] {
            assert_eq!(
                join(acting, held, organization, ground),
                expected,
                "{acting} {held:?} {organization:?} {ground:?}"
            );
        }
    }

    #[test]
    fn a_business_has_its_representative_alone() {
        for role in ROLES {
            assert!(has_role(Kind::Brokerage, role));
            assert_eq!(has_role(Kind::Business, role), role == Role::Representative);
        }
    }

    #[test]
    fn whoever_manages_people_is_who_gives_roles_and_takes_others_out() {
        for by in ROLES {
            let manages = duties(Kind::Brokerage, by).contains(&Duty::ManagePeople);
            assert_eq!(manages, may_set_role(by, Role::Assistant, Role::Broker));
            assert_eq!(manages, may_end(by, Role::Broker, false));
        }
    }

    #[test]
    fn only_a_representative_gives_a_role_and_never_their_own() {
        for by in ROLES {
            for from in ROLES {
                for to in ROLES {
                    let expected = by == Role::Representative
                        && from != Role::Representative
                        && to != Role::Representative;
                    assert_eq!(
                        may_set_role(by, from, to),
                        expected,
                        "{by:?} {from:?} {to:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn anyone_leaves_and_a_representative_takes_out_all_but_another_representative() {
        for by in ROLES {
            for whose in ROLES {
                assert!(may_end(by, whose, true));
                let expected = by == Role::Representative && whose != Role::Representative;
                assert_eq!(may_end(by, whose, false), expected, "{by:?} {whose:?}");
            }
        }
    }
}

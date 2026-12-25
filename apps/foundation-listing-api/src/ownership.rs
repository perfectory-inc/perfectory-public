//! What a reviewer publishes a direct listing on: each owner its title deed names is the lister, or gave them the power
//! by a 위임장 and an 인감증명서 of their own.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{members::OwnershipPapers, refusal::Reason};

/// 등기부의 소유자 한 분이 어떻게 동의했나: 매물을 낸 본인(사업자의 매물이면 그 사업자)이면 `self`, 아니면 그가 준 서류.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(untagged)]
pub enum Owner {
    /// It is the member, or the business, that lists.
    Lister(Lister),
    /// By their papers, both the listing's.
    Papers(Papers),
}

/// 매물을 낸 본인.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub enum Lister {
    /// 본인.
    #[serde(rename = "self")]
    Itself,
}

/// 다른 소유자가 맡긴 서류. 둘 다 이 매물의 것이다.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Papers {
    /// 위임장의 서류 번호. 한 장에 여러 소유자가 맡겼으면 같은 번호를 다시 쓴다.
    power_of_attorney: Uuid,
    /// 인감증명서의 서류 번호. 소유자마다 다르다.
    seal_certificate: Uuid,
}

/// Why a listing is not published on `owners`, if it is not.
///
/// Staff opened no title deed of it in this review, or an owner
/// is left without their word. A reviewer who names fewer than were read, or whose deed was not read, says why (`corrected`).
#[must_use]
pub fn refused(owners: &[Owner], papers: &OwnershipPapers, corrected: bool) -> Option<Reason> {
    if !papers.title_deed {
        return Some(Reason::TitleDeedUnopened);
    }
    let mut listers = 0;
    let mut certificates = BTreeSet::new();
    let each_agrees = owners.iter().all(|owner| match owner {
        Owner::Lister(Lister::Itself) => {
            listers += 1;
            listers == 1
        }
        Owner::Papers(of) => {
            papers.powers_of_attorney.contains(&of.power_of_attorney)
                && papers.seal_certificates.contains(&of.seal_certificate)
                && certificates.insert(of.seal_certificate)
        }
    });
    let read = papers.owners.is_some_and(|read| owners.len() >= read);
    let everyone = !owners.is_empty() && (read || corrected);
    (!each_agrees || !everyone).then_some(Reason::OwnerUncovered)
}

#[cfg(test)]
mod tests {
    use super::{refused, Lister, Owner, OwnershipPapers, Papers};
    use uuid::Uuid;

    #[test]
    fn every_owner_is_the_lister_or_has_papers_of_their_own() {
        let id = Uuid::from_u128;
        let opened = OwnershipPapers {
            title_deed: true,
            unpainted: false,
            owners: Some(3),
            powers_of_attorney: vec![id(1)],
            seal_certificates: vec![id(2), id(3)],
        };
        let lister = Owner::Lister(Lister::Itself);
        let by = |power, seal| {
            Owner::Papers(Papers {
                power_of_attorney: id(power),
                seal_certificate: id(seal),
            })
        };
        for (owners, corrected, published) in [
            // Two owners gave their power on one paper.
            (vec![lister, by(1, 2), by(1, 3)], false, true),
            (vec![lister, by(1, 2)], false, false),
            (vec![lister, by(1, 2)], true, true),
            (vec![], true, false),
            (vec![lister, lister, by(1, 2)], false, false),
            (vec![lister, by(1, 2), by(1, 2)], false, false),
            (vec![lister, by(2, 1), by(1, 3)], false, false),
            (vec![lister, by(9, 2), by(1, 3)], true, false),
        ] {
            let said = refused(&owners, &opened, corrected).is_none();
            assert_eq!(said, published, "{owners:?}");
        }
        let unread = OwnershipPapers {
            owners: None,
            ..opened.clone()
        };
        assert!(refused(&[lister], &unread, false).is_some());
        assert!(refused(&[lister], &unread, true).is_none());
        let unopened = OwnershipPapers {
            title_deed: false,
            ..opened
        };
        assert!(refused(&[lister], &unopened, true).is_some());
    }
}

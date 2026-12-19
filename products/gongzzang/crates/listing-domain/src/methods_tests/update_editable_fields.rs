use shared_kernel::area::AreaM2;
use shared_kernel::contact_visibility::ContactVisibility;
use shared_kernel::description::Description;
use shared_kernel::id::{Id, ListingMarker};
use shared_kernel::listing_status::ListingStatus;
use shared_kernel::listing_title::ListingTitle;
use shared_kernel::listing_type::ListingType;
use shared_kernel::member::MemberId;
use shared_kernel::money::MoneyKrw;
use shared_kernel::pnu::Pnu;
use shared_kernel::transaction_type::TransactionType;

use super::super::{Listing, ListingUpdate};
use super::fixtures::{active, expired, later, pending_review, rejected, sample_draft, sold, t0};
use crate::errors::ListingError;

// ── update_editable_fields (SP6-iv) ────────────────────────────────────────

#[test]
fn update_editable_fields_draft_title_only_bumps_version_keeps_others() {
    let mut l = sample_draft(t0());
    let original_price = l.price;
    let original_area = l.area;

    let update = ListingUpdate {
        title: Some(ListingTitle::try_new("새 제목").unwrap()),
        ..Default::default()
    };
    l.update_editable_fields(update, later(1)).unwrap();

    assert_eq!(l.title.as_str(), "새 제목");
    assert_eq!(l.price, original_price);
    assert_eq!(l.area, original_area);
    assert_eq!(l.version, 2);
    assert_eq!(l.updated_at, later(1));
    assert_eq!(l.status, ListingStatus::Draft); // 상태 불변
}

#[test]
fn update_editable_fields_rejected_state_allowed() {
    let mut l = sample_draft(t0());
    l.submit_for_review(later(1)).unwrap();
    l.reject(later(2)).unwrap();
    assert_eq!(l.status, ListingStatus::Rejected);

    let update = ListingUpdate {
        description: Some(Description::try_new("수정된 설명").unwrap()),
        ..Default::default()
    };
    l.update_editable_fields(update, later(3)).unwrap();

    assert_eq!(l.description.as_str(), "수정된 설명");
    assert_eq!(l.status, ListingStatus::Rejected); // 상태 불변
}

#[test]
fn update_editable_fields_on_active_sends_the_listing_back_to_review() {
    let mut l = sample_draft(t0());
    l.submit_for_review(later(1)).unwrap();
    l.approve(later(2)).unwrap();
    assert_eq!(l.status, ListingStatus::Active);
    let version = l.version;

    let update = ListingUpdate {
        title: Some(ListingTitle::try_new("바꾸려고").unwrap()),
        ..Default::default()
    };
    l.update_editable_fields(update, later(3)).unwrap();

    assert_eq!(l.title.as_str(), "바꾸려고");
    // NV-12 (owner 2026-12-03): a public listing whose content changes is reviewed again.
    assert_eq!(l.status, ListingStatus::PendingReview);
    assert_eq!(l.version, version + 1);
    assert_eq!(l.updated_at, later(3));
}

#[test]
fn update_editable_fields_on_pending_review_stays_in_review() {
    let mut l = pending_review(t0());
    let version = l.version;
    let update = ListingUpdate {
        price: Some(MoneyKrw::try_new(700_000_000).unwrap()),
        ..Default::default()
    };
    l.update_editable_fields(update, later(1)).unwrap();
    assert_eq!(l.price, MoneyKrw::try_new(700_000_000).unwrap());
    assert_eq!(l.status, ListingStatus::PendingReview);
    assert_eq!(l.version, version + 1);
}

#[test]
fn update_editable_fields_on_sold_or_expired_is_refused_and_changes_nothing() {
    for mut l in [sold(t0()), expired(t0())] {
        let before = l.clone();
        let update = ListingUpdate {
            title: Some(ListingTitle::try_new("바꾸려고").unwrap()),
            ..Default::default()
        };
        let err = l.update_editable_fields(update, later(9)).unwrap_err();
        assert_eq!(
            err,
            ListingError::ImmutableState {
                current: before.status,
            }
        );
        assert_eq!(l, before);
    }
}

#[test]
fn a_photo_edit_sends_only_a_public_listing_back_to_review_and_always_bumps_the_version() {
    let mut public = active(t0());
    let version = public.version;
    public.edit_content(later(1)).unwrap();
    assert_eq!(public.status, ListingStatus::PendingReview);
    assert_eq!(public.version, version + 1);

    // The version goes up in every editable state: an admin's approve names the version it
    // reviewed (`if-match`), so an edit made while in review is not approved unseen.
    for mut kept in [sample_draft(t0()), pending_review(t0()), rejected(t0())] {
        let before = kept.clone();
        kept.edit_content(later(1)).unwrap();
        assert_eq!(kept.status, before.status);
        assert_eq!(kept.version, before.version + 1);
        assert_eq!(kept.updated_at, later(1));
    }
    for mut frozen in [sold(t0()), expired(t0())] {
        assert!(matches!(
            frozen.edit_content(later(1)),
            Err(ListingError::ImmutableState { .. })
        ));
    }
}

#[test]
fn update_editable_fields_clearing_deposit_on_jeonse_returns_mismatch() {
    // Jeonse 매물 = deposit 필수. 그 deposit 를 clear 시도 → 거부.
    let mut l = Listing::try_new_draft(
        Id::<ListingMarker>::new(),
        MemberId::from_u128(117),
        Pnu::try_new("9999900101100010000").unwrap(),
        ListingType::Factory,
        TransactionType::Jeonse,
        MoneyKrw::try_new(500_000_000).unwrap(),      // price
        Some(MoneyKrw::try_new(50_000_000).unwrap()), // deposit
        None,
        AreaM2::try_new(250.0).unwrap(),
        ListingTitle::try_new("Jeonse 매물").unwrap(),
        Description::try_new("desc").unwrap(),
        t0(),
    )
    .expect("valid jeonse draft");

    let update = ListingUpdate {
        deposit: Some(None), // clear 시도
        ..Default::default()
    };
    let err = l.update_editable_fields(update, later(1)).unwrap_err();
    assert!(matches!(
        err,
        ListingError::TransactionFieldsMismatch { .. }
    ));
}

#[test]
fn update_editable_fields_partial_update_does_not_clear_unspecified() {
    let mut l = sample_draft(t0()); // Sale, deposit=None, monthly_rent=None
    let original_title = l.title.clone();

    let update = ListingUpdate {
        // title 명시 안 함 → 그대로 유지
        price: Some(MoneyKrw::try_new(999_999_999).unwrap()),
        ..Default::default()
    };
    l.update_editable_fields(update, later(1)).unwrap();

    assert_eq!(l.title, original_title);
    assert_eq!(l.price.as_i64(), 999_999_999);
}

#[test]
fn update_editable_fields_contact_visibility_changes() {
    let mut l = sample_draft(t0());
    let update = ListingUpdate {
        contact_visibility: Some(ContactVisibility::VerifiedOnly),
        ..Default::default()
    };
    l.update_editable_fields(update, later(1)).unwrap();
    assert_eq!(l.contact_visibility, ContactVisibility::VerifiedOnly);
}

#[test]
fn update_editable_fields_no_op_update_still_bumps_version() {
    // 빈 update — 모두 None — 도 version bump + updated_at 갱신.
    // 이 동작은 *의도된 것*: client 가 PATCH 호출했다는 사실 자체가 audit 가치.
    let mut l = sample_draft(t0());
    let original_version = l.version;
    l.update_editable_fields(ListingUpdate::default(), later(1))
        .unwrap();
    assert_eq!(l.version, original_version + 1);
    assert_eq!(l.updated_at, later(1));
}

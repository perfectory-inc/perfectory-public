-- A listing_bookmarked notification is kept once per recipient, listing and bookmarker (root ADR-0638, W125).
--
-- Until now every POST /listings/{id}/bookmark by a non-owner added a new listing_bookmarked row to
-- the owner's inbox, so one signed-in account could bury another user's notifications with a request
-- loop (security audit run-1 §5.3). The API now notifies only when the bookmark row is new; this
-- index makes the rule hold for a delete-then-bookmark cycle and for concurrent saves too, and the
-- notification insert skips a row it rejects (`on conflict do nothing`).
--
-- Duplicates already stored are removed first, keeping the earliest row of each triple: the index
-- cannot be built over them, and they carry nothing the earliest row does not (same listing, same
-- bookmarker). Rows without a bookmarker_id are left alone (NULLs are distinct in a unique index).
-- The gongzzang API and database are deployed nowhere today (W123), so this delete touches no
-- production rows; a later cleanup on a deployed database is a new decision (ADR-0638 §3).

delete from notification as later
using notification as earliest
where later.kind = 'listing_bookmarked'
  and earliest.kind = 'listing_bookmarked'
  and later.user_id = earliest.user_id
  and later.payload ->> 'listing_id' = earliest.payload ->> 'listing_id'
  and later.payload ->> 'bookmarker_id' = earliest.payload ->> 'bookmarker_id'
  and (earliest.created_at, earliest.id) < (later.created_at, later.id);

create unique index notification_listing_bookmarked_once_idx
    on notification (user_id, (payload ->> 'listing_id'), (payload ->> 'bookmarker_id'))
    where kind = 'listing_bookmarked';

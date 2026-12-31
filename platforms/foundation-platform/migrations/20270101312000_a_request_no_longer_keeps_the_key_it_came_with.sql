-- service.answered tells a request sent again; the release that wrote and read these keys is gone. Their unique
-- constraints go with them.

-- squawk-ignore ban-drop-column -- no code reads or writes it since the release before this one.
ALTER TABLE member.deal_request DROP COLUMN idempotency_key;
-- squawk-ignore ban-drop-column -- no code reads or writes it since the release before this one.
ALTER TABLE member.deal_request_step DROP COLUMN idempotency_key;
-- squawk-ignore ban-drop-column -- no code reads or writes it since the release before this one.
ALTER TABLE listing.listing DROP COLUMN idempotency_key;

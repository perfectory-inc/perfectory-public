-- A listing's review belongs to the platform: the platform listing service's
-- transitions in_review -> published / rejected, made by a reviewer role and written with their audit
-- event, and the review console reads its /v1/review/listings. Gongzzang's own review queue had no
-- route left (its domain and repository go in the same change), so its table goes too. Pre-launch:
-- it held no row the new system needs.
--
-- Its constraints, its index lrq_pending_idx and its grants go with the table. No function or
-- trigger was made for it.

drop table listing_review_queue;

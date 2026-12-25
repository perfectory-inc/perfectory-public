-- What the listing service before 20270101113000 wrote and nothing reads any more: its columns, each moved then, its
-- events, the member service's copies of them, and what kept them right.
SET LOCAL lock_timeout = '10s';
LOCK TABLE listing.listing_version, listing.listing_report IN ACCESS EXCLUSIVE MODE;

DO $$
BEGIN
    IF EXISTS (SELECT FROM listing.outbox_event WHERE published_at IS NULL) THEN
        RAISE EXCEPTION 'listing.outbox_event holds an event no one was told of';
    END IF;
    IF EXISTS (SELECT FROM listing.listing_version
                WHERE body IS NULL OR organization_id IS DISTINCT FROM coalesce(brokerage_id, business_id, organization_id)) THEN
        RAISE EXCEPTION 'listing.listing_version holds a version that was not moved';
    END IF;
    IF EXISTS (SELECT FROM listing.listing_report
                WHERE organization_id IS DISTINCT FROM coalesce(brokerage_id, business_id, organization_id)) THEN
        RAISE EXCEPTION 'listing.listing_report holds a report that was not moved';
    END IF;
END
$$;

-- squawk-ignore ban-drop-view -- no release reads it since 20270101113000
DROP VIEW listing.listing_current;
-- squawk-ignore ban-drop-view -- no release reads it since 20270101113000
DROP VIEW member.acting_brokerage;
-- squawk-ignore ban-drop-table -- nothing is written there since 20270101113000, and the daily erasure alone deletes from them
DROP TABLE member.listing_event, member.listing_report_event;

CREATE OR REPLACE FUNCTION listing.listings_past_retention(keep_days integer) RETURNS SETOF uuid
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
DECLARE
    gone uuid[];
BEGIN
    -- No write appends a version between the choice and the delete: a listing reopened then would lose it.
    LOCK TABLE listing.listing, listing.listing_version IN SHARE ROW EXCLUSIVE MODE;
    gone := listing.listing_ids_past_retention(keep_days);
    DELETE FROM listing.listing WHERE listing_id = ANY (gone);
    DELETE FROM listing.listing_version WHERE listing_id = ANY (gone);
    RETURN QUERY SELECT unnest(gone);
END;
$$;
CREATE OR REPLACE FUNCTION listing.listing_reports_past_retention(keep_days integer) RETURNS integer
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
DECLARE
    gone uuid[];
BEGIN
    IF keep_days IS NULL OR keep_days < 1 THEN
        RAISE EXCEPTION 'a retention is a positive number of days' USING ERRCODE = 'invalid_parameter_value';
    END IF;
    SELECT coalesce(array_agg(r.report_id), '{}') INTO gone
      FROM listing.listing_report AS r
      LEFT JOIN listing.listing_report_decision AS d USING (report_id)
     WHERE coalesce(d.decided_at, r.reported_at) < now() - make_interval(days => keep_days);
    DELETE FROM listing.listing_report_decision WHERE report_id = ANY (gone);
    DELETE FROM listing.listing_report WHERE report_id = ANY (gone);
    RETURN cardinality(gone);
END;
$$;
-- squawk-ignore ban-drop-table -- nothing is written there since 20270101113000
DROP TABLE listing.outbox_event;
-- squawk-ignore ban-drop-function -- only the triggers of the table dropped above called them
DROP FUNCTION listing.eraser_emits_only_listing_versions(), listing.holder_emits_only_listing_versions();
-- squawk-ignore ban-drop-trigger -- its function does nothing since 20270101113000
DROP TRIGGER holder_appends_only_a_pause_or_a_resume ON listing.listing_version;
-- squawk-ignore ban-drop-function -- only that trigger called it
DROP FUNCTION listing.holder_appends_only_a_pause_or_a_resume();

-- lifted_news reads it, and is as it was.
-- squawk-ignore ban-drop-view -- both are made again below, in the same transaction
DROP VIEW listing.lifted_news, listing.posting_restriction;
CREATE VIEW listing.posting_restriction AS
    SELECT r.owner_member_id, r.organization_id, d.restrict_until AS until, d.report_id
      FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id)
     WHERE d.restrict_until IS NOT NULL
       AND NOT EXISTS (SELECT FROM listing.listing_report_undone u WHERE u.report_id = d.report_id);
CREATE VIEW listing.lifted_news AS
SELECT r.report_id, r.listing_id, r.owner_member_id, r.organization_id, u.written_tx, u.undone_at,
       v.body ->> 'category' AS category,
       CASE WHEN l.place_id = v.body #>> '{parcels,0,place_id}' THEN listing.address_end(l.address) END AS address
  FROM listing.listing_report_undone u
  JOIN listing.listing_report_decision d USING (report_id)
  JOIN listing.listing_report r USING (report_id)
  LEFT JOIN listing.listing_version v ON v.listing_id = r.listing_id AND v.version = r.listing_version
  LEFT JOIN listing.listing l ON l.listing_id = r.listing_id
 WHERE d.restrict_until > u.undone_at
   AND NOT EXISTS (SELECT FROM listing.posting_restriction p
                    WHERE p.until > u.undone_at
                      AND (p.organization_id = r.organization_id OR p.owner_member_id = r.owner_member_id));
-- The services running now read them before the grants are given again.
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_listing') THEN
        GRANT SELECT ON listing.posting_restriction TO foundation_listing;
    END IF;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_member') THEN
        GRANT SELECT ON listing.lifted_news TO foundation_member;
    END IF;
END
$$;

-- squawk-ignore ban-drop-column -- no release reads or writes them since 20270101113000
ALTER TABLE listing.listing_report DROP COLUMN brokerage_id, DROP COLUMN business_id;
ALTER TABLE listing.listing_version
    -- squawk-ignore ban-drop-column -- no release reads or writes them since 20270101113000
    DROP COLUMN status, DROP COLUMN attributes, DROP COLUMN primary_pnu, DROP COLUMN place_id, DROP COLUMN brokerage_id, DROP COLUMN business_id,
    VALIDATE CONSTRAINT listing_version_says_its_state_and_its_fields,
    VALIDATE CONSTRAINT listing_version_unpublished_is_being_made,
    VALIDATE CONSTRAINT listing_version_closed_says_why,
    VALIDATE CONSTRAINT listing_version_organization_has_its_kind;

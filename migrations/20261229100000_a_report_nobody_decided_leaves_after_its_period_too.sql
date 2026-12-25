-- A report still waiting for its decision was kept with no end. It now leaves the same days after it was filed as a
-- decided one leaves after its decision (dispute_record).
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
    DELETE FROM listing.outbox_event
     WHERE type IN ('listing_report.filed.v1', 'listing_report.decided.v1')
       AND (payload->>'report_id')::uuid = ANY (gone);
    DELETE FROM listing.listing_report_decision WHERE report_id = ANY (gone);
    DELETE FROM listing.listing_report WHERE report_id = ANY (gone);
    RETURN cardinality(gone);
END;
$$;

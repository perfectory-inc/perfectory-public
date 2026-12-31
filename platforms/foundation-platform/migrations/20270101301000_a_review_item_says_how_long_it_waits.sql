-- An item of the stewards' queue says since when it waits for a person, and what waiting means is said once: the list,
-- the menu's count and the weekday message read it here.
SET LOCAL lock_timeout = '10s';

-- The load fills the queue anew, so it carries this over for each item that still waits.
ALTER TABLE staff.lineage_review_item ADD COLUMN waiting_since timestamptz NOT NULL DEFAULT now();
UPDATE staff.lineage_review_item SET waiting_since = queue_published_at;

CREATE VIEW staff.lineage_review_state AS
SELECT i.item_id, i.waiting_since,
       -- The data settles it, not a person.
       i.status IN ('split', 'awaiting_data') AS data_decides,
       EXISTS (
           SELECT 1
           FROM staff.lineage_steward_decision d
           LEFT JOIN staff.lineage_steward_approval a USING (decision_id)
           WHERE d.item_id = i.item_id
             AND NOT EXISTS (SELECT 1 FROM staff.lineage_steward_decision s
                             WHERE s.supersedes_decision_id = d.decision_id)
             -- Of rows no resolver placed a steward can only write a note: then a rule settles them. Any other item is
             -- decided once a decision on its evidence as it is now is in effect.
             AND (i.unit = 'place_reference'
                  OR (d.evidence_etag = i.evidence_etag AND d.outcome IN ('link', 'not_a_link')
                      AND (NOT d.requires_approval OR a.verdict = 'approved')))) AS decided
FROM staff.lineage_review_item i;

-- How many wait and since when the oldest does, a row when none does.
CREATE FUNCTION staff.lineage_waiting_counts() RETURNS TABLE (queue text, waiting bigint, since timestamptz)
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = staff, pg_temp AS $$
    SELECT 'lineage', count(*), min(waiting_since)
    FROM staff.lineage_review_state
    WHERE NOT data_decides AND NOT decided
$$;
REVOKE ALL ON FUNCTION staff.lineage_waiting_counts() FROM PUBLIC;

-- What staff wrote as they decided on a listing is read by its lister and by staff, and lived only in the audit log, which
-- no one may change or empty. It is kept with what was decided from here on, and leaves with it: on the version staff
-- wrote, and on the report's decision. Everyone reads the same words as before.
SET LOCAL lock_timeout = '10s';

-- One row for each version of a listing that staff wrote.
CREATE TABLE listing.staff_act (
    listing_id uuid NOT NULL,
    version integer NOT NULL,
    staff_id text NOT NULL,
    reason text CHECK (reason <> ''),
    note text CHECK (note <> ''),
    to_mend jsonb,
    report_reason text,
    undoes integer,
    PRIMARY KEY (listing_id, version),
    CONSTRAINT of_a_version FOREIGN KEY (listing_id, version)
        REFERENCES listing.listing_version (listing_id, version) ON DELETE CASCADE
);
COMMENT ON COLUMN listing.staff_act.reason IS
    'Why. Its lister reads that of a rejection, of what comes back rejected, and of a listing taken down; the rest is for staff.';
COMMENT ON COLUMN listing.staff_act.note IS 'What staff wrote for each other.';
COMMENT ON COLUMN listing.staff_act.to_mend IS 'What of the listing a rejection points at.';
COMMENT ON COLUMN listing.staff_act.report_reason IS 'The code of the report that took the listing down.';
COMMENT ON COLUMN listing.staff_act.undoes IS 'The version that took the listing down, which this one takes back.';

ALTER TABLE listing.listing_report_decision ADD COLUMN told text CHECK (told <> '');
COMMENT ON COLUMN listing.listing_report_decision.told IS 'What staff wrote for who is restricted.';

-- A version from before each named its action says that it is a rejection.
UPDATE listing.listing_version v SET action = 'reject'
  FROM listing.audit_event e
 WHERE v.action IS NULL AND e.source = 'listing' AND e.object_type = 'listing' AND e.action = 'listing.reject'
   AND e.object_id = v.listing_id::text AND (e.after ->> 'version')::integer = v.version;

-- What an event of the audit log keeps of a version staff wrote. A close from before staff wrote for the lister says what
-- staff kept for themselves: a note.
CREATE FUNCTION listing.staff_act_of(said listing.audit_event) RETURNS SETOF listing.staff_act
LANGUAGE sql STABLE AS $$
SELECT v.listing_id, v.version, said.actor_subject,
       CASE said.action WHEN 'listing.restore_draft' THEN said.after ->> 'rejection_reason'
                        WHEN 'listing.approve' THEN said.after ->> 'correction'
                        WHEN 'listing.take_down' THEN NULL
                        WHEN 'listing.close' THEN CASE WHEN said.after ? 'told_lister' THEN said.reason END
                        ELSE said.reason END,
       coalesce(said.after ->> 'note',
                CASE WHEN said.action = 'listing.close' AND NOT said.after ? 'told_lister' THEN said.reason END),
       nullif(said.after -> 'to_mend', 'null'), said.after ->> 'report_reason', (said.after ->> 'undoes')::integer
  FROM listing.listing_version v
 WHERE v.listing_id::text = said.object_id AND v.version = (said.after ->> 'version')::integer
   AND said.source = 'listing' AND said.object_type = 'listing'
   AND (said.action = 'listing.reject' OR (v.written_as = 'staff' AND said.action IN ('listing.approve', 'listing.close',
        'listing.take_down', 'listing.restore', 'listing.restore_draft')))
$$;

INSERT INTO listing.staff_act SELECT act.* FROM listing.audit_event e CROSS JOIN LATERAL listing.staff_act_of(e) act;

UPDATE listing.listing_report_decision d SET told = e.reason
  FROM listing.audit_event e
 WHERE e.source = 'listing' AND e.object_type = 'listing_report' AND e.action = 'listing_report.decide'
   AND e.after ? 'told_lister' AND e.object_id = d.report_id::text;

-- The release before this one writes the words in the audit log alone while it is replaced, or when it is gone back to:
-- they are kept with the rows as it writes them. This release's events hold no words, and it keeps its own.
CREATE FUNCTION listing.staff_words_are_kept() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.object_type = 'listing' THEN
        INSERT INTO listing.staff_act SELECT act.* FROM listing.staff_act_of(NEW) act;
    ELSIF NEW.action = 'listing_report.decide' AND NEW.after ? 'told_lister' THEN
        UPDATE listing.listing_report_decision SET told = NEW.reason WHERE report_id = NEW.object_id::uuid;
    END IF;
    RETURN NULL;
END
$$;
CREATE TRIGGER staff_words_are_kept AFTER INSERT ON listing.audit_event FOR EACH ROW
    WHEN (NEW.source = 'listing' AND coalesce(NEW.reason, NEW.after ->> 'note', NEW.after ->> 'correction') IS NOT NULL)
    EXECUTE FUNCTION listing.staff_words_are_kept();

-- Why review sent a listing back; one brought back as it was sent back says again why.
CREATE VIEW listing.rejection AS
SELECT a.listing_id, a.version, a.reason, a.to_mend
  FROM listing.staff_act a
  JOIN listing.listing_version v USING (listing_id, version)
 WHERE v.action IN ('reject', 'restore_draft') AND a.reason IS NOT NULL;

-- As the release before this one asks for them, until it is gone.
CREATE OR REPLACE VIEW listing.rejection_reason AS
SELECT listing_id::text AS listing_id, version, reason, to_mend FROM listing.rejection;
CREATE OR REPLACE VIEW listing.restriction_reason AS
SELECT report_id::text AS report_id, told FROM listing.listing_report_decision WHERE told IS NOT NULL;

CREATE OR REPLACE VIEW listing.removal AS
SELECT v.listing_id, v.version, v.recorded_at AS removed_at, v.action = 'take_down' AS by_report, a.reason, a.report_reason
  FROM listing.listing_version v
  LEFT JOIN listing.staff_act a USING (listing_id, version)
 WHERE v.action = 'take_down' OR (v.action = 'close' AND v.written_as = 'staff');

CREATE OR REPLACE VIEW listing.removed AS
SELECT r.*
  FROM listing.removal r
 WHERE NOT EXISTS (SELECT FROM listing.listing_version later
                    WHERE later.listing_id = r.listing_id AND later.version > r.version AND later.publication <> 'closed')
   AND NOT EXISTS (SELECT FROM listing.staff_act back WHERE back.listing_id = r.listing_id AND back.undoes = r.version);

CREATE OR REPLACE VIEW listing.removal_record AS
SELECT r.listing_id, r.version, r.removed_at, r.by_report, r.report_reason, r.reason, down.note, down.staff_id AS removed_by,
       CASE WHEN back.version IS NOT NULL THEN jsonb_build_object('reason', back.reason, 'undone_by', back.staff_id,
            'undone_at', came.recorded_at) END AS undone
  FROM listing.removal r
  LEFT JOIN listing.staff_act down USING (listing_id, version)
  LEFT JOIN listing.staff_act back ON back.listing_id = r.listing_id AND back.undoes = r.version
  LEFT JOIN listing.listing_version came ON came.listing_id = back.listing_id AND came.version = back.version;

CREATE OR REPLACE VIEW listing.review_news AS
SELECT v.listing_id, v.version, v.written_tx, v.recorded_at, v.owner_member_id, v.organization_id,
       v.revision = 'none' AS approved, v.body ->> 'visibility' AS visibility,
       v.publication = 'published' AS still_shown, v.body ->> 'category' AS category,
       CASE WHEN l.place_id = v.body #>> '{parcels,0,place_id}' THEN listing.address_end(l.address) END AS address,
       CASE WHEN v.revision = 'rejected' THEN (SELECT r.reason FROM listing.rejection r
            WHERE r.listing_id = v.listing_id AND r.version = v.version) END AS reason
  FROM listing.listing_version v
  JOIN listing.listing_version prior ON prior.listing_id = v.listing_id AND prior.version = v.version - 1
  JOIN listing.listing l ON l.listing_id = v.listing_id
 WHERE prior.revision = 'in_review' AND v.action IS DISTINCT FROM 'restore'
   AND (v.revision = 'rejected' OR (v.publication = 'published' AND v.revision = 'none'));

CREATE OR REPLACE VIEW listing.posting_restriction AS
    SELECT r.owner_member_id, r.organization_id, d.restrict_until AS until, d.report_id,
           coalesce(d.reasons, ARRAY[r.reason]) AS reasons, d.told
      FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id)
     WHERE d.restrict_until IS NOT NULL
       AND NOT EXISTS (SELECT FROM listing.listing_report_undone u WHERE u.report_id = d.report_id);

CREATE OR REPLACE VIEW listing.report_news AS
    SELECT r.report_id, r.listing_id, r.reporter_member_id, r.owner_member_id, r.organization_id, r.reason,
           d.decision, d.restrict_until, d.listing_closed, d.written_tx, d.decided_at,
           v.body->>'category' AS category,
           CASE WHEN l.place_id = v.body #>> '{parcels,0,place_id}' THEN listing.address_end(l.address) END AS address,
           coalesce(d.reasons, ARRAY[r.reason]) AS reasons, d.told
      FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id)
      LEFT JOIN listing.listing_version v ON v.listing_id = r.listing_id AND v.version = r.listing_version
      LEFT JOIN listing.listing l ON l.listing_id = r.listing_id;

-- The new service may start before the grants are given again.
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_listing') THEN
        GRANT SELECT, INSERT ON listing.staff_act TO foundation_listing;
        GRANT SELECT ON listing.rejection TO foundation_listing;
    END IF;
END
$$;

-- The newest file whose rows the load read, null before this. A file loaded again can add rows, which moves the
-- watermark (when the rows were written): counted by it, one file was two, and an office it left out was closed.
-- The loads before this name no file: they count by the watermark among themselves, as they did, and never with a named
-- one, which may be the same file.
SET LOCAL lock_timeout = '10s';

ALTER TABLE member.real_estate_broker_lookup_load ADD COLUMN office_file text;

CREATE OR REPLACE VIEW member.organization_standing AS
SELECT o.organization_id, o.kind, o.sigungu_code, o.registration_number, s.standing, s.said, s.name,
       o.corporate_registration_number
  FROM member.organization o
 CROSS JOIN LATERAL (
    -- A business is open while a workplace of it is, and closed only once every one is that did not merge into another.
    SELECT CASE WHEN coalesce(bool_or(w.standing = 'open'), true) THEN 'open'
                WHEN bool_or(w.standing = 'paused') THEN 'paused'
                WHEN bool_or(w.standing = 'closed') THEN 'closed'
                -- Each merged into a number nobody claimed yet.
                ELSE 'open' END AS standing, min(w.standing) AS said,
           -- An open head office's trade name, else that of the workplace it began at.
           (array_agg(w.trade_name ORDER BY
                (w.standing = 'open' AND substr(w.registration_number, 4, 2) IN ('81', '86', '87', '88')) DESC,
                w.recorded_at, w.registration_number) FILTER (WHERE w.trade_name IS NOT NULL))[1] AS name
      FROM member.workplace_current w
     WHERE w.organization_id = o.organization_id
    HAVING o.kind = 'business'
    UNION ALL
    -- An office: what the roster holds of it now, or held when a cut file left its district out.
    SELECT CASE WHEN r.open THEN 'open'
                WHEN r.closed THEN 'closed'
                WHEN r.closed IS NOT NULL THEN 'paused'
                -- Two files in a row have left it out, and it did not move to another district.
                WHEN 2 <= (SELECT greatest(count(DISTINCT l.office_file),
                                           count(DISTINCT l.office_watermark) FILTER (WHERE l.office_file IS NULL))
                              FROM member.real_estate_broker_lookup_load l
                            WHERE l.completes_load AND l.id >= g.load_id)
                 AND NOT EXISTS (SELECT FROM member.real_estate_broker_office moved
                                  WHERE moved.registration_key = g.registration_key
                                    AND moved.retired_by_load_id IS NULL
                                    AND moved.status_name IS DISTINCT FROM '폐업'
                                    AND (replace(moved.representative_name, ' ', '') = replace(g.representative_name, ' ', '')
                                         OR replace(moved.office_name, ' ', '') = replace(g.office_name, ' ', ''))) THEN 'closed'
                -- Left out once, moved, or never held: staff put it here on its papers.
                ELSE 'paused' END, r.said, r.name
      FROM (SELECT) one
      LEFT JOIN LATERAL (SELECT retired_by_load_id AS load_id, registration_key, representative_name, office_name
                           FROM member.real_estate_broker_office
                          WHERE sigungu_code = o.sigungu_code AND registration_no = o.registration_number
                            AND retired_by_load_id IS NOT NULL
                          ORDER BY retired_by_load_id DESC LIMIT 1) g ON true
      LEFT JOIN LATERAL (
        SELECT bool_or(f.status_name IS NOT DISTINCT FROM '영업중') AS open,
               bool_and(f.status_name IS NOT DISTINCT FROM '폐업') AS closed,
               min(f.status_name) AS said, min(f.office_name) AS name
          FROM member.real_estate_broker_office f
         WHERE f.sigungu_code = o.sigungu_code AND f.registration_no = o.registration_number
           AND (f.retired_by_load_id IS NULL
                OR (f.retired_by_load_id = g.load_id
                    AND NOT EXISTS (SELECT FROM member.real_estate_broker_office back
                                     WHERE back.sigungu_code = o.sigungu_code
                                       AND back.registration_no = o.registration_number
                                       AND back.retired_by_load_id IS NULL)
                    AND EXISTS (SELECT FROM member.roster_gap p
                                 WHERE p.load_id = g.load_id AND p.sigungu_code = o.sigungu_code)))) r ON true
     WHERE o.kind = 'brokerage'
 ) s;

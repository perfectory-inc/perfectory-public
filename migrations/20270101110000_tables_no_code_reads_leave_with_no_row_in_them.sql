-- The proposal intake (four tables) and the unit price projection (two) have no code left that reads or writes them.
-- What a person approved cannot be computed again, so this file counts first: one row in any of them stops the
-- deploy with the count, and nothing is dropped. No CASCADE: an object this file did not foresee stops it too.

LOCK TABLE catalog.normalization_application, catalog.normalization_proposal_review,
    catalog.normalization_proposal_submission_audit, catalog.normalization_proposal,
    catalog.unit_official_price, catalog.unit_official_price_publication IN ACCESS EXCLUSIVE MODE;

DO $$
DECLARE
    held text;
BEGIN
    SELECT string_agg(format('%s=%s', name, rows), ' ' ORDER BY name) INTO held
    FROM (
        SELECT 'normalization_application' AS name, count(*) AS rows FROM catalog.normalization_application
        UNION ALL SELECT 'normalization_proposal_review', count(*) FROM catalog.normalization_proposal_review
        UNION ALL SELECT 'normalization_proposal_submission_audit', count(*)
            FROM catalog.normalization_proposal_submission_audit
        UNION ALL SELECT 'normalization_proposal', count(*) FROM catalog.normalization_proposal
        UNION ALL SELECT 'unit_official_price', count(*) FROM catalog.unit_official_price
        UNION ALL SELECT 'unit_official_price_publication', count(*) FROM catalog.unit_official_price_publication
    ) AS counted
    WHERE rows > 0;
    IF held IS NOT NULL THEN
        RAISE EXCEPTION 'tables to drop still hold rows: %', held;
    END IF;
END
$$;

-- The release before this one is the first that reads none of them.
-- squawk-ignore ban-drop-table
DROP TABLE catalog.normalization_application;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.normalization_proposal_review;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.normalization_proposal_submission_audit;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.normalization_proposal;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.unit_official_price;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.unit_official_price_publication;
-- squawk-ignore ban-drop-function -- only the triggers of the table dropped above called it
DROP FUNCTION catalog.reject_unit_official_price_mutation();

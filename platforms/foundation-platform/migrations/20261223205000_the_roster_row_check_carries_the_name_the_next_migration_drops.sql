-- The check that a membership names a roster row only when the roster proved it was made with the column
-- (20261219090000); as it reads two columns, PostgreSQL named it by the table alone, not by the column.
-- 20261223210000 drops it by the column's name: this gives it that name first, whatever it was given.
DO $$
DECLARE
    found text;
BEGIN
    SELECT conname INTO STRICT found FROM pg_constraint
     WHERE conrelid = 'member.brokerage_membership_version'::regclass AND contype = 'c'
       AND pg_get_constraintdef(oid) LIKE '%verified_roster_member_id IS NULL%';
    IF found <> 'brokerage_membership_version_verified_roster_member_id_check' THEN
        EXECUTE format('ALTER TABLE member.brokerage_membership_version RENAME CONSTRAINT %I '
                       'TO brokerage_membership_version_verified_roster_member_id_check', found);
    END IF;
END $$;

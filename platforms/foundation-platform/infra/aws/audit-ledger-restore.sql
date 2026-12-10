-- The audit chain's restore into the AWS foundation database (audit-ledger.tf; W130 P3 with W136, root ADR-0584). psql
-- runs it as the migrator, which owns the tables, in one transaction (--single-transaction, ON_ERROR_STOP), with
-- `counts` (the export's rows per table), `facts` (its events' rows_sha256), `dump_key` and `dump_sha256` (the pinned
-- export) set. /move/restore.sql is the export as pg_restore writes it.
--
-- An empty chain takes the export: its rows as they were (seq and txid too: the canon hashes both), with the tables'
-- own triggers off while they go in, since append_only and digest_follows would refuse rows whose snapshots are the
-- host cluster's; then the identity's next seq follows the last, and audit.record_move closes the host's epoch (W136:
-- it fails unless every row is digested and witnessed and verify_all is clean). Over its own move a second run passes;
-- over anything else it fails and rolls back.

SELECT set_config('audit_ledger.counts', :'counts', true) IS NOT NULL AS counts_set,
       set_config('audit_ledger.facts', :'facts', true) IS NOT NULL AS facts_set,
       set_config('audit_ledger.dump_key', :'dump_key', true) IS NOT NULL AS key_set,
       set_config('audit_ledger.dump_sha256', :'dump_sha256', true) IS NOT NULL AS digest_set \gset

SELECT NOT EXISTS (SELECT 1 FROM audit.event)
   AND NOT EXISTS (SELECT 1 FROM audit.digest)
   AND NOT EXISTS (SELECT 1 FROM audit.digest_witness)
   AND NOT EXISTS (SELECT 1 FROM audit.import_cursor) AS empty \gset

\if :empty
ALTER TABLE audit.event DISABLE TRIGGER USER;
ALTER TABLE audit.digest DISABLE TRIGGER USER;
ALTER TABLE audit.digest_witness DISABLE TRIGGER USER;
ALTER TABLE audit.import_cursor DISABLE TRIGGER USER;
\i /move/restore.sql
ALTER TABLE audit.event ENABLE TRIGGER USER;
ALTER TABLE audit.digest ENABLE TRIGGER USER;
ALTER TABLE audit.digest_witness ENABLE TRIGGER USER;
ALTER TABLE audit.import_cursor ENABLE TRIGGER USER;

SELECT setval(pg_get_serial_sequence('audit.event', 'seq'), max(seq)) AS next_seq_follows FROM audit.event HAVING count(*) > 0;

-- The export's script quiets notices (client_min_messages = warning); the counts below are the log's before and after.
SET client_min_messages = notice;

DO $verify$
DECLARE
    expected jsonb := current_setting('audit_ledger.counts')::jsonb;
    chain_table text;
    held bigint;
    hashed text;
BEGIN
    FOREACH chain_table IN ARRAY ARRAY['event', 'digest', 'digest_witness', 'import_cursor'] LOOP
        EXECUTE format('SELECT count(*) FROM audit.%I', chain_table) INTO held;
        IF NOT expected ? chain_table OR held <> (expected ->> chain_table)::bigint THEN
            RAISE EXCEPTION 'audit-ledger: % holds % rows, the export counted %', chain_table, held,
                coalesce(expected ->> chain_table, 'none');
        END IF;
        RAISE NOTICE 'audit-ledger: % host=% aws=%', chain_table, expected ->> chain_table, held;
    END LOOP;
    hashed := encode(audit.rows_sha256(ARRAY(SELECT e FROM audit.event e ORDER BY e.seq)), 'hex');
    IF hashed <> current_setting('audit_ledger.facts')::jsonb ->> 'event_rows_sha256' THEN
        RAISE EXCEPTION 'audit-ledger: the events hash to %, the export''s to %', hashed,
            current_setting('audit_ledger.facts')::jsonb ->> 'event_rows_sha256';
    END IF;
    RAISE NOTICE 'audit-ledger: event rows_sha256 host=aws=%', hashed;
END
$verify$;

SELECT audit.record_move(current_setting('audit_ledger.dump_key'),
                         decode(current_setting('audit_ledger.dump_sha256'), 'hex')) AS move_recorded;
\else
\echo 'audit-ledger: the chain already holds rows; checking they are this export''s move'
SET client_min_messages = notice;
DO $moved$
DECLARE
    move audit.chain_move;
BEGIN
    SELECT * INTO move FROM audit.chain_move WHERE dump_key = current_setting('audit_ledger.dump_key');
    IF NOT FOUND THEN
        RAISE EXCEPTION 'audit-ledger: the chain holds rows and no move of %: this ledger began its own',
            current_setting('audit_ledger.dump_key');
    END IF;
    IF move.dump_sha256 <> decode(current_setting('audit_ledger.dump_sha256'), 'hex')
       OR move.row_count <> (current_setting('audit_ledger.counts')::jsonb ->> 'event')::bigint
       OR encode(move.rows_sha256, 'hex') <> current_setting('audit_ledger.facts')::jsonb ->> 'event_rows_sha256' THEN
        RAISE EXCEPTION 'audit-ledger: the recorded move of % is not this export''s', move.dump_key;
    END IF;
    RAISE NOTICE 'audit-ledger: moved before as move %', move.move_no;
END
$moved$;
\endif

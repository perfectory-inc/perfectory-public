-- The audit chain crosses a database move as one chain in epochs (root ADR-0584, 2026-12-10 addendum; W130's P3
-- moves audit.* from the host's database to RDS, W136).
--
-- A digest covers the rows whose transaction its snapshot sees and the snapshot before did not. Transaction ids
-- belong to one database: a restored row keeps the id the host gave it, and a row written on RDS gets one of RDS's,
-- so across a move the same id can name two transactions and a snapshot of one database says nothing of the other's
-- rows. The chain therefore runs in epochs, one per database:
-- - `audit.chain_move` records each move: the last digest made before it (its number and hash) and the highest
--   `seq` moved. A row's epoch is the number of moves whose `last_seq` is below its `seq`, a digest's the number
--   whose `last_digest_no` is below its number. `seq` goes on from the moved rows (the restore sets the sequence),
--   so the epochs split the rows by `seq`, which no transaction id can cross.
-- - A range reads only its epoch's rows (`audit.rows_between` with an epoch; the two-argument form reads the
--   current one, so a feed on the new database never takes an old row for a new one).
-- - The first digest of an epoch starts from nothing (`from_snapshot` null), takes the next number and the last
--   digest's hash as `previous_digest_sha256`: the one witnessed chain goes on, and `audit.digest_text` keeps its
--   v1 form (a null start was already in it).
-- - `audit.verify_all` recomputes the old epoch's digests where they now are: `pg_visible_in_snapshot` reads only
--   the stored id and the stored snapshot, and the epoch's `seq` bound keeps the new rows out.
-- - `audit.record_move` is the move's last step, inside the restore's transaction, as the tables' owner: it moves
--   only a record every row of which is in a witnessed digest and which verifies.

CREATE TABLE audit.chain_move (
    move_no            bigint      PRIMARY KEY CHECK (move_no >= 1),
    last_digest_no     bigint      NOT NULL UNIQUE REFERENCES audit.digest (digest_no),
    last_digest_sha256 bytea       NOT NULL CHECK (length(last_digest_sha256) = 32),
    last_seq           bigint      NOT NULL UNIQUE CHECK (last_seq >= 1),
    row_count          bigint      NOT NULL CHECK (row_count >= 1),
    rows_sha256        bytea       NOT NULL CHECK (length(rows_sha256) = 32),
    dump_key           text        NOT NULL CHECK (length(dump_key) BETWEEN 1 AND 300),
    dump_sha256        bytea       NOT NULL CHECK (length(dump_sha256) = 32),
    moved_at           timestamptz NOT NULL DEFAULT now()
);
CREATE TRIGGER chain_move_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON audit.chain_move
    FOR EACH STATEMENT EXECUTE FUNCTION audit.refuse_change();

CREATE FUNCTION audit.current_epoch() RETURNS bigint
LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT count(*) FROM audit.chain_move
$$;

CREATE FUNCTION audit.digest_epoch(p_digest_no bigint) RETURNS bigint
LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT count(*) FROM audit.chain_move WHERE last_digest_no < p_digest_no
$$;

-- The rows of one epoch: after the move that began it, up to the move that ended it.
CREATE FUNCTION audit.epoch_rows(p_epoch bigint) RETURNS SETOF audit.event
LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT e.* FROM audit.event AS e
    WHERE e.seq > coalesce((SELECT m.last_seq FROM audit.chain_move AS m WHERE m.move_no = p_epoch), 0)
      AND e.seq <= coalesce((SELECT m.last_seq FROM audit.chain_move AS m WHERE m.move_no = p_epoch + 1),
                            9223372036854775807)
$$;

CREATE FUNCTION audit.rows_between(p_from pg_snapshot, p_to pg_snapshot, p_epoch bigint)
RETURNS SETOF audit.event
LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT e.* FROM audit.epoch_rows(p_epoch) AS e
    WHERE e.txid < pg_snapshot_xmax(p_to)
      AND pg_visible_in_snapshot(e.txid, p_to)
      AND (p_from IS NULL
           OR (e.txid >= pg_snapshot_xmin(p_from) AND NOT pg_visible_in_snapshot(e.txid, p_from)))
$$;

CREATE OR REPLACE FUNCTION audit.rows_between(p_from pg_snapshot, p_to pg_snapshot) RETURNS SETOF audit.event
LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT * FROM audit.rows_between(p_from, p_to, audit.current_epoch())
$$;

CREATE FUNCTION audit.range_sha256(p_from pg_snapshot, p_to pg_snapshot, p_epoch bigint) RETURNS bytea
LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT audit.rows_sha256(coalesce(array_agg(r), '{}')) FROM audit.rows_between(p_from, p_to, p_epoch) AS r
$$;

CREATE OR REPLACE FUNCTION audit.range_sha256(p_from pg_snapshot, p_to pg_snapshot) RETURNS bytea
LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT audit.range_sha256(p_from, p_to, audit.current_epoch())
$$;

-- Was a table CHECK; the trigger holds it now, as "the first digest of its epoch starts from nothing", which a
-- CHECK cannot say (it needs audit.chain_move). A loosening of this table only: the trigger refuses what it did.
-- squawk-ignore ban-drop-constraint
ALTER TABLE audit.digest DROP CONSTRAINT digest_first_starts_from_nothing;

CREATE OR REPLACE FUNCTION audit.digest_follows() RETURNS trigger
LANGUAGE plpgsql SET search_path = audit, pg_temp AS $$
DECLARE
    prev audit.digest;
    actual_count bigint;
    its_epoch bigint;
    starts boolean;
BEGIN
    LOCK TABLE audit.digest IN SHARE ROW EXCLUSIVE MODE;
    its_epoch := audit.digest_epoch(NEW.digest_no);
    IF its_epoch <> audit.current_epoch() THEN
        RAISE EXCEPTION 'digest % is numbered into epoch % but the record is in epoch % (root ADR-0584)',
            NEW.digest_no, its_epoch, audit.current_epoch();
    END IF;
    SELECT * INTO prev FROM audit.digest ORDER BY digest_no DESC LIMIT 1;
    IF FOUND THEN
        -- The first digest after a move has no snapshot before it in this database.
        starts := audit.digest_epoch(prev.digest_no) <> its_epoch;
        IF NEW.digest_no <> prev.digest_no + 1
           OR NEW.previous_digest_sha256 IS DISTINCT FROM prev.digest_sha256
           OR (starts AND NEW.from_snapshot IS NOT NULL)
           OR (NOT starts AND (NEW.from_snapshot IS NULL OR NEW.from_snapshot::text <> prev.to_snapshot::text)) THEN
            RAISE EXCEPTION 'digest % does not follow digest % (root ADR-0584 §2)', NEW.digest_no, prev.digest_no;
        END IF;
        IF NOT starts AND (pg_snapshot_xmax(NEW.to_snapshot) < pg_snapshot_xmax(prev.to_snapshot)
                           OR pg_snapshot_xmin(NEW.to_snapshot) < pg_snapshot_xmin(prev.to_snapshot)) THEN
            RAISE EXCEPTION 'digest % snapshot % is older than digest % snapshot % (restored cluster with no recorded move?)',
                NEW.digest_no, NEW.to_snapshot, prev.digest_no, prev.to_snapshot;
        END IF;
    ELSIF NEW.digest_no <> 1 OR NEW.from_snapshot IS NOT NULL THEN
        RAISE EXCEPTION 'the first digest is number 1 and starts from nothing, not % from %',
            NEW.digest_no, NEW.from_snapshot;
    END IF;
    -- A snapshot that was current once: every transaction it sees has ended. A made-up snapshot that
    -- sees a transaction still running would name rows that are not there yet.
    IF pg_snapshot_xmax(NEW.to_snapshot) > pg_snapshot_xmax(pg_current_snapshot())
       OR EXISTS (SELECT FROM pg_snapshot_xip(pg_current_snapshot()) AS running(x)
                  WHERE x < pg_snapshot_xmax(NEW.to_snapshot) AND pg_visible_in_snapshot(x, NEW.to_snapshot)) THEN
        RAISE EXCEPTION 'digest % snapshot % sees a transaction that has not ended', NEW.digest_no, NEW.to_snapshot;
    END IF;
    SELECT count(*) INTO actual_count FROM audit.rows_between(NEW.from_snapshot, NEW.to_snapshot, its_epoch);
    IF NEW.row_count <> actual_count
       OR NEW.rows_sha256 <> audit.range_sha256(NEW.from_snapshot, NEW.to_snapshot, its_epoch) THEN
        RAISE EXCEPTION 'digest % does not match its rows', NEW.digest_no;
    END IF;
    IF NEW.digest_sha256 <> audit.digest_sha256(NEW.digest_no, NEW.from_snapshot, NEW.to_snapshot,
                                                NEW.row_count, NEW.rows_sha256, NEW.previous_digest_sha256) THEN
        RAISE EXCEPTION 'digest % has the wrong digest_sha256', NEW.digest_no;
    END IF;
    RETURN NEW;
END;
$$;

CREATE OR REPLACE FUNCTION audit.make_digest() RETURNS SETOF audit.digest
LANGUAGE plpgsql SECURITY DEFINER SET search_path = audit, pg_temp AS $$
DECLARE
    prev audit.digest;
    cur_epoch bigint;
    from_snap pg_snapshot;
    snap pg_snapshot;
    n_rows bigint;
    hash bytea;
    made audit.digest;
BEGIN
    LOCK TABLE audit.digest IN SHARE ROW EXCLUSIVE MODE;
    SELECT * INTO prev FROM audit.digest ORDER BY digest_no DESC LIMIT 1;
    cur_epoch := audit.current_epoch();
    -- Within an epoch a digest starts where the one before ended; the first of an epoch starts from nothing.
    IF prev.digest_no IS NOT NULL AND audit.digest_epoch(prev.digest_no) = cur_epoch THEN
        from_snap := prev.to_snapshot;
    END IF;
    snap := pg_current_snapshot();
    SELECT count(*) INTO n_rows FROM audit.rows_between(from_snap, snap, cur_epoch);
    IF n_rows = 0 THEN
        RETURN;
    END IF;
    hash := audit.range_sha256(from_snap, snap, cur_epoch);
    INSERT INTO audit.digest (digest_no, from_snapshot, to_snapshot, row_count, rows_sha256,
                              previous_digest_sha256, digest_sha256)
    VALUES (coalesce(prev.digest_no, 0) + 1, from_snap, snap, n_rows, hash, prev.digest_sha256,
            audit.digest_sha256(coalesce(prev.digest_no, 0) + 1, from_snap, snap, n_rows, hash,
                                prev.digest_sha256))
    RETURNING * INTO made;
    RETURN NEXT made;
END;
$$;

-- The weekly check, now per epoch, and of each move: it names its last digest's hash, its rows still hash to
-- what it recorded, and every row it moved is in one of its epoch's digests.
CREATE OR REPLACE FUNCTION audit.verify_all() RETURNS SETOF text
LANGUAGE plpgsql STABLE SET search_path = audit, pg_temp AS $$
DECLARE
    d audit.digest;
    prev audit.digest;
    m audit.chain_move;
    its_epoch bigint;
    starts boolean;
BEGIN
    FOR d IN SELECT * FROM audit.digest ORDER BY digest_no LOOP
        its_epoch := audit.digest_epoch(d.digest_no);
        starts := prev.digest_no IS NULL OR audit.digest_epoch(prev.digest_no) <> its_epoch;
        IF d.digest_no <> coalesce(prev.digest_no, 0) + 1
           OR d.previous_digest_sha256 IS DISTINCT FROM prev.digest_sha256
           OR (starts AND d.from_snapshot IS NOT NULL)
           OR (NOT starts AND d.from_snapshot::text IS DISTINCT FROM prev.to_snapshot::text) THEN
            RETURN NEXT format('digest %s does not follow the digest before it', d.digest_no);
        END IF;
        IF d.digest_sha256 <> audit.digest_sha256(d.digest_no, d.from_snapshot, d.to_snapshot, d.row_count,
                                                  d.rows_sha256, d.previous_digest_sha256) THEN
            RETURN NEXT format('digest %s holds a hash its own fields do not make', d.digest_no);
        END IF;
        IF d.row_count <> (SELECT count(*) FROM audit.rows_between(d.from_snapshot, d.to_snapshot, its_epoch))
           OR d.rows_sha256 <> audit.range_sha256(d.from_snapshot, d.to_snapshot, its_epoch) THEN
            RETURN NEXT format('digest %s no longer matches its rows', d.digest_no);
        END IF;
        prev := d;
    END LOOP;
    FOR m IN SELECT * FROM audit.chain_move ORDER BY move_no LOOP
        IF m.last_digest_sha256 IS DISTINCT FROM
           (SELECT x.digest_sha256 FROM audit.digest AS x WHERE x.digest_no = m.last_digest_no) THEN
            RETURN NEXT format('move %s names a hash its last digest does not hold', m.move_no);
        END IF;
        IF m.row_count <> (SELECT count(*) FROM audit.epoch_rows(m.move_no - 1))
           OR m.rows_sha256 <> audit.rows_sha256(ARRAY(SELECT e FROM audit.epoch_rows(m.move_no - 1) AS e)) THEN
            RETURN NEXT format('move %s no longer matches the rows it moved', m.move_no);
        END IF;
        IF m.row_count <> (SELECT coalesce(sum(x.row_count), 0) FROM audit.digest AS x
                           WHERE audit.digest_epoch(x.digest_no) = m.move_no - 1) THEN
            RETURN NEXT format('move %s moved rows no digest covers', m.move_no);
        END IF;
    END LOOP;
END;
$$;

-- The move's last step, in the restore's transaction after the rows, digests and witnesses are in and the
-- sequence is set past them, as the tables' owner. It reads what it records from the tables themselves and
-- refuses a record with a row in no digest, a digest with no witness, a sequence behind the rows, or any line
-- of verify_all.
CREATE FUNCTION audit.record_move(p_dump_key text, p_dump_sha256 bytea) RETURNS audit.chain_move
LANGUAGE plpgsql SET search_path = audit, pg_temp AS $$
DECLARE
    cur_epoch bigint;
    last_digest audit.digest;
    n_rows bigint;
    top_seq bigint;
    covered bigint;
    problems text;
    moved audit.chain_move;
BEGIN
    LOCK TABLE audit.event, audit.digest IN SHARE MODE;
    cur_epoch := audit.current_epoch();
    SELECT * INTO last_digest FROM audit.digest ORDER BY digest_no DESC LIMIT 1;
    IF NOT FOUND OR audit.digest_epoch(last_digest.digest_no) <> cur_epoch THEN
        RAISE EXCEPTION 'epoch % has no digest: nothing witnessed to move (root ADR-0584)', cur_epoch;
    END IF;
    SELECT count(*), max(e.seq) INTO n_rows, top_seq FROM audit.epoch_rows(cur_epoch) AS e;
    SELECT coalesce(sum(x.row_count), 0) INTO covered FROM audit.digest AS x
    WHERE audit.digest_epoch(x.digest_no) = cur_epoch;
    IF n_rows <> covered THEN
        RAISE EXCEPTION 'epoch % holds % rows and its digests cover %: make and witness a digest after the last write, then move',
            cur_epoch, n_rows, covered;
    END IF;
    IF EXISTS (SELECT FROM audit.digest AS x
               WHERE audit.digest_epoch(x.digest_no) = cur_epoch
                 AND NOT EXISTS (SELECT FROM audit.digest_witness AS w WHERE w.digest_no = x.digest_no)) THEN
        RAISE EXCEPTION 'a digest of epoch % has no witness yet: witness it, then move', cur_epoch;
    END IF;
    IF coalesce(pg_sequence_last_value(pg_get_serial_sequence('audit.event', 'seq')::regclass), 0) < top_seq THEN
        RAISE EXCEPTION 'the sequence of audit.event.seq is behind the moved rows (%): set it past them, then move',
            top_seq;
    END IF;
    SELECT string_agg(p, '; ') INTO problems FROM audit.verify_all() AS p;
    IF problems IS NOT NULL THEN
        RAISE EXCEPTION 'the record does not verify: %', problems;
    END IF;
    INSERT INTO audit.chain_move (move_no, last_digest_no, last_digest_sha256, last_seq, row_count, rows_sha256,
                                  dump_key, dump_sha256)
    VALUES (cur_epoch + 1, last_digest.digest_no, last_digest.digest_sha256, top_seq, n_rows,
            audit.rows_sha256(ARRAY(SELECT e FROM audit.epoch_rows(cur_epoch) AS e)), p_dump_key, p_dump_sha256)
    RETURNING * INTO moved;
    RETURN moved;
END;
$$;
REVOKE ALL ON FUNCTION audit.record_move(text, bytea) FROM PUBLIC;

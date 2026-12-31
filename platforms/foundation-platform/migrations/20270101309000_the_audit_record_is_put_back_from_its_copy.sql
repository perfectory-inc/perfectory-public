-- The audit record has a copy outside the database: each digest and the rows it covers, one object a digest, in the audit
-- bucket (contract audit.copy). A database put back to an earlier time gets from there what it lost.

-- One digest as its object holds it: its own text, then each row it covers, a line each. The first line hashes to the
-- digest's hash and the rest to its rows' hash.
CREATE FUNCTION audit.digest_object(p_digest_no bigint) RETURNS text
LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT audit.digest_text(d.digest_no, d.from_snapshot, d.to_snapshot, d.row_count, d.rows_sha256,
                             d.previous_digest_sha256) || E'\n'
        || coalesce((SELECT string_agg(audit.canon(e) || E'\n', '' ORDER BY e.seq)
                     FROM audit.rows_between(d.from_snapshot, d.to_snapshot, audit.digest_epoch(d.digest_no)) AS e), '')
    FROM audit.digest AS d WHERE d.digest_no = p_digest_no
$$;

-- Puts the next digest and its rows back from its object, and answers the rows that were not here. As the tables' owner,
-- in one transaction that ends with audit.record_move, which holds every row against every digest.
CREATE FUNCTION audit.take_back(p_key text, p_object text) RETURNS SETOF audit.event
LANGUAGE plpgsql SET search_path = audit, pg_temp AS $$
DECLARE
    said constant jsonb := split_part(p_object, E'\n', 1)::jsonb;
    its_no constant bigint := (said ->> 'digest_no')::bigint;
BEGIN
    -- A digest that starts from nothing after another began an epoch, so the epoch before it ends here again.
    IF its_no > 1 AND said ->> 'from_snapshot' IS NULL AND audit.digest_epoch(its_no - 1) = audit.current_epoch() THEN
        PERFORM audit.record_move(p_key, sha256(convert_to(p_object, 'UTF8')));
    END IF;
    RETURN QUERY
        INSERT INTO audit.event OVERRIDING SYSTEM VALUE
        SELECT kept.* FROM string_to_table(p_object, E'\n') WITH ORDINALITY AS line(text, number)
        CROSS JOIN LATERAL jsonb_populate_record(NULL::audit.event, line.text::jsonb) AS kept
        WHERE line.number > 1 AND line.text <> ''
        ON CONFLICT (seq) DO NOTHING
        RETURNING *;
    PERFORM setval(pg_get_serial_sequence('audit.event', 'seq'),
                   greatest((SELECT max(e.seq) FROM audit.event AS e),
                            pg_sequence_last_value(pg_get_serial_sequence('audit.event', 'seq')::regclass)));
    -- What the trigger asks of a new digest is of the database it was made in; record_move asks the rest of all.
    ALTER TABLE audit.digest DISABLE TRIGGER digest_follows;
    INSERT INTO audit.digest (digest_no, from_snapshot, to_snapshot, row_count, rows_sha256, previous_digest_sha256,
                              digest_sha256)
    VALUES (its_no, (said ->> 'from_snapshot')::pg_snapshot, (said ->> 'to_snapshot')::pg_snapshot,
            (said ->> 'row_count')::bigint, decode(said ->> 'rows_sha256', 'hex'),
            decode(said ->> 'previous_digest_sha256', 'hex'),
            sha256(convert_to(split_part(p_object, E'\n', 1), 'UTF8')));
    ALTER TABLE audit.digest ENABLE TRIGGER digest_follows;
END;
$$;
REVOKE ALL ON FUNCTION audit.take_back(text, text) FROM PUBLIC;

-- As it was, but a digest needs no public witness to be moved: one put back has none yet, and its locked copy says what
-- it was.
CREATE OR REPLACE FUNCTION audit.record_move(p_dump_key text, p_dump_sha256 bytea) RETURNS audit.chain_move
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
        RAISE EXCEPTION 'epoch % has no digest: nothing to move', cur_epoch;
    END IF;
    SELECT count(*), max(e.seq) INTO n_rows, top_seq FROM audit.epoch_rows(cur_epoch) AS e;
    SELECT coalesce(sum(x.row_count), 0) INTO covered FROM audit.digest AS x
    WHERE audit.digest_epoch(x.digest_no) = cur_epoch;
    IF n_rows <> covered THEN
        RAISE EXCEPTION 'epoch % holds % rows and its digests cover %: make a digest after the last write, then move',
            cur_epoch, n_rows, covered;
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

-- The staged rows of an editions table compared by whole list (root ADR-0540 §3): a group (`per`)
-- whose staged list is new or differs from the rows of its newest edition is appended whole, an
-- unchanged one appends nothing, so a group's newest edition is always its last read's list. It was
-- the Spark load's `changed_editions`, which compared the hashes of each group's rows; {moved} is the
-- crate's one fold of two sides (`row_fold::changed_keys_sql`): per group, the row count and the sum
-- of the rows' hashes, with nulls equal.
-- {current} is the contract's one newest-edition rule (`LakehouseTableContract::newest_edition_sql`)
-- over the table's rows of the groups {staged} holds: per group, the newest load of the edition with
-- the greatest maxima of `newest_first`; editions tied on them are both read, and the caller refuses
-- the load. It reads {source} inside a subquery: the caller names the table at its pinned head with
-- DuckDB's time travel clause, which takes no alias after it (2026-11-23: the first load onto a table
-- that already held editions failed on `... r`). This file reads no snapshot itself: the caller's
-- read is the one the maintenance contract declares (silver_changes.rs, snapshot_expiry.reader_pins).
-- Parameters: {current}, {staged}, {out}, {per_match} (`r.x IS NOT DISTINCT FROM s.x` per group
-- column), {moved} (the groups whose content differs between {staged} and {out}_current).
CREATE OR REPLACE TEMP TABLE {out}_current AS
{current};

CREATE OR REPLACE TEMP TABLE {out}_moved AS
{moved};

CREATE OR REPLACE TEMP TABLE {out} AS
SELECT s.* FROM {staged} s
WHERE EXISTS (SELECT 1 FROM {out}_moved r WHERE {per_match});

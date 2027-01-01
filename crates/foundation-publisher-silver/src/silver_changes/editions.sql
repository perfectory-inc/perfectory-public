-- The staged rows of an editions table compared by whole list: a group (`per`)
-- whose staged list is new or differs from the one a reader takes of the table is appended whole, an
-- unchanged one appends nothing, so a group's newest edition is always its last read's list. It was
-- the Spark load's `changed_editions`, which compared the hashes of each group's rows; {moved} is the
-- crate's one fold of two sides (`row_fold::changed_keys_sql`): per group, the row count and the sum
-- of the rows' hashes, with nulls equal.
-- A re-derivation reads old lists again: one whose group has a newer list ({superseded}, as in changed.sql) is not
-- appended once more under every new version.
-- Parameters: {current} (the newest list of each staged group at the pinned head, or a query of none), {staged}, {out},
-- {moved} (the groups whose content differs between {staged} and {out}_current), {group} (`c.x IS NOT DISTINCT
-- FROM s.x` per group column), {superseded} (a predicate over `s`).
CREATE OR REPLACE TEMP TABLE {out}_current AS {current};

CREATE OR REPLACE TEMP TABLE {out}_moved AS
{moved};

CREATE OR REPLACE TEMP TABLE {out} AS
SELECT s.* FROM {staged} s
WHERE EXISTS (SELECT 1 FROM {out}_moved c WHERE {group}) AND NOT {superseded};

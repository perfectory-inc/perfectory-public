-- The canonical complex row carries ILIS's level of the complex in its tree (sub_dan).
--
-- ILIS lists a complex's parts as complexes of their own: level 0 is a complex, 1 and 2 its parts,
-- whose areas add up to their complex's. A count of complexes counts level 0 or a row with no stated
-- level, never a complex and its parts beside it (coordinator 2026-12-18; the edge list reads the
-- same rule from gold.industrial_complex_profile.hierarchy_level). The column is the Gold value,
-- loaded unchanged; NULL is a complex ILIS states no level for.
ALTER TABLE catalog.industrial_complex
    ADD COLUMN hierarchy_level SMALLINT
        CONSTRAINT industrial_complex_hierarchy_level_one_digit
        CHECK (hierarchy_level BETWEEN 0 AND 9);

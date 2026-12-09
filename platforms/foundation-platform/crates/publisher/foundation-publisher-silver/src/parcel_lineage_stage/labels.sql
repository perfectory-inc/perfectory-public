-- One group's calibration labels (rules v3, root ADR-0113 2026-12-09 addendum): every measured pair of a
-- vanished parcel an official link names, with the share of it the later parcel covers; the pair is
-- right when the official link joins the same two parcels. The cut is calibrated on the labels of every
-- group of the edition pair (`calibration_cut.sql`), and `links.sql` counts the group's disagreements.
CREATE OR REPLACE TEMP TABLE geometry_labelled AS
SELECT o.old_pnu, o.new_pnu, o.shared_area / o.old_area AS cover,
       (o.old_pnu, o.new_pnu) IN (SELECT (predecessor_pnu, successor_pnu) FROM official_links) AS is_right
FROM shape_overlaps o
WHERE o.old_area > 0 AND o.shared_area > 0 AND o.old_pnu IN (SELECT predecessor_pnu FROM official_links);

-- The Foundation anchor import is gone (root ADR-0413): Foundation retired the parcel marker anchor
-- snapshot, and the listing marker tiles that read `parcel_marker_anchor` went in
-- 20261217225116. The webhook receiver that filled `foundation_platform_event_inbox` went with the
-- import: its other event (`gold_pointer.published.v1`) only wrote an inbox row nobody read.
--
-- Both tables held a copied read model and its import queue, never a source of truth. Their
-- constraints and indexes go with them. No function, trigger or view was made for them.

drop table foundation_platform_event_inbox;
drop table parcel_marker_anchor;

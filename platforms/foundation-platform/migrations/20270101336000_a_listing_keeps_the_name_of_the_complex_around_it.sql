-- The name of the industrial complex around a listing's first parcel, read with its id: a list says it, and its readers
-- open no list of complexes for it.
ALTER TABLE listing.listing ADD COLUMN enclosing_complex_name text;

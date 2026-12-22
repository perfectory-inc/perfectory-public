-- How often what anyone is shown of the listings has changed: the public list and the map's tiles carry it in their tag,
-- so an answer nothing changed is a 304 for one row's read and no query. Triggers move it, in the writer's transaction,
-- so it is never behind a change a reader can see: with each row of what is shown, and with the lane's writes of
-- where the parcels are.
CREATE TABLE listing.shown_change (
    only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    number bigint NOT NULL
);
INSERT INTO listing.shown_change (number) VALUES (0);

-- SECURITY DEFINER: whoever appends a version moves it by appending, and holds no right to write it.
CREATE FUNCTION listing.what_is_shown_changed() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
BEGIN
    UPDATE listing.shown_change SET number = number + 1;
    RETURN NULL;
END;
$$;
CREATE TRIGGER what_is_shown_changed AFTER INSERT OR UPDATE OR DELETE ON listing.shown_listing
    FOR EACH ROW EXECUTE FUNCTION listing.what_is_shown_changed();
CREATE TRIGGER what_is_shown_changed AFTER UPDATE ON listing.listing_place
    FOR EACH STATEMENT EXECUTE FUNCTION listing.what_is_shown_changed();

-- An answer about the listings that are out is the same answer until one of them changes, or whether its lister may have
-- one out does. Which answer it is has a name here: the editions of this table's rows, most often one. A transaction that
-- changes what is out adds its own row and takes the others away, so the name changes as that transaction commits, never
-- before what it changed is there to read. Of two at once neither waits: each leaves the rows the other takes away.
SET LOCAL lock_timeout = '10s';

CREATE TABLE listing.out_edition (
    changed_by xid8 PRIMARY KEY DEFAULT pg_current_xact_id(),
    -- Of its own, for a database put back from its copy counts its transactions from there again.
    edition uuid NOT NULL DEFAULT gen_random_uuid()
);
INSERT INTO listing.out_edition DEFAULT VALUES;

CREATE FUNCTION listing.what_is_out_changes() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = listing, pg_temp AS $$
BEGIN
    INSERT INTO listing.out_edition DEFAULT VALUES ON CONFLICT DO NOTHING;
    IF FOUND THEN
        DELETE FROM listing.out_edition WHERE changed_by IN (
            SELECT e.changed_by FROM listing.out_edition e
             WHERE e.changed_by <> pg_current_xact_id() FOR UPDATE OF e SKIP LOCKED);
    END IF;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION listing.what_is_out_changes() FROM PUBLIC;

-- Whether all a listing's row tells anyone but its lister is as it was. What no one else is told of is named here: what is
-- being changed, when its lister was asked of it, when its land was read. A column made later is told until it is named.
CREATE FUNCTION listing.told_alike(before listing.listing, after listing.listing) RETURNS boolean
LANGUAGE plpgsql IMMUTABLE PARALLEL SAFE AS $$
BEGIN
    after.version := before.version;
    after.revision := before.revision;
    after.revision_version := before.revision_version;
    after.updated_at := before.updated_at;
    after.ask_on := before.ask_on;
    after.asked_at := before.asked_at;
    after.place_read_at := before.place_read_at;
    after.place_reading := before.place_reading;
    after.place_edition := before.place_edition;
    after.photos_marked_version := before.photos_marked_version;
    RETURN after IS NOT DISTINCT FROM before;
END;
$$;
CREATE TRIGGER what_is_out_changes_by_a_new_listing AFTER INSERT ON listing.listing
    FOR EACH ROW WHEN (NEW.publication = 'published') EXECUTE FUNCTION listing.what_is_out_changes();
CREATE TRIGGER what_is_out_changes_by_a_listing AFTER UPDATE ON listing.listing
    FOR EACH ROW WHEN ((OLD.publication = 'published' OR NEW.publication = 'published') AND NOT listing.told_alike(OLD, NEW))
    EXECUTE FUNCTION listing.what_is_out_changes();
CREATE TRIGGER what_is_out_changes_by_a_listing_gone AFTER DELETE ON listing.listing
    FOR EACH ROW WHEN (OLD.publication = 'published') EXECUTE FUNCTION listing.what_is_out_changes();

-- Whether an office or a business may have a listing out, and the owner of one that is neither's (`member.acting_member`).
CREATE TRIGGER what_is_out_changes_by_an_organization AFTER UPDATE ON member.organization
    FOR EACH ROW WHEN ((OLD.standing = 'open', OLD.acting_from) IS DISTINCT FROM (NEW.standing = 'open', NEW.acting_from))
    EXECUTE FUNCTION listing.what_is_out_changes();
CREATE TRIGGER what_is_out_changes_by_a_member AFTER UPDATE ON member.member
    FOR EACH ROW WHEN ((OLD.version IS NULL, OLD.left_at, OLD.suspended_until)
                       IS DISTINCT FROM (NEW.version IS NULL, NEW.left_at, NEW.suspended_until))
    EXECUTE FUNCTION listing.what_is_out_changes();

-- No one writes that a suspension is over: an answer says until when it holds, by the next one to end.
CREATE INDEX member_suspended_until ON member.member (suspended_until) WHERE suspended_until IS NOT NULL;

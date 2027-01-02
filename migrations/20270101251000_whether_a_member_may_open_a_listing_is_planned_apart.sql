-- As `member.opens_to_seeker`: asked inside the query that lists what was sent for a request, `listing.contactable` made
-- the database hold 25 MB to plan it.

-- Whether a member may open a listing now.
CREATE FUNCTION member.may_open(member uuid, listing uuid) RETURNS boolean LANGUAGE plpgsql STABLE AS $$
BEGIN
    PERFORM FROM listing.contactable c WHERE c.listing_id = listing AND c.member_id = member;
    RETURN FOUND;
END
$$;

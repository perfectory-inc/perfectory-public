-- Each of these views asks, layer under layer, whether offices are open and what listings are shown. Spread into the query
-- that lists conversations they made the database hold some 85 MB to plan it, on every connection and for each of its
-- first plans, and a connection keeps most of what it once held. A PL/pgSQL function is planned apart from who calls it.

-- What `member.conversation_state` says of one conversation.
CREATE FUNCTION member.state_of(conversation uuid) RETURNS text LANGUAGE plpgsql STABLE AS $$
BEGIN
    RETURN (SELECT t.state FROM member.conversation_state t WHERE t.conversation_id = conversation);
END
$$;

-- Whether who looks for a place in a conversation may open a listing now.
CREATE FUNCTION member.opens_to_seeker(conversation uuid, listing uuid) RETURNS boolean LANGUAGE plpgsql STABLE AS $$
BEGIN
    PERFORM FROM listing.contactable x JOIN member.conversation_side y USING (member_id)
      WHERE x.listing_id = listing AND y.conversation_id = conversation AND y.side = 'seeker';
    RETURN FOUND;
END
$$;

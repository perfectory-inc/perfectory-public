-- What a member keeps an eye on and what they last answered to a terms version are one row each, kept by the triggers
-- below from the histories and written by no one else; a notification has the time it was read itself.
CREATE TABLE member.interest (
    member_id uuid NOT NULL,
    target_kind text NOT NULL,
    target_id text NOT NULL,
    version integer NOT NULL,
    active boolean NOT NULL,
    -- When they last took or dropped it.
    since timestamptz NOT NULL,
    PRIMARY KEY (member_id, target_kind, target_id),
    -- It goes with its history.
    FOREIGN KEY (member_id, target_kind, target_id, version)
        REFERENCES member.interest_version (member_id, target_kind, target_id, version) ON DELETE CASCADE
);

CREATE FUNCTION member.an_interest_is_its_newest_version() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    INSERT INTO member.interest AS now (member_id, target_kind, target_id, version, active, since)
    VALUES (NEW.member_id, NEW.target_kind, NEW.target_id, NEW.version, NEW.active, NEW.recorded_at)
    ON CONFLICT (member_id, target_kind, target_id) DO UPDATE
       SET version = excluded.version, active = excluded.active, since = excluded.since
     WHERE now.version < excluded.version;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION member.an_interest_is_its_newest_version() FROM PUBLIC;
CREATE TRIGGER an_interest_is_its_newest_version AFTER INSERT ON member.interest_version
    FOR EACH ROW EXECUTE FUNCTION member.an_interest_is_its_newest_version();
INSERT INTO member.interest (member_id, target_kind, target_id, version, active, since)
SELECT member_id, target_kind, target_id, version, active, recorded_at FROM member.interest_current;

CREATE TABLE member.consent_answer (
    member_id uuid NOT NULL,
    terms_id text NOT NULL REFERENCES member.consent_terms (terms_id),
    given boolean NOT NULL,
    recorded_at timestamptz NOT NULL,
    -- The answer itself, in the ledger; it goes with it.
    consent_id uuid NOT NULL UNIQUE REFERENCES member.consent (consent_id) ON DELETE CASCADE,
    PRIMARY KEY (member_id, terms_id)
);

CREATE FUNCTION member.a_members_last_answer_stands() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    INSERT INTO member.consent_answer AS now (member_id, terms_id, given, recorded_at, consent_id)
    VALUES (NEW.member_id, NEW.terms_id, NEW.given, NEW.recorded_at, NEW.consent_id)
    ON CONFLICT (member_id, terms_id) DO UPDATE
       SET given = excluded.given, recorded_at = excluded.recorded_at, consent_id = excluded.consent_id
     WHERE (now.recorded_at, now.consent_id) < (excluded.recorded_at, excluded.consent_id);
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION member.a_members_last_answer_stands() FROM PUBLIC;
CREATE TRIGGER a_members_last_answer_stands AFTER INSERT ON member.consent
    FOR EACH ROW EXECUTE FUNCTION member.a_members_last_answer_stands();
INSERT INTO member.consent_answer (member_id, terms_id, given, recorded_at, consent_id)
SELECT member_id, terms_id, given, recorded_at, consent_id FROM member.consent_current;

ALTER TABLE member.notification ADD COLUMN read_at timestamptz;
UPDATE member.notification n SET read_at = r.recorded_at
  FROM member.notification_read r WHERE r.notification_id = n.notification_id;
-- squawk-ignore require-concurrent-index-creation
CREATE INDEX notification_unread ON member.notification (member_id, recorded_at DESC) WHERE read_at IS NULL;

-- The release before this one marks one read by a row of notification_read.
CREATE FUNCTION member.a_read_notification_says_when() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    UPDATE member.notification SET read_at = NEW.recorded_at
     WHERE notification_id = NEW.notification_id AND read_at IS NULL;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION member.a_read_notification_says_when() FROM PUBLIC;
CREATE TRIGGER a_read_notification_says_when AFTER INSERT ON member.notification_read
    FOR EACH ROW EXECUTE FUNCTION member.a_read_notification_says_when();

-- What a notification tells of is a word of the member contract (Notification.kind and target_kind), which the
-- service's tests hold every one it writes to: a new word is no change of this table.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.notification DROP CONSTRAINT notification_kind_check;
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.notification DROP CONSTRAINT notification_target_kind_check;

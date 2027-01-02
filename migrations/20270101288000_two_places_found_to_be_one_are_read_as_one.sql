-- A place the registry found to be another's says here which, for the rows of this schema that name it: a claim's, a
-- paper's, a roster office's and an interest's keep the place they were given, and are read where it is now. The roster's
-- load writes it whole from the registry each time, the last place of a chain at once.
SET LOCAL lock_timeout = '10s';

CREATE TABLE member.place_redirect (
    place_id text PRIMARY KEY,
    redirect_to text NOT NULL,
    CONSTRAINT place_redirect_goes_elsewhere CHECK (redirect_to <> place_id)
);
CREATE INDEX place_redirect_to ON member.place_redirect (redirect_to);

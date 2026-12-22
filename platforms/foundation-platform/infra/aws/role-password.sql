-- Read before each bootstrap that makes logins. A login's password goes to the server as a bound value (psql \bind), never
-- in a statement's text: the server logs the text of a statement that is slow (contract database.logging), and the
-- views of past statements keep it. SHOW_CONTEXT never: a failed ALTER ROLE's context names its whole statement.
\set ON_ERROR_STOP on
\set SHOW_CONTEXT never
CREATE OR REPLACE FUNCTION pg_temp.set_password(login text, password text) RETURNS void LANGUAGE plpgsql
AS $$ BEGIN EXECUTE format('ALTER ROLE %I PASSWORD %L', login, password); END $$;


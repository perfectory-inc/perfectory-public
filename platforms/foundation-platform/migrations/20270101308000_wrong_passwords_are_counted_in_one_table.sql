-- member.password_try counts them now, and the release that counted here is gone. The rows were a minute's.
SET LOCAL lock_timeout = '10s';

-- squawk-ignore ban-drop-table -- no code reads or writes it since the release before this one.
DROP TABLE member.wrong_password;

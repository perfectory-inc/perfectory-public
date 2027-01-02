-- When someone last came in by the browser a row counts, on the login server's own pages: a row that has it is that
-- browser's own count. The daily erasure run deletes it a year after.
ALTER TABLE member.password_try ADD COLUMN came_in_at timestamptz;

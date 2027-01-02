-- A photo leaves with the last row that names it (20270101297000); the release in production calls none of the three it
-- replaced.
SET LOCAL lock_timeout = '10s';

-- squawk-ignore ban-drop-function
DROP FUNCTION listing.photos_past_retention(integer);
-- squawk-ignore ban-drop-function
DROP FUNCTION listing.photos_of_no_listing(uuid[]);
-- squawk-ignore ban-drop-function
DROP FUNCTION listing.photo_uploads_ended(uuid[]);

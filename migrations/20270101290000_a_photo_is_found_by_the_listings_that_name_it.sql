-- Each write of a listing anyone sees asks which listings anyone sees name its photos (photo::shown_photos): every such
-- listing's photos were read for it.
SET LOCAL lock_timeout = '10s';

CREATE INDEX listing_photo ON listing.listing USING gin ((body->'photos'))
    WHERE publication = 'published' AND visibility = 'public';

\set ON_ERROR_STOP on
SET session_replication_role = replica;
SELECT setseed(0.42);
BEGIN;
-- The roster of the country's offices, one load.
INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, office_name, status_code, status_name, loaded_by_load_id, representative_name, phone_number, jibun_address, road_address)
SELECT lpad((99000 + n % 250)::text, 5, '0'), lpad((99000 + n % 250)::text, 5, '0') || '-2026-' || lpad(n::text, 6, '0'), lpad((99000 + n % 250)::text, 5, '0') || '2026' || lpad(n::text, 6, '0'),
       '합성 중개 ' || n, '1', CASE WHEN n % 40 = 0 THEN '휴업' ELSE '영업중' END, 1, '합성 ' || n, '000-0000-0000', '합성시 합성구 합성동 ' || n, '합성시 합성로 ' || n
FROM generate_series(1, 110000) n;
-- Members: one for each organization, and as many who look alone.
INSERT INTO member.member (member_id, zitadel_sub, version, kind)
SELECT ('00000000-0000-7000-b000-' || lpad(to_hex(n), 12, '0'))::uuid, 'scale-' || n, 1, 'person' FROM generate_series(1, 14000) n;
INSERT INTO member.member_version (member_id, version, kind)
SELECT ('00000000-0000-7000-b000-' || lpad(to_hex(n), 12, '0'))::uuid, 1, 'person' FROM generate_series(1, 14000) n;
INSERT INTO member.organization (organization_id, kind, sigungu_code, registration_number)
SELECT ('00000000-0000-7000-9000-' || lpad(to_hex(n), 12, '0'))::uuid, 'brokerage', lpad((99000 + (n * 7) % 250)::text, 5, '0'), lpad((99000 + (n * 7) % 250)::text, 5, '0') || '-2026-' || lpad((n * 7)::text, 6, '0')
FROM generate_series(1, 4000) n;
INSERT INTO member.organization (organization_id, kind)
SELECT ('00000000-0000-7000-9000-' || lpad(to_hex(n), 12, '0'))::uuid, 'business' FROM generate_series(4001, 7000) n;
INSERT INTO member.workplace (registration_number, organization_id)
SELECT lpad(n::text, 10, '0'), ('00000000-0000-7000-9000-' || lpad(to_hex(n), 12, '0'))::uuid FROM generate_series(4001, 7000) n;
INSERT INTO member.workplace_standing (registration_number, standing)
SELECT lpad(n::text, 10, '0'), 'open' FROM generate_series(4001, 7000) n;
INSERT INTO member.membership (organization_id, member_id, kind, version, role, active, verified_through, joined_at)
SELECT ('00000000-0000-7000-9000-' || lpad(to_hex(n), 12, '0'))::uuid, ('00000000-0000-7000-b000-' || lpad(to_hex(n), 12, '0'))::uuid,
       CASE WHEN n <= 4000 THEN 'brokerage' ELSE 'business' END, 1, 'representative', true, CASE WHEN n <= 4000 THEN 'roster' ELSE 'nts' END, now()
FROM generate_series(1, 7000) n;
COMMIT;
-- :many published listings and four in ten more that are not.
BEGIN;
CREATE TEMP TABLE town AS SELECT t, 126.6 + random() * 2.7 AS lon, 34.9 + random() * 2.9 AS lat FROM generate_series(0, 149) t;
CREATE TEMP TABLE made AS
SELECT n, ('00000000-0000-7000-a000-' || lpad(to_hex(n), 12, '0'))::uuid AS id, n <= :many AS out,
       CASE WHEN random() < 0.7 THEN 1 + floor(4000 * random() ^ 2)::int ELSE 4001 + floor(3000 * random())::int END AS org,
       CASE WHEN random() < 0.5 THEN 'factory' WHEN random() < 0.6 THEN 'warehouse' ELSE 'land' END AS category,
       CASE WHEN random() < 0.6 THEN 'sale' ELSE 'lease' END AS deal, random() AS r1, random() AS r2, random() AS r3, random() AS r4, random() AS r5,
       floor(150 * random() ^ 2)::int AS t FROM generate_series(1, :many * 14 / 10) n;
INSERT INTO listing.listing (listing_id, version, publication, revision, published_version, closed_reason, organization_id, organization_kind, owner_member_id,
  visibility, place_id, pnu, now_at, point, address, land_category_codes, area_m2, floor_area_m2, zone_codes, price_per_m2, last_trade_month, has_building, place_read_at,
  filterable, body, published_at, updated_at, enclosing_complex_id, zone_name, built_year, ask_on, lapses_on)
SELECT m.id, 1, CASE WHEN out THEN 'published' WHEN n % 2 = 0 THEN 'closed' ELSE 'unpublished' END, CASE WHEN out OR n % 2 = 0 THEN 'none' ELSE 'draft' END, CASE WHEN out THEN 1 END,
  CASE WHEN NOT out AND n % 2 = 0 THEN 'withdrawn' END,
  ('00000000-0000-7000-9000-' || lpad(to_hex(org), 12, '0'))::uuid, CASE WHEN org <= 4000 THEN 'brokerage' ELSE 'business' END, ('00000000-0000-7000-b000-' || lpad(to_hex(org), 12, '0'))::uuid,
  CASE WHEN r5 < 0.9 THEN 'public' WHEN r5 < 0.97 THEN 'verified_business' ELSE 'private' END,
  '01S' || lpad(n::text, 23, '0'), '99999' || lpad((n % 400)::text, 5, '0') || '1' || lpad((n % 9000)::text, 4, '0') || '0000', ARRAY['01S' || lpad((n - n % 3)::text, 23, '0')],
  public.ST_SetSRID(public.ST_MakePoint(town.lon + (r1 + r2 - 1) * 0.06, town.lat + (r3 + r4 - 1) * 0.05), 4326), '합성시 합성구 합성동 ' || n, ARRAY[CASE WHEN r1 < 0.7 THEN '09' ELSE '08' END],
  200 + 20000 * r1 ^ 3, CASE WHEN category <> 'land' THEN 100 + 12000 * r2 ^ 3 END, ARRAY['UQ' || (111 + floor(r2 * 30))::int], 100000 + 3000000 * r3, 202001 + floor(r4 * 6)::int * 100, category <> 'land', now(),
  jsonb_strip_nulls(jsonb_build_object('category', category, 'deal_type', deal, 'transaction_method', CASE WHEN org <= 4000 THEN 'brokerage' ELSE 'direct' END,
    'sale_price_krw', CASE WHEN deal = 'sale' THEN floor(100000000 + 9000000000 * r3 ^ 2)::bigint END, 'deposit_krw', CASE WHEN deal = 'lease' THEN floor(5000000 + 300000000 * r3 ^ 2)::bigint END,
    'monthly_rent_krw', CASE WHEN deal = 'lease' THEN floor(500000 + 30000000 * r4 ^ 2)::bigint END, 'price_negotiable', r4 < 0.3, 'form', CASE WHEN category <> 'land' THEN CASE WHEN r5 < 0.8 THEN 'whole' ELSE 'unit_or_part' END END)),
  jsonb_build_object('scope', CASE WHEN category = 'land' THEN 'land_only' ELSE 'land_and_building' END, 'category', category, 'deal_type', deal, 'title', '합성 매물 ' || n,
    'description', (SELECT string_agg(md5(n::text || k), ' ') FROM generate_series(1, 25) k),
    'parcels', jsonb_build_array(jsonb_build_object('pnu', '99999' || lpad((n % 400)::text, 5, '0') || '1' || lpad((n % 9000)::text, 4, '0') || '0000', 'place_id', '01S' || lpad(n::text, 23, '0'))),
    'photos', (SELECT jsonb_agg('media/listing-photo/sha256/' || md5(n::text || 'p' || k) || md5(n::text || 'm' || k) || '.jpg') FROM generate_series(1, 8) k),
    'spaces', jsonb_build_array(jsonb_build_object('area_m2', 330, 'facilities', jsonb_build_object('power_kw', 100, 'industry_codes', jsonb_build_array('25', '28'))))),
  now() - (r1 * 400 || ' days')::interval, now() - (r1 * 200 || ' days')::interval, CASE WHEN r5 < 0.4 THEN 'SYN-' || town.t END, '일반공업지역', 1990 + floor(r2 * 35)::int, current_date + 30, CASE WHEN r5 > 0.98 THEN current_date - 1 END
FROM made m JOIN town USING (t);
INSERT INTO listing.listing_version (listing_id, version, updated_at, contract, publication, revision, closed_reason, organization_id, organization_kind, owner_member_id, body, published_at, written_as, action)
SELECT listing_id, 1, updated_at, 'v1', publication, revision, closed_reason, organization_id, organization_kind, owner_member_id, body, published_at, 'broker', 'create' FROM listing.listing WHERE listing_id::text LIKE '00000000-0000-7000-a000-%';
COMMIT;
ANALYZE;
-- Forty of them are the signed-in member's own.
WITH mine AS (UPDATE listing.listing SET organization_id = '00000000-0000-7000-8000-000000000003', organization_kind = 'business', owner_member_id = '00000000-0000-7000-8000-000000000001'
              WHERE listing_id IN (SELECT listing_id FROM listing.listing WHERE listing_id::text LIKE '00000000-0000-7000-a000-%' ORDER BY listing_id LIMIT 40) RETURNING listing_id)
UPDATE listing.listing_version v SET organization_id = '00000000-0000-7000-8000-000000000003', organization_kind = 'business', owner_member_id = '00000000-0000-7000-8000-000000000001'
FROM mine WHERE v.listing_id = mine.listing_id;
-- What the service has done for each by the time it rests: its land read, its photos marked for the version that is served.
UPDATE listing.listing l SET place_reading = 5, photos_marked_version = CASE WHEN l.publication = 'published' AND l.visibility = 'public'
  AND CASE WHEN l.organization_id IS NOT NULL THEN EXISTS (SELECT true FROM member.organization_open o WHERE o.organization_id = l.organization_id)
           ELSE l.owner_member_id IS NULL OR EXISTS (SELECT true FROM member.acting_member a WHERE a.member_id = l.owner_member_id) END
  AND (l.contract_ends_on IS NULL OR l.contract_ends_on >= listing.today()) AND (l.lapses_on IS NULL OR l.lapses_on >= listing.today()) THEN l.published_version END
WHERE listing_id::text LIKE '00000000-0000-7000-a000-%';
VACUUM (FULL, ANALYZE) listing.listing;
SELECT count(*) AS listings, count(photos_marked_version) AS seen_by_everyone FROM listing.listing;
-- No trigger ran: each organization's row says whether it is open once it is asked to.
RESET session_replication_role;
SELECT member.keep_standing(ARRAY(SELECT organization_id FROM member.organization)) \g /dev/null
VACUUM ANALYZE;

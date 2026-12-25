-- 카탈로그가 등록부 열쇠에 주는 UUIDv8(`catalog-domain`). 열쇠를 해시한 앞 16바이트에 판 8과 RFC 4122 변형을 적는다.
CREATE OR REPLACE TEMP MACRO catalog_id(kind, register_key) AS list_transform(
  [sha256('perfectory.catalog.' || kind || '.v1' || chr(0) || register_key)],
  lambda digest: substr(digest, 1, 8) || '-' || substr(digest, 9, 4) || '-8' || substr(digest, 14, 3) || '-'
  || lower(printf('%x', (CAST('0x' || substr(digest, 17, 1) AS INTEGER) & 3) + 8)) || substr(digest, 18, 3)
  || '-' || substr(digest, 21, 12)
)[1];

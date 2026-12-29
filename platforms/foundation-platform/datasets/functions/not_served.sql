-- 앞문이 사진 자리(media/display/)에서 내지 않는 파일인가. 문서에 실으면 눌러도 열리지 않는다. 그 자리에서는 그림만 나가고 서류는 나가지 않는다.
-- 나가지 않는 그림은 앞문의 목록에 있다. 파일 이름인 해시를 한 번 더 SHA-256 한 앞 열두 글자다.
CREATE OR REPLACE TEMP MACRO not_served(file, media_format) AS
  media_format NOT IN ('jpg', 'png', 'gif', 'webp', 'avif')
  OR left(sha256(file), 12) IN (SELECT unnest(CAST(@unserved_files@ -> '$.files' AS VARCHAR[])));

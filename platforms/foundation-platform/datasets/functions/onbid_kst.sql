-- 온비드의 시각. 한국 시각을 12자리(yyyyMMddHHmm)나 14자리로 적고, 그 밖의 글이나 없는 시각은 NULL 이다. 자릿수로 읽는다:
-- 형식으로 읽으면 12자리의 분 둘째 자리를 초로 읽는다(09:30 이 09:03:00 이 된다). `text` 는 원천이 적은 글이다.
CREATE OR REPLACE TEMP MACRO onbid_kst(v) AS {'value':
  to_timestamp(epoch(TRY_CAST(
    CASE WHEN regexp_full_match(onbid_or_blank(v), '[0-9]{12}|[0-9]{14}') THEN
      regexp_replace(rpad(onbid_or_blank(v), 14, '0'),
                     '^(....)(..)(..)(..)(..)(..)$', '\1-\2-\3 \4:\5:\6')
    END AS TIMESTAMP)) - 32400), 'text': nullif(onbid_or_blank(v), '')};

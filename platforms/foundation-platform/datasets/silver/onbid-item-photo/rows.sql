-- 온비드 물건의 사진·감정평가서·첨부. 파일은 물건의 것이라 같은 물건의 같은 해시는 한 줄이고, 뒤에 온 것이 남는다.
WITH media AS (
  -- 원천 계약의 `media.fields` 가 미디어라고 적은 칸과 그 종류. 수집기는 '|' 로 이은 칸 옆에 <칸>Media 를, 썸네일 옆에 <칸>Original 을 적는다.
  SELECT row_number() OVER (ORDER BY kind_order, list_position(['potoUrlList', 'apslEvlClgList', 'atchFileList'], field) NULLS LAST, field)
           AS field_order,
         field || suffix AS field, media_kind
  FROM (
    SELECT 1 AS kind_order, '' AS suffix, unnest(map_entries(json_transform(json_extract(document, '$.media.fields.list'), '"MAP(VARCHAR, VARCHAR)"')), recursive := true) FROM onbid
    UNION ALL
    SELECT 2, 'Media', unnest(map_entries(json_transform(json_extract(document, '$.media.fields.pipe'), '"MAP(VARCHAR, VARCHAR)"')), recursive := true) FROM onbid
    UNION ALL
    SELECT 3, 'Original', key, json_extract_string(value, '$.media_kind') FROM (
      SELECT unnest(map_entries(json_transform(json_extract(document, '$.media.fields.originals'), '"MAP(VARCHAR, JSON)"')), recursive := true) FROM onbid)
  ) AS named(kind_order, suffix, field, media_kind)
  WHERE NOT starts_with(field, '$')
), items AS (
  SELECT line_number, ordinal, item,
         CASE WHEN py_text(item['cltrMngNo']) IS NULL OR onbid_whole(item['pbctCdtnNo']).value IS NULL
              THEN error('줄 ' || line_number || ': cltrMngNo 나 pbctCdtnNo 가 없는 물건') ELSE py_text(item['cltrMngNo']) END AS cltr_mng_no,
         onbid_whole(item['pbctCdtnNo']).value AS pbct_cdtn_no
  FROM (SELECT line_number, unnest(onbid_items(onbid_answer(http_status, body)), max_depth := 2) FROM answers)
), files AS (
  SELECT items.* EXCLUDE (item), field_order, media_kind,
         unnest(list_transform(json_extract(item[field], '$[*]'), lambda file, place: {'file': file, 'place': place}), max_depth := 2)
  FROM items, media
  WHERE json_type(item[field]) = 'ARRAY'
)
SELECT cltr_mng_no, pbct_cdtn_no,
  py_text(json_extract(file, '$.sha256')) AS sha256,
  media_kind,
  -- 원본은 제 썸네일의 차례를 갖고 온다. 나머지는 목록에 놓인 차례다.
  CASE WHEN list_contains(json_keys(file), 'sequence') THEN onbid_whole(json_extract(file, '$.sequence')).value ELSE place - 1 END AS sequence,
  py_text(json_extract(file, '$.apslEvlOrgNm')) AS title,
  py_text(json_extract(file, '$.media_format')) AS media_format,
  onbid_whole(json_extract(file, '$.size_bytes')) AS size_bytes,
  line_number AS source_line_number
FROM files
-- 받지 못한 파일에는 해시가 없다.
WHERE json_type(file) = 'OBJECT' AND sha256 IS NOT NULL
QUALIFY row_number() OVER (PARTITION BY cltr_mng_no, sha256 ORDER BY line_number DESC, ordinal DESC, field_order DESC, place DESC) = 1

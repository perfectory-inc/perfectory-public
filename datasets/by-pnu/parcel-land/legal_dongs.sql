-- 지금 있는 법정동마다 이름. 폐지된 코드와 이름이 빈 코드는 빠진다.
SELECT region_cd AS legal_dong_code, to_json({
  'name': trim(full_name, ' '),
  'lowest_name': nullif(trim(lowest_name, ' '), '')
})::VARCHAR AS legal_dong_json
FROM source
WHERE status = '존재' AND trim(full_name, ' ') <> ''

-- 법정동 코드마다 이름. 없어진 코드도 제 이름을 갖는다: 지적도의 새 판이 등록될 때까지 필지는 옛 번호로 서 있다.
SELECT region_cd AS legal_dong_code, to_json({
  'name': trim(full_name, ' '),
  'lowest_name': nullif(trim(lowest_name, ' '), '')
})::VARCHAR AS legal_dong_json
FROM source
WHERE trim(full_name, ' ') <> ''

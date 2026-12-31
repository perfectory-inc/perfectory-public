-- 땅마다 대지권등록부에 적힌 대지권의 수. 안 적은 이름과 빈 이름은 같은 이름이다.
SELECT place_id, count(*) AS total
FROM (
  SELECT DISTINCT
    place_id,
    right_serial_no,
    coalesce(dong_name, ''),
    coalesce(floor_name, ''),
    coalesce(ho_name, ''),
    coalesce(room_name, '')
  FROM land_rights
)
GROUP BY place_id

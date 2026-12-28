-- 대장 카드가 적은 연면적. 0 은 안 적은 것이고, 층마다 10만㎡ 와 건축면적의 열 배를 모두 넘는 값은 소수점이 빠진 것이라 비운다.
-- 지하는 건축면적보다 넓게 파기도 해 열 배까지 받는다.
CREATE OR REPLACE TEMP MACRO stated_floor_area(area_m2, building_area_m2, floors) AS CASE
  WHEN area_m2 > 0 AND area_m2 <= greatest(floors, 1) * greatest(100000, 10 * building_area_m2)
    THEN CAST(area_m2 AS DOUBLE)
END;

-- 대장이 두 번 적은 호실의 사본인지: 땅·동·층·호·전용면적이 같은 줄이 건물에 이어져 있는데 이 줄은 이어지지 않았다.
-- 호 이름이 없으면 같은 호실인지 알 수 없어 둘 다 둔다.
CREATE OR REPLACE TEMP MACRO written_twice(unit) AS
  unit.register_pk IS NULL
  AND unit.ho_name IS NOT NULL
  AND bool_or(unit.register_pk IS NOT NULL) OVER (
    PARTITION BY unit.place_id, unit.dong_name, unit.floor_label, unit.ho_name, unit.exclusive_area_m2
  );

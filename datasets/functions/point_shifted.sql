-- 적힌 값이, 같은 것을 말하는 다른 공식 값의 10의 거듭제곱 배인지: 소수점을 잘못 찍은 것이다.
-- 대장은 소수 둘째 자리까지 적으니, 그 자리로 반올림해 꼭 같을 때만이다.
CREATE OR REPLACE TEMP MACRO point_shifted(stated, counted) AS CASE
  WHEN stated > 0 AND round(counted, 2) > 0
    THEN round(log10(stated / counted)) <> 0
      AND round(stated / pow(10, round(log10(stated / counted))), 2) = round(CAST(counted AS DOUBLE), 2)
END;

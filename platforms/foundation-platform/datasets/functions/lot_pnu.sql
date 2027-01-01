-- lot_of 가 읽은 지번이 그 법정동에서 가리키는 필지고유번호 열아홉 자리. 본번은 1부터 네 자리까지, 부번도 네 자리까지고, 벗어나면 NULL 이다.
CREATE OR REPLACE TEMP MACRO lot_pnu(dong, lot) AS
  dong || list_transform([lot], lambda of:
    CASE WHEN of.main BETWEEN 1 AND 9999 AND of.sub BETWEEN 0 AND 9999
         THEN CASE WHEN of.mountain THEN '2' ELSE '1' END || lpad(CAST(of.main AS VARCHAR), 4, '0') || lpad(CAST(of.sub AS VARCHAR), 4, '0')
    END)[1];

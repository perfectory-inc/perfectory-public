-- 원천은 물건 이름의 맨 앞에 주소를 적는다.
SELECT cltr_mng_no, pbct_cdtn_no, onbid_pnu(to_json(ltno_pnu_raw)) AS code, [item_name] AS addresses
FROM rows

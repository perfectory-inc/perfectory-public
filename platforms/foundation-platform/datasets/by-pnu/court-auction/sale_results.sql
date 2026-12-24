-- 매각결과마다 한 줄. 번호가 바뀐 필지의 결과는 그 필지가 지금 서 있는 번호에 싣는다.
-- 문서의 칸은 이름 순이다. 차례를 바꾸면 내용이 같은 문서도 지문이 달라져 모두 다시 쓰인다.
WITH placed AS (
  SELECT
    sales.* REPLACE (coalesce(official_pnu, sales.pnu) AS pnu),
    CASE WHEN official_pnu IS NOT NULL THEN 'lineage:official' END AS attached_via
  FROM sales LEFT JOIN relabelled ON relabelled.pnu = sales.pnu
  WHERE sales.pnu IS NOT NULL
)
SELECT
  placed.pnu,
  placed.sale_date,
  placed.court_office_code,
  placed.case_no,
  placed.property_seq,
  placed.item_seq,
  to_json({
    'appraisal_amount_krw': placed.appraisal_amount_krw,
    'attached_via': placed.attached_via,
    'building_name': placed.building_name,
    'case_no': placed.case_no,
    'court_name': placed.court_name,
    'court_office_code': placed.court_office_code,
    'department_name': placed.department_name,
    'failed_bid_count': placed.failed_bid_count,
    'item_seq': placed.item_seq,
    'item_status_code': placed.item_status_code,
    'minimum_bid_price_krw': placed.minimum_bid_price_krw,
    'print_address_raw': placed.print_address_raw,
    'property_seq': placed.property_seq,
    'sale_amount_krw': placed.sale_amount_krw,
    'sale_date': placed.sale_date,
    'sale_decision_date': placed.sale_decision_date,
    'usage_lcls_code': placed.usage_lcls_code,
    'usage_mcls_code': placed.usage_mcls_code,
    'usage_scls_code': placed.usage_scls_code,
    'user_case_no': placed.user_case_no
  })::VARCHAR AS entry_json
FROM placed

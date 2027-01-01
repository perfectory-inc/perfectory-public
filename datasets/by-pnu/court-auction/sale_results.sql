-- 매각결과마다 한 줄. 지금 싣지 않는 사건의 것은 뺀다.
-- 문서의 칸은 이름 순이다. 차례를 바꾸면 내용이 같은 문서도 지문이 달라져 모두 다시 쓰인다.
SELECT
  sales.pnu,
  sales.sale_date,
  sales.court_office_code,
  sales.case_no,
  sales.property_seq,
  sales.item_seq,
  to_json({
    'appraisal_amount_krw': sales.appraisal_amount_krw,
    'building_name': sales.building_name,
    'case_no': sales.case_no,
    'court_name': sales.court_name,
    'court_office_code': sales.court_office_code,
    'department_name': sales.department_name,
    'failed_bid_count': sales.failed_bid_count,
    'item_seq': sales.item_seq,
    'item_status_code': sales.item_status_code,
    'minimum_bid_price_krw': sales.minimum_bid_price_krw,
    'print_address_raw': sales.print_address_raw,
    'property_seq': sales.property_seq,
    'sale_amount_krw': sales.sale_amount_krw,
    'sale_date': sales.sale_date,
    'sale_decision_date': sales.sale_decision_date,
    'usage_lcls_code': sales.usage_lcls_code,
    'usage_mcls_code': sales.usage_mcls_code,
    'usage_scls_code': sales.usage_scls_code,
    'user_case_no': sales.user_case_no
  })::VARCHAR AS entry_json
FROM sales ANTI JOIN (SELECT court_office_code, case_no FROM closings WHERE kind = 'case') USING (court_office_code, case_no)

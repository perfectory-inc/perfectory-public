-- 매각결과마다 한 줄. 지금 싣지 않는 사건의 것은 뺀다.
SELECT
  pnu,
  sale_date,
  court_office_code,
  case_no,
  property_seq,
  item_seq,
  {
    'court_office_code': court_office_code,
    'case_no': case_no,
    'user_case_no': user_case_no,
    'property_seq': property_seq,
    'court_name': court_name,
    'department_name': department_name,
    'building_name': building_name,
    'print_address_raw': print_address_raw,
    'appraisal_amount_krw': nullif(appraisal_amount_krw, 0),
    'minimum_bid_price_krw': nullif(minimum_bid_price_krw, 0),
    'sale_amount_krw': nullif(sale_amount_krw, 0),
    'sale_date': sale_date,
    'failed_bid_count': failed_bid_count
  } AS sale
FROM sales ANTI JOIN (SELECT court_office_code, case_no FROM closings WHERE kind = 'case') USING (court_office_code, case_no)

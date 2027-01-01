SELECT * EXCLUDE (item, line_number),
  line_number AS source_line_number
FROM (
  SELECT line_number, item, unnest(court_search_item(item))
  FROM (SELECT line_number, unnest(court_search(http_status, body).dlt_srchResult) AS item FROM answers)
)

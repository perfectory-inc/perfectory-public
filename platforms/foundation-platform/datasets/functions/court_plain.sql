-- 매각공고의 HTML 글을 줄글로(html_plain). 줄마다 빈칸을 하나로 줄이고, 빈 줄은 뺀다.
CREATE OR REPLACE TEMP MACRO court_plain(v) AS
  nullif(array_to_string(list_filter(list_transform(string_split_regex(html_plain(py_text(v)), '\r?\n'),
    lambda p: trim(regexp_replace(p, '[' || py_ws() || ']+', ' ', 'g'), py_ws())), lambda p: p <> ''), chr(10)), '');

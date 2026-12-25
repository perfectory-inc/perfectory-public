-- 매각공고의 HTML 글을 줄글로. `<br>` 마다 줄을 바꾸고, 다른 표시는 빼고, 줄마다 빈칸을 하나로 줄이고, 빈 줄은 뺀다.
CREATE OR REPLACE TEMP MACRO court_plain(v) AS
  nullif(trim(array_to_string(list_filter(list_transform(
    regexp_split_to_array(py_text(v), '(?i)</?br[' || py_ws() || ']*/?>|\r?\n'),
    lambda p: trim(regexp_replace(regexp_replace(p, '<[^>]+>', ' ', 'g'), '[' || py_ws() || ']+', ' ', 'g'), py_ws())),
    lambda p: p <> ''), chr(10)), py_ws()), '');

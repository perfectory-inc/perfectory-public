-- 원천이 HTML 로 적은 글을 줄글로. 줄과 문단이 끝나는 표시마다 줄을 바꾸고, 다른 표시는 빼고, 감싼 기호(`&lt;`)를 글자로 푼다.
-- HTML 의 이름인 것만 표시다: `<제시외 건물>` 이나 `<A동>` 은 글이다. 기호를 두 번 감싼 글이 있어 두 번 푼다.
CREATE OR REPLACE TEMP MACRO html_plain(said) AS
  nullif(trim(list_reduce(
    [regexp_replace(regexp_replace(regexp_replace(said,
      '(?i)</?br(?:[\s/][^>]*)?>|</(?:p|div|tr|li|h[1-6])>', chr(10), 'g'), '(?i)</t[dh]>', ' ', 'g'),
      '(?i)</?(?:a|b|center|col|colgroup|div|em|font|h[1-6]|hr|i|img|li|o:p|ol|p|s|span|strong|sub|sup|table|tbody|td|tfoot|th|thead|tr|u|ul)(?:[\s/][^>]*)?>',
      '', 'g'), '', ''],
    lambda text, again: replace(list_reduce(list_concat([text],
        -- provider_text.rs 가 푸는 이름과 그 글자. `&amp;` 는 맨 뒤에 풀어야 한 번에 두 겹이 풀리지 않는다.
        ['lt<', 'gt>', 'quot"', 'apos''', 'nbsp ', 'middot·', 'ldquo“', 'rdquo”', 'lsquo‘', 'rsquo’', 'sim∼'],
        list_filter(list_transform(list_distinct(regexp_extract_all(text, '&(#[0-9]{2,6});', 1)),
          lambda number: number || try(chr(CAST(number[2:] AS INTEGER)))), lambda number: number IS NOT NULL)),
      lambda part, one: replace(part, concat('&', left(one, -1), ';'), right(one, 1))), '&amp;', '&')
  ), concat(' ', chr(10))), '');

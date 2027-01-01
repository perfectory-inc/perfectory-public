-- 글에서 사람의 번호를 가린다. 아는 모양을 가리고, 끝으로 무엇인지 모르는 긴 숫자를 모두 가린다: 처음 보는 모양도 새지 않는다.
CREATE OR REPLACE TEMP MACRO personal_numbers_hidden(said) AS digits_hidden(
  known_numbers_hidden(said),
  @personal_data@ ->> '$.long.shape',
  array_to_string(@personal_data@ ->> '$.long.kept[*].shape', '|'),
  @personal_data@ ->> '$.long.never'
);

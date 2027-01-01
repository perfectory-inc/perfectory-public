/** `useTranslations` 가 주는 것. 어느 이름공간의 것이든 받아요. */
interface Translator {
  (key: never, values?: never): string;
  has(key: never): boolean;
}

/** 서버가 준 값으로 만든 이름의 글. 그 이름의 글이 없으면 undefined 예요. */
export function wordOf(
  t: Translator,
  name: string,
  values?: Readonly<Record<string, string | number>>,
): string | undefined {
  const key = name as never;
  return t.has(key) ? t(key, values as never) : undefined;
}

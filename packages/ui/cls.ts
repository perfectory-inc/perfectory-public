import type { ClassName } from "./generated/names";

type Options = Record<string, string | boolean | undefined>;
type ClassOf<Part extends string, Key, Value> = Key extends string
  ? Value extends string
    ? `${Part}--${Key}-${Value}`
    : Value extends true
      ? `${Part}--${Key}`
      : never
  : never;
type Known<Part extends string, O> = {
  [Key in keyof O]: ClassOf<Part, Key, O[Key]> extends ClassName ? O[Key] : never;
};

/**
 * 부품의 클래스 이름. 부품의 CSS 에 없는 값을 고르면 타입이 막는다.
 * `state` 는 React Aria 가 알려 주는 상태다: 켜진 것이 `is-pressed`, `is-disabled` 같은 이름으로 붙는다.
 */
export function cls<Part extends ClassName, const O extends Options>(
  part: Part,
  options?: O & Known<Part, O>,
  state: object = {},
): string {
  const list: string[] = [part];
  for (const [key, value] of Object.entries<string | boolean | undefined>(options ?? {})) {
    if (value) list.push(value === true ? `${part}--${key}` : `${part}--${key}-${value}`);
  }
  for (const [key, on] of Object.entries(state)) {
    if (on === true) list.push(key.replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`));
  }
  return list.join(" ");
}

"use client";

import { type ChangeEvent, useLayoutEffect, useRef } from "react";
import { Input } from "react-aria-components/Input";
import { Text } from "react-aria-components/Text";
import { cls } from "../cls";
import type { FieldCheck } from "./FieldNote";
import { Field, FieldBox } from "./TextField";
import { useWritten } from "./written";

/** 안전하게 셀 수 있는 자릿수. */
const LONGEST = 14;
const digitsOf = (text: string) => text.replace(/\D/g, "");

export type AmountFieldProps = FieldCheck & {
  label: string;
  value: number | undefined;
  onChange: (value: number | undefined) => void;
  unit?: string;
  /** 적은 값을 읽는 말: `38억 5,000만원`. 0 을 잘못 센 것을 알아챈다. */
  say: (value: number) => string;
  required?: boolean;
  /** `m` 은 다른 칸들 사이의 금액: 그 칸들과 높이가 같다. */
  size?: "m" | "xl";
};

/** 큰 금액을 적는 칸. 치는 대로 세 자리마다 쉼표가 들어가고, 읽는 말이 밑에 나온다. */
export function AmountField({
  label,
  value,
  onChange,
  unit = "원",
  say,
  size = "xl",
  ...field
}: AmountFieldProps) {
  const input = useRef<HTMLInputElement>(null);
  /** 고친 뒤에 커서 오른쪽에 남아 있을 숫자의 수. 쉼표가 늘거나 줄어도 커서는 그 숫자 곁에 있는다. */
  const right = useRef<number>(null);
  const shown = value === undefined ? "" : value.toLocaleString("ko-KR");

  const take = (digits: string) => onChange(digits ? Number(digits) : undefined);
  useWritten(input, shown, (written) => take(digitsOf(written).slice(0, LONGEST)));

  const change = ({ target, nativeEvent }: ChangeEvent<HTMLInputElement>) => {
    const caret = target.selectionEnd ?? target.value.length;
    let before = digitsOf(target.value.slice(0, caret));
    let after = digitsOf(target.value.slice(caret));
    // 쉼표만 지웠으면 그 곁의 숫자를 지운 것이다: Backspace 는 앞, Delete 는 뒤.
    if (before + after === digitsOf(shown) && target.value.length < shown.length) {
      if ((nativeEvent as InputEvent).inputType === "deleteContentForward") after = after.slice(1);
      else before = before.slice(0, -1);
    }
    const digits = (before + after).slice(0, LONGEST);
    right.current = after.length;
    take(digits);
  };
  useLayoutEffect(() => {
    if (right.current === null || !input.current) return;
    let at = shown.length;
    for (let left = right.current; left > 0 && at > 0; at -= 1)
      if (/\d/.test(shown[at - 1] ?? "")) left -= 1;
    if (shown[at - 1] === ",") at -= 1;
    input.current.setSelectionRange(at, at);
    right.current = null;
  });

  return (
    <Field {...field} label={label} value={shown} onChange={() => undefined}>
      <FieldBox size={size}>
        <Input
          ref={input}
          inputMode="numeric"
          onChange={change}
          className={cls("text-field__input", { amount: size === "xl" })}
        />
        <span className="text-field__unit">{unit}</span>
      </FieldBox>
      {value === undefined ? null : (
        <Text slot="description" className="text-field__say">
          {say(value)}
        </Text>
      )}
    </Field>
  );
}

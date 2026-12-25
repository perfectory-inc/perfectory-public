"use client";

import { type FieldControl, Input } from "@gongzzang/ui";
import type { Ref } from "react";

/** Digits a number holds exactly. */
const MOST_DIGITS = 15;

const digitsOf = (text: string): string => text.replace(/\D/g, "");

/** `text` (what was typed, the caret after `caret` characters) as a won amount: its commas and where the caret goes. */
export function typedAmount(
  text: string,
  caret: number,
): { amount: number | null; shown: string; caret: number } {
  const digits = digitsOf(text).slice(0, MOST_DIGITS);
  if (digits === "") return { amount: null, shown: "", caret: 0 };
  const amount = Number(digits);
  const shown = amount.toLocaleString("ko-KR");
  // The caret stays after as many digits as it was, counted from the end: leading zeros drop out.
  let after = digitsOf(text.slice(caret)).length;
  let at = shown.length;
  while (after > 0 && at > 0) {
    at -= 1;
    if (shown[at] !== ",") after -= 1;
  }
  // Before a comma, not behind it: Backspace there would only take the comma, which comes back.
  if (shown[at - 1] === ",") at -= 1;
  return { amount, shown, caret: at };
}

/** A won amount, its commas written as it is typed, on a phone's number pad. */
export function AmountInput({
  control,
  value,
  onChange,
  onBlur,
  inputRef,
}: {
  control: FieldControl;
  value: number | null;
  onChange: (value: number | null) => void;
  onBlur: () => void;
  inputRef: Ref<HTMLInputElement>;
}): React.ReactElement {
  return (
    <Input
      ref={inputRef}
      {...control}
      type="text"
      inputMode="numeric"
      autoComplete="off"
      value={value === null ? "" : value.toLocaleString("ko-KR")}
      onBlur={onBlur}
      onChange={(event) => {
        const input = event.target;
        const typed = typedAmount(input.value, input.selectionStart ?? input.value.length);
        // Written here, not by the render: React would put the caret at the end.
        input.value = typed.shown;
        input.setSelectionRange(typed.caret, typed.caret);
        onChange(typed.amount);
      }}
    />
  );
}

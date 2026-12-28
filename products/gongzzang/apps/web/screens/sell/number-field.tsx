/** @jsxImportSource @perfectory/ui */
"use client";

import { TextField } from "@perfectory/ui";
import { useState } from "react";

const numberOf = (text: string): number | null => {
  const read = Number.parseFloat(text);
  return Number.isFinite(read) ? read : null;
};

/** 짧은 수를 적는 칸. 「8.」까지 적은 동안에도 적은 그대로 보여요. */
export function NumberField({
  label,
  unit,
  whole = false,
  value,
  onChange,
  check,
}: {
  readonly label: string;
  readonly unit?: string | undefined;
  /** 소수가 없는 수. */
  readonly whole?: boolean;
  readonly value: number | undefined;
  readonly onChange: (value: number | null) => void;
  /** 이대로는 안 되는 이유. */
  readonly check?: string | undefined;
}): React.ReactElement {
  const [typed, setTyped] = useState(String(value ?? ""));
  // 다른 데서 값을 바꾸면(「앞 건물과 같게」) 그 값을 보여요.
  const text = (numberOf(typed) ?? undefined) === value ? typed : String(value ?? "");
  return (
    <TextField
      label={label}
      {...(unit && { unit })}
      {...(check && { check })}
      inputMode={whole ? "numeric" : "decimal"}
      value={text}
      onChange={(next) => {
        const [head = "", ...tail] = next.replace(/[^\d.]/g, "").split(".");
        const kept = whole || tail.length === 0 ? head : `${head}.${tail.join("")}`;
        setTyped(kept);
        onChange(numberOf(kept));
      }}
    />
  );
}

/** 「층고 (m)」을 이름과 단위로. */
export function unitOf(label: string): { readonly name: string; readonly unit?: string } {
  const [, name, unit] = /^(.*?)\s*\(([^)]+)\)$/.exec(label) ?? [];
  return name && unit ? { name, unit } : { name: label };
}

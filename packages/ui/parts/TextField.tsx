"use client";

import { type ReactNode, useEffect, useRef, useState } from "react";
import { Button } from "react-aria-components/Button";
import { Group } from "react-aria-components/Group";
import { Input } from "react-aria-components/Input";
import { Label } from "react-aria-components/Label";
import { TextArea } from "react-aria-components/TextArea";
import { TextField as Base } from "react-aria-components/TextField";
import { cls } from "../cls";
import { checked, type FieldCheck, FieldNote } from "./FieldNote";

export type MultilineTextFieldProps = FieldCheck & {
  label: string;
  /** 무엇을 적고 누가 보는지. */
  help?: string;
  value: string;
  onChange: (value: string) => void;
  /** 빈 채로 할 일을 누르면 적어 달라고 한다. 더 할 말이 있으면 `check` 로 준다. */
  required?: boolean;
  maxLength?: number;
};

export type TextFieldProps = MultilineTextFieldProps & {
  /** 휴대폰에서 어떤 자판을 띄울지. */
  inputMode?: "text" | "numeric" | "decimal" | "tel" | "email";
  size?: "m" | "l";
  /** 칸 안 오른쪽 끝의 단위: `m`, `kW`. */
  unit?: string;
  /** 이름은 왼쪽, 짧은 칸은 오른쪽 끝. 짧은 수가 줄줄이 있을 때. */
  row?: boolean;
  /** 비밀번호. 「보기」를 눌러야 보인다. */
  secret?: boolean;
  /** 브라우저가 채워 줄 것: `username`, `current-password`, `new-password`. */
  autoComplete?: string;
  /** 칸 바로 옆의 단추: 「찾기」. 칸 밑에 말이 떠도 칸과 나란하다. */
  action?: ReactNode;
};

/** 한 줄로 적는 칸. */
export function TextField({
  inputMode = "text",
  size = "m",
  unit,
  row,
  secret = false,
  autoComplete,
  action,
  ...field
}: TextFieldProps) {
  const [seen, setSeen] = useState(false);
  const box = (
    <FieldBox size={size} row={row}>
      <Input inputMode={inputMode} className={cls("text-field__input", { row })} />
      {unit ? <span className="text-field__unit">{unit}</span> : null}
      {secret ? (
        <Button
          aria-label={`${field.label} ${seen ? "숨기기" : "보기"}`}
          onPress={() => setSeen(!seen)}
          className={(state) =>
            `${cls("pressable", { size: "small" })} ${cls("text-field__see", {}, state)}`
          }
        >
          {seen ? "숨기기" : "보기"}
        </Button>
      ) : null}
    </FieldBox>
  );
  return (
    <Field
      {...field}
      row={row}
      type={secret && !seen ? "password" : "text"}
      {...(autoComplete ? { autoComplete } : {})}
    >
      {action ? (
        <div className="text-field__line">
          {box}
          {action}
        </div>
      ) : (
        box
      )}
    </Field>
  );
}

/** 여러 줄로 적는 칸. 적는 만큼 길어지다가 안에서 밀린다. */
export function MultilineTextField({
  tall,
  ...field
}: MultilineTextFieldProps & {
  /** 글 한 편을 적는다: 화면만큼 길어진 뒤에 밀린다. */
  tall?: boolean;
}) {
  return (
    <Field {...field}>
      <TextArea className={(state) => cls("text-field__box", { multiline: true, tall }, state)} />
    </Field>
  );
}

/** 「매매가를」, 「지번을」. 한글로 끝나지 않는 이름은 조사를 가릴 수 없다. */
function objectOf(label: string) {
  const last = label.charCodeAt(label.length - 1) - 0xac00;
  if (!(last >= 0 && last < 11172)) return `${label} 칸을`;
  return label + (last % 28 ? "을" : "를");
}

export function FieldBox({
  size,
  row,
  children,
}: {
  size: "m" | "l" | "xl";
  row?: boolean | undefined;
  children: ReactNode;
}) {
  return (
    <Group
      className={({ isHovered, isFocusWithin, isInvalid, isDisabled }) =>
        cls("text-field__box", { size, row }, { isHovered, isFocusWithin, isInvalid, isDisabled })
      }
    >
      {children}
    </Group>
  );
}

export function Field({
  label,
  help,
  required = false,
  maxLength = 2000,
  check,
  name,
  row,
  type = "text",
  value,
  children,
  ...field
}: MultilineTextFieldProps & {
  row?: boolean | undefined;
  type?: "text" | "password";
  autoComplete?: string;
  children: ReactNode;
}) {
  const wrong =
    check ?? (required && !value.trim() ? `${objectOf(label)} 적어 주세요.` : undefined);
  const box = useRef<HTMLDivElement>(null);
  const was = useRef(wrong);
  // 고치는 순간 말이 사라진다. React Aria 는 칸을 떠날 때의 `change` 에서야 다시 본다.
  useEffect(() => {
    if (was.current && !wrong)
      box.current?.querySelector("input, textarea")?.dispatchEvent(new Event("change"));
    was.current = wrong;
  }, [wrong]);
  return (
    <Base
      {...field}
      {...checked({ check: wrong, ...(name ? { name } : {}) })}
      ref={box}
      type={type}
      value={value}
      isRequired={required}
      maxLength={maxLength}
      className={cls("text-field", { row })}
    >
      {({ isInvalid }) => (
        <>
          <Label className="text-field__label">{label}</Label>
          {children}
          <FieldNote help={help} bad={isInvalid} />
        </>
      )}
    </Base>
  );
}

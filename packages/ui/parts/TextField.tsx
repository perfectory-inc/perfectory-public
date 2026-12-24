"use client";

import type { ReactNode } from "react";
import { Input } from "react-aria-components/Input";
import { Label } from "react-aria-components/Label";
import { Text } from "react-aria-components/Text";
import { TextArea } from "react-aria-components/TextArea";
import { TextField as Base } from "react-aria-components/TextField";
import { cls } from "../cls";

export type TextFieldProps = MultilineTextFieldProps & {
  /** 휴대폰에서 어떤 자판을 띄울지. */
  inputMode?: "text" | "numeric" | "tel";
};

/** 한 줄로 적는 칸. */
export function TextField({ inputMode = "text", ...field }: TextFieldProps) {
  return (
    <Field {...field}>
      <Input
        inputMode={inputMode}
        className={(state) => cls("text-field__box", { size: "m" }, state)}
      />
    </Field>
  );
}

export type MultilineTextFieldProps = {
  label: string;
  /** 무엇을 적고 누가 보는지. */
  help?: string;
  value: string;
  onChange: (value: string) => void;
  required?: boolean;
  maxLength?: number;
};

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

function Field({
  label,
  help,
  required = false,
  maxLength = 2000,
  children,
  ...field
}: MultilineTextFieldProps & { children: ReactNode }) {
  return (
    <Base
      {...field}
      isRequired={required}
      validationBehavior="aria"
      maxLength={maxLength}
      className="text-field"
    >
      <Label className="text-field__label">{label}</Label>
      {children}
      {help ? (
        <Text slot="description" className="text-field__help">
          {help}
        </Text>
      ) : null}
    </Base>
  );
}

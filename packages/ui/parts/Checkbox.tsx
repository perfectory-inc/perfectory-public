"use client";

import { CheckboxButton, CheckboxField } from "react-aria-components/Checkbox";
import { cls } from "../cls";
import { checked as checks, type FieldCheck, FieldNote } from "./FieldNote";
import { Icon } from "./Icon";

export type CheckboxProps = FieldCheck & {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  help?: string;
  disabled?: boolean;
};

/** 켜고 끄는 것 하나. 글을 눌러도 켜진다. */
export function Checkbox({
  label,
  checked,
  onChange,
  help,
  disabled = false,
  ...check
}: CheckboxProps) {
  return (
    <CheckboxField
      {...checks(check)}
      isSelected={checked}
      onChange={onChange}
      isDisabled={disabled}
      className="checkbox-field"
    >
      {({ isInvalid }) => (
        <>
          <CheckboxButton className={(state) => cls("checkbox", {}, state)}>
            {(state) => (
              <>
                <span
                  className={`${cls("pressable", { size: "small" }, state)} ${cls("checkbox__box", {}, state)}`}
                >
                  {state.isSelected ? <Icon name="check" size={16} /> : null}
                </span>
                {label}
              </>
            )}
          </CheckboxButton>
          <FieldNote help={help} bad={isInvalid} />
        </>
      )}
    </CheckboxField>
  );
}

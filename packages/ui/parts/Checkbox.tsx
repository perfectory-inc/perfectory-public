"use client";

import { Checkbox as Base } from "react-aria-components/Checkbox";
import { cls } from "../cls";
import { Icon } from "./Icon";

export type CheckboxProps = {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
};

/** 켜고 끄는 것 하나. 글을 눌러도 켜진다. */
export function Checkbox({ label, checked, onChange, disabled = false }: CheckboxProps) {
  return (
    <Base
      isSelected={checked}
      onChange={onChange}
      isDisabled={disabled}
      className={(state) => cls("checkbox", {}, state)}
    >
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
    </Base>
  );
}

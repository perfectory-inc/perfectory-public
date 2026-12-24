"use client";

import { SwitchButton, SwitchField } from "react-aria-components/Switch";
import { Text } from "react-aria-components/Text";
import { cls } from "../cls";

export type SwitchProps = {
  label: string;
  help?: string;
  on: boolean;
  onChange: (on: boolean) => void;
  disabled?: boolean;
};

/** 누르는 즉시 켜지고 꺼지는 설정. 할 일을 눌러야 정해지는 것은 `Checkbox`. */
export function Switch({ label, help, on, onChange, disabled = false }: SwitchProps) {
  return (
    <SwitchField isSelected={on} onChange={onChange} isDisabled={disabled} className="switch-field">
      <SwitchButton className={(state) => cls("switch", {}, state)}>
        {(state) => (
          <>
            {label}
            <span className={cls("switch__track", {}, state)}>
              <span className={cls("switch__thumb", {}, state)} />
            </span>
          </>
        )}
      </SwitchButton>
      {help ? (
        <Text slot="description" className="field-note">
          {help}
        </Text>
      ) : null}
    </SwitchField>
  );
}

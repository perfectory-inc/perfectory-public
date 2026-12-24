"use client";

import { Button } from "react-aria-components/Button";
import { ToggleButton } from "react-aria-components/ToggleButton";
import { ToggleButtonGroup } from "react-aria-components/ToggleButtonGroup";
import { cls } from "../cls";
import { Icon, type IconName } from "./Icon";

export type ChipProps = {
  /** 고른 것이 있으면 그 값을 적는다: 「가격」 → 「10억까지」. */
  children: string;
  /** 고른 것이 있다. */
  on?: boolean;
  /** 왼쪽 그림. 없으면 오른쪽에 펼치는 화살표가 붙는다. */
  icon?: IconName;
  disabled?: boolean;
};

/** 누르면 고를 것이 펼쳐지는 알약. `Popover` 의 `trigger` 로 준다. */
export function Chip({ children, on = false, icon, disabled = false }: ChipProps) {
  return (
    <Button
      isDisabled={disabled}
      className={(state) =>
        `${cls("pressable")} ${cls("chip", { shape: "pill" }, { ...state, isSelected: on })}`
      }
    >
      {icon ? <Icon name={icon} size={16} /> : null}
      {children}
      {icon ? null : <Icon name="down" size={16} />}
    </Button>
  );
}

export type ChipGroupProps<Value extends string> = {
  /** 무엇을 고르는지. 화면 읽는 기기가 읽는다. */
  label: string;
  options: { value: Value; label: string }[];
  /** 고른 것들. 하나도 안 고를 수 있다. */
  value: Value[];
  /** 고른 것들을 `options` 의 차례로 준다. */
  onChange: (value: Value[]) => void;
};

/** 여럿을 고르는 네모 칩. 하나만 고르는 것은 `SegmentedControl`. */
export function ChipGroup<Value extends string>({
  label,
  options,
  value,
  onChange,
}: ChipGroupProps<Value>) {
  return (
    <ToggleButtonGroup
      aria-label={label}
      selectionMode="multiple"
      selectedKeys={value}
      onSelectionChange={(keys) =>
        onChange(options.filter((option) => keys.has(option.value)).map((option) => option.value))
      }
      className="chip-group"
    >
      {options.map((option) => (
        <ToggleButton
          key={option.value}
          id={option.value}
          className={(state) => `${cls("pressable")} ${cls("chip", { shape: "square" }, state)}`}
        >
          {option.label}
        </ToggleButton>
      ))}
    </ToggleButtonGroup>
  );
}

"use client";

import type { ReactNode } from "react";
import { SelectionIndicator } from "react-aria-components/SelectionIndicator";
import { ToggleButton } from "react-aria-components/ToggleButton";
import { ToggleButtonGroup } from "react-aria-components/ToggleButtonGroup";
import { cls } from "../cls";

export type SegmentedControlProps<Value extends string> = {
  /** 무엇을 고르는지. 화면 읽는 기기가 읽는다. */
  label: string;
  value: Value;
  items: { value: Value; label: ReactNode }[];
  onChange: (value: Value) => void;
  size?: "s" | "m";
  /** `text` 는 바탕 없이 글만 있고, 고른 것이 진하다: 정렬. */
  look?: "text";
};

/** 둘에서 다섯 가운데 늘 하나가 켜져 있는 고르기. */
export function SegmentedControl<Value extends string>({
  label,
  value,
  items,
  onChange,
  size = "s",
  look,
}: SegmentedControlProps<Value>) {
  return (
    <ToggleButtonGroup
      aria-label={label}
      disallowEmptySelection
      selectedKeys={[value]}
      onSelectionChange={(keys) => {
        const picked = items.find((item) => keys.has(item.value));
        if (picked && picked.value !== value) onChange(picked.value);
      }}
      className={cls("segmented", { size, look })}
    >
      {items.map((item) => (
        <ToggleButton
          key={item.value}
          id={item.value}
          className={(state) =>
            `${cls("pressable", { size: "wide" })} ${cls("segmented__item", { size, look }, state)}`
          }
        >
          {look === "text" ? null : <SelectionIndicator className="segmented__pill" />}
          <span className="segmented__label">{item.label}</span>
        </ToggleButton>
      ))}
    </ToggleButtonGroup>
  );
}

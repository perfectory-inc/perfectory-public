"use client";

import { Button } from "react-aria-components/Button";
import { ListBox, ListBoxItem } from "react-aria-components/ListBox";
import { Popover } from "react-aria-components/Popover";
import { Select as Base, SelectValue } from "react-aria-components/Select";
import { cls } from "../cls";
import { checked, type FieldCheck, FieldNote } from "./FieldNote";
import { Icon } from "./Icon";

const NONE = "-none";

export type SelectProps<Value extends string> = FieldCheck & {
  /** 칸 안에 흐리게 보이는 이름. */
  label: string;
  value: Value | undefined;
  options: { value: Value; label: string }[];
  /** 고르지 않은 것의 이름: 「모두」. */
  none: string;
  onChange: (value: Value | undefined) => void;
  size?: "s" | "m";
  disabled?: boolean;
};

/** 여럿 가운데 하나를 펼쳐서 고른다. */
export function Select<Value extends string>({
  label,
  value,
  options,
  none,
  onChange,
  size = "s",
  disabled = false,
  ...check
}: SelectProps<Value>) {
  const items: { value: string; label: string }[] = [{ value: NONE, label: none }, ...options];
  return (
    <Base
      {...checked(check)}
      aria-label={label}
      isDisabled={disabled}
      value={value ?? NONE}
      onChange={(key) => onChange(options.find((option) => option.value === key)?.value)}
      className="select"
    >
      {({ isInvalid }) => (
        <>
          <Button
            className={(state) =>
              `${cls("pressable", { size: "wide" })} ${cls("field", { size }, { ...state, isInvalid })}`
            }
          >
            <span className="field__label" aria-hidden="true">
              {label}
            </span>
            <SelectValue className="select__value">
              {({ selectedText }) => selectedText}
            </SelectValue>
            <span className="field__mark">
              <Icon name="down" size={16} />
            </span>
          </Button>
          <Popover offset={6} className={(state) => cls("popover", { menu: true }, state)}>
            <ListBox items={items} className="select__list">
              {(item) => (
                <ListBoxItem
                  id={item.value}
                  textValue={item.label}
                  className={(state) =>
                    `${cls("pressable", { size: "wide" })} ${cls("select__item", {}, state)}`
                  }
                >
                  {({ isSelected }) => (
                    <>
                      {item.label}
                      {isSelected ? <Icon name="check" size={16} /> : null}
                    </>
                  )}
                </ListBoxItem>
              )}
            </ListBox>
          </Popover>
          <FieldNote bad />
        </>
      )}
    </Base>
  );
}

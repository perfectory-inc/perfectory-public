"use client";

import type { ReactElement } from "react";
import { Menu as Base, MenuItem, MenuTrigger } from "react-aria-components/Menu";
import { Popover } from "react-aria-components/Popover";
import { cls } from "../cls";
import { Icon, type IconName } from "./Icon";

export type MenuProps = {
  /** 누르면 여는 것. */
  trigger: ReactElement;
  label: string;
  items: {
    label: string;
    icon?: IconName;
    danger?: boolean;
    onPress: () => void;
  }[];
};

/** 누른 것 곁에 뜨는 할 일 목록. 고르면 닫힌다. */
export function Menu({ trigger, label, items }: MenuProps) {
  return (
    <MenuTrigger>
      {trigger}
      <Popover offset={6} className={(state) => cls("popover", { menu: true }, state)}>
        <Base aria-label={label} className="select__list">
          {items.map((item) => (
            <MenuItem
              key={item.label}
              id={item.label}
              textValue={item.label}
              onAction={item.onPress}
              className={(state) =>
                `${cls("pressable", { size: "wide" })} ${cls("select__item", { danger: item.danger, icon: Boolean(item.icon) }, state)}`
              }
            >
              {item.icon ? <Icon name={item.icon} size={16} /> : null}
              {item.label}
            </MenuItem>
          ))}
        </Base>
      </Popover>
    </MenuTrigger>
  );
}

"use client";

import type { ReactNode } from "react";
import { SelectionIndicator } from "react-aria-components/SelectionIndicator";
import { Tabs as Base, Tab, TabList, TabPanel } from "react-aria-components/Tabs";
import { cls } from "../cls";

export type TabsProps<Value extends string> = {
  /** 무엇을 나눠 보는지. 화면 읽는 기기가 읽는다. */
  label: string;
  items: { value: Value; label: string; children: ReactNode }[];
  value: Value;
  onChange: (value: Value) => void;
};

/** 한 자리에서 내용을 바꿔 보는 탭. 고른 것의 내용만 그린다. */
export function Tabs<Value extends string>({ label, items, value, onChange }: TabsProps<Value>) {
  return (
    <Base
      selectedKey={value}
      onSelectionChange={(key) => {
        const picked = items.find((item) => item.value === key);
        if (picked && picked.value !== value) onChange(picked.value);
      }}
      className="tabs"
    >
      <TabList aria-label={label} className="tabs__list">
        {items.map((item) => (
          <Tab
            key={item.value}
            id={item.value}
            className={(state) =>
              `${cls("pressable", { size: "wide" })} ${cls("tabs__tab", {}, state)}`
            }
          >
            {item.label}
            <SelectionIndicator className="tabs__bar" />
          </Tab>
        ))}
      </TabList>
      {items.map((item) => (
        <TabPanel key={item.value} id={item.value} className="tabs__panel">
          {item.children}
        </TabPanel>
      ))}
    </Base>
  );
}

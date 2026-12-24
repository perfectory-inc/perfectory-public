"use client";

import { Link } from "react-aria-components/Link";
import { cls } from "../cls";
import { Count } from "./Count";
import { Icon, type IconName } from "./Icon";

export type TabBarProps = {
  /** 메뉴의 이름. 화면 읽는 기기가 읽는다. */
  label: string;
  items: {
    href: string;
    icon: IconName;
    label: string;
    /** 지금 있는 자리. */
    current?: boolean;
    /** 새로 온 것의 수. 0이면 없다. */
    count?: number;
  }[];
};

/** 휴대폰의 아래 메뉴. 폭은 놓인 자리를 채우고 칸이 똑같이 나눠 갖는다. */
export function TabBar({ label, items }: TabBarProps) {
  return (
    <nav className="tab-bar" aria-label={label}>
      {items.map((item) => (
        <Link
          key={item.href}
          href={item.href}
          {...(item.current ? { "aria-current": "page" as const } : {})}
          className={(state) =>
            `${cls("pressable", { size: "small" })} ${cls("tab-bar__item", { current: item.current }, state)}`
          }
        >
          <Icon name={item.icon} size={24} />
          <span>{item.label}</span>
          {item.count ? (
            <span className="tab-bar__count">
              <Count value={item.count} />
            </span>
          ) : null}
        </Link>
      ))}
    </nav>
  );
}

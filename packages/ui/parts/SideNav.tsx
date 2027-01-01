"use client";

import { type ReactNode, useId } from "react";
import { Link } from "react-aria-components/Link";
import { cls } from "../cls";
import { Count } from "./Count";
import { Icon, type IconName } from "./Icon";
import { LostNote } from "./lost";
import { Scroll } from "./Scroll";

export type SideNavItem = {
  href: string;
  label: string;
  /** 지금 있는 자리. */
  current?: boolean;
} & (
  | {
      icon: IconName;
      /** 새로 온 것의 수. 0이면 없다. */
      count?: number;
    }
  /** 그림 없이 작은 두 줄: 최근 본 매물의 이름과 값. */
  | { note: string }
);

export type SideNavProps = {
  /** 메뉴의 이름. 화면 읽는 기기가 읽는다. */
  label: string;
  /** 줄이 없는 묶음은 제목도 없다. */
  groups: { title: string; items: SideNavItem[] }[];
  /** 메뉴를 굴려도 맨 아래에 남는다: 약관과 회사 정보. */
  foot?: ReactNode;
};

/** 화면 왼쪽의 메뉴. 높이는 놓인 자리를 채운다. */
export function SideNav({ label, groups, foot }: SideNavProps) {
  const id = useId();
  return (
    <nav className="side-nav" aria-label={label}>
      <Scroll>
        <div className="side-nav__groups">
          {groups.map(({ title, items }) =>
            items.length ? (
              <div key={title} className="side-nav__group">
                <p className="side-nav__title" id={`${id}${title}`}>
                  {title}
                </p>
                <ul className="side-nav__items" aria-labelledby={`${id}${title}`}>
                  {items.map((item) => (
                    <li key={item.href}>
                      <Item {...item} />
                    </li>
                  ))}
                </ul>
              </div>
            ) : null,
          )}
        </div>
      </Scroll>
      <LostNote />
      {foot ? <div className="side-nav__foot">{foot}</div> : null}
    </nav>
  );
}

function Item({ href, label, current = false, ...rest }: SideNavItem) {
  const note = "note" in rest;
  return (
    <Link
      href={href}
      {...(current ? { "aria-current": "page" as const } : {})}
      className={({ isHovered, isPressed, isFocusVisible }) =>
        `${cls("pressable", { size: "wide" })} ${cls("side-nav__item", { current, note }, { isHovered, isPressed, isFocusVisible })}`
      }
    >
      {note ? (
        <>
          <span className={cls("side-nav__label", { small: true })}>{label}</span>
          <span className={cls("side-nav__label", { small: true, strong: true })}>{rest.note}</span>
        </>
      ) : (
        <>
          <span className={cls("side-nav__mark", { current })}>
            <Icon name={rest.icon} />
          </span>
          <span className="side-nav__label">{label}</span>
          {rest.count ? <Count value={rest.count} /> : null}
        </>
      )}
    </Link>
  );
}

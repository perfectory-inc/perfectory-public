"use client";

import type { ReactNode } from "react";
import { Button } from "react-aria-components/Button";
import { Link } from "react-aria-components/Link";
import { cls } from "../cls";
import { Badge, type BadgeColor } from "./Badge";
import { Icon, type IconName } from "./Icon";
import { Text } from "./Text";

/** 누르는 줄들. 흰 카드나 판 안에 놓는다. */
export function List({ children }: { children: ReactNode }) {
  return <ul className="list">{children}</ul>;
}

export type ListRowProps = {
  title: string;
  note?: string;
  /** 줄 앞의 그림: 알림, 메뉴. */
  icon?: IconName;
  /** 줄 앞의 이름: 적은 답. 값이 `title` 이다. */
  name?: string;
  /** 값이 아직 없다. `title` 은 「없음」처럼 흐리게 보인다. */
  empty?: boolean;
  /** 이 줄에 할 일: 「여기를 고쳐 주세요」. */
  mark?: { label: string; color: BadgeColor };
  /** 오른쪽 끝의 짧은 글. 없으면 화살표다. */
  side?: string;
  /** 아직 보지 않은 소식. */
  fresh?: boolean;
  /** 지금 보고 있거나 묻는 줄. */
  current?: boolean;
  danger?: boolean;
} & ({ href?: never; onPress?: () => void } | { href: string; onPress?: never });

/** `List` 의 한 줄. 갈 곳이나 할 일이 없으면 눌리지 않고 화살표도 없다. */
export function ListRow({
  title,
  note,
  icon,
  name,
  empty,
  mark,
  side,
  fresh,
  current,
  danger,
  href,
  onPress,
}: ListRowProps) {
  const body = (
    <>
      {icon ? (
        <span className="list-row__icon">
          <Icon name={icon} />
          {fresh ? <span className="list-row__fresh" /> : null}
        </span>
      ) : null}
      {name ? (
        <span className="list-row__name">
          <Text typography="caption" color="tertiary">
            {name}
          </Text>
        </span>
      ) : null}
      <Words {...{ title, note, mark, empty, fresh, danger }} />
      {side ? (
        <Text typography="caption" color="tertiary">
          {side}
        </Text>
      ) : href || onPress ? (
        <span className="list-row__arrow">
          <Icon name="right" size={16} />
        </span>
      ) : null}
    </>
  );
  const act = {
    ...(current ? { "aria-current": true as const } : {}),
    className: (state: object) =>
      `${cls("pressable", { size: "wide" })} ${cls("list-row", { current, danger }, state)}`,
  };
  return (
    <li>
      {href ? (
        <Link {...act} href={href}>
          {body}
        </Link>
      ) : onPress ? (
        <Button {...act} onPress={onPress}>
          {body}
        </Button>
      ) : (
        <div className={cls("list-row", { current, danger })}>{body}</div>
      )}
    </li>
  );
}

function Words({
  title,
  note,
  mark,
  empty = false,
  fresh,
  danger,
}: {
  [Key in "title" | "note" | "mark" | "empty" | "fresh" | "danger"]: ListRowProps[Key] | undefined;
}) {
  return (
    <span className="list-row__words">
      <span className="list-row__title">
        <Text
          typography="body-small"
          color={danger ? "danger" : empty ? "tertiary" : "primary"}
          strong={!empty}
        >
          {title}
        </Text>
      </span>
      {fresh ? <span className="visually-hidden">새 소식</span> : null}
      {note ? (
        <Text typography="caption" color="tertiary">
          {note}
        </Text>
      ) : null}
      {mark ? (
        <span className="list-row__mark">
          <Badge color={mark.color}>{mark.label}</Badge>
        </span>
      ) : null}
    </span>
  );
}

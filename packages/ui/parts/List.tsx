"use client";

import { createContext, type ReactNode, useContext } from "react";
import { Button } from "react-aria-components/Button";
import { Link } from "react-aria-components/Link";
import { cls } from "../cls";
import { Badge, type BadgeColor } from "./Badge";
import { Icon, type IconName } from "./Icon";
import { Text } from "./Text";

export type ListProps = {
  /**
   * `plain` 은 읽기만 하는 짧은 말들이다: 준비할 것, 알아 둘 것.
   * `cards` 는 갈 길을 고르는 테두리 있는 카드들이다.
   */
  look?: "plain" | "cards";
  children: ReactNode;
};

const Look = createContext<ListProps["look"]>(undefined);

/** 줄들. 흰 카드나 판 안에 놓는다. */
export function List({ look, children }: ListProps) {
  return (
    <Look value={look}>
      <ul className={cls("list", { look })}>{children}</ul>
    </Look>
  );
}

export type ListRowProps = {
  title: string;
  note?: string;
  /** 고르기 전에 알아야 할 한 줄: 수수료. */
  point?: string;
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
  point,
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
  const look = useContext(Look);
  const body = (
    <>
      {icon ? (
        <span className={cls("list-row__icon", { look })}>
          <Icon name={icon} size={look === "cards" ? 24 : 20} />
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
      <Words {...{ look, title, note, point, mark, empty, fresh, danger }} />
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
      `${cls("pressable", { size: "wide" })} ${cls("list-row", { look, current, danger }, state)}`,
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
        <div className={cls("list-row", { look, current, danger })}>{body}</div>
      )}
    </li>
  );
}

type WordsProps = "title" | "note" | "point" | "mark" | "empty" | "fresh" | "danger";

function Words({
  look,
  title,
  note,
  point,
  mark,
  empty = false,
  fresh,
  danger,
}: {
  [Key in WordsProps]: ListRowProps[Key] | undefined;
} & { look: ListProps["look"] }) {
  const faint = empty || look === "plain";
  return (
    <span className="list-row__words">
      <span className="list-row__title">
        <Text
          typography={look === "cards" ? "body" : "body-small"}
          color={danger ? "danger" : faint ? "tertiary" : "primary"}
          strong={!faint}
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
      {point ? (
        <Text typography="body-small" color="brand" strong>
          {point}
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

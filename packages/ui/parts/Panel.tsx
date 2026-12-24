"use client";

import { type ReactNode, useLayoutEffect, useRef, useState } from "react";
import { cls } from "../cls";
import { useEscape } from "./escape";
import { IconButton } from "./IconButton";
import { PressCard, type PressCardProps } from "./PressCard";
import { Scroll } from "./Scroll";
import { SegmentedControl, type SegmentedControlProps } from "./SegmentedControl";
import { Skeleton } from "./Skeleton";

/** 누르는 카드, 또는 누를 것이 없는 흰 카드(없음, 실패). */
export type PanelCard = { id: string; children: ReactNode } & (
  | Omit<Extract<PressCardProps, { href: string }>, "flat">
  | Omit<Extract<PressCardProps, { onPress: () => void }>, "flat">
  | { label?: never }
);

type PanelCards<Sort extends string> = {
  /** 「매물 105개」 */
  title: string;
  sort?: Omit<SegmentedControlProps<Sort>, "size" | "look">;
  /** 기다리는 동안에는 카드 모양의 회색 자리가 보인다. */
  loading?: boolean;
  items: PanelCard[];
};

export type PanelProps<Sort extends string = string> = {
  /** 닫으면 옅어지며 사라진다. 사라지는 동안에는 마지막 내용이 그대로 보인다. */
  open: boolean;
  /** 글이면 판의 제목이다. 갈래를 고르는 부품을 놓으면 `label` 로 이름을 준다. */
  title: ReactNode;
  label?: string;
  /** 머리 왼쪽의 화살표. */
  onBack?: () => void;
  /** 머리 오른쪽 끝의 X. */
  onClose?: () => void;
  /** 닫기 왼쪽에 놓는 단추들. */
  actions?: ReactNode;
  /** 아래에 늘 붙어 있는 단추들. */
  footer?: ReactNode;
} & (
  | {
      /** 흰 몸통. `PanelSection` 을 늘어놓는다. */
      children: ReactNode;
      cards?: never;
    }
  | {
      /** 회색 몸통. 카드만 놓을 수 있다. */
      cards: PanelCards<Sort>;
      children?: never;
    }
);

/** 지도 위에 떠 있는 판. 화면의 한 구역이고, 뒤를 막지 않는다. 높이는 놓인 자리를 채운다. */
export function Panel<Sort extends string>(props: PanelProps<Sort>) {
  const { open } = props;
  const [shown, setShown] = useState(open);
  const [scrolled, setScrolled] = useState(false);
  const box = useRef<HTMLElement>(null);
  const last = useRef(props);
  if (open) last.current = props;
  if (open && !shown) setShown(true);

  useEscape(open, props.onBack ?? props.onClose);

  // 닫아서 초점이 갈 곳을 잃으면, 판을 연 것으로 돌아간다.
  useLayoutEffect(() => {
    const panel = box.current;
    if (!open || !panel) return;
    const opener = document.activeElement;
    return () => {
      const now = document.activeElement;
      const lost = now === document.body || panel.contains(now);
      if (!lost || !(opener instanceof HTMLElement)) return;
      // React 는 화면을 바꾸고 나서 초점을 바꾸기 전 자리로 되돌린다. 그다음에 옮긴다.
      queueMicrotask(() => opener.focus({ preventScroll: true }));
    };
  }, [open]);

  if (!open && !shown) return null;
  const { title, label, onBack, onClose, actions, footer, cards, children } = last.current;
  return (
    <section
      ref={box}
      aria-label={label ?? (typeof title === "string" ? title : undefined)}
      inert={!open}
      className={cls("panel", { leaving: !open })}
      onAnimationEnd={(event) => {
        if (!open && event.target === event.currentTarget) setShown(false);
      }}
    >
      <header className={cls("panel__head", { back: Boolean(onBack), scrolled })}>
        {onBack ? <IconButton icon="back" label="뒤로" onPress={onBack} /> : null}
        <div className="panel__title">
          {typeof title === "string" ? <h2 className="panel__name">{title}</h2> : title}
        </div>
        {actions}
        {onClose ? <IconButton icon="close" label="닫기" onPress={onClose} /> : null}
      </header>
      <Scroll onScrolled={setScrolled}>{cards ? <Cards {...cards} /> : children}</Scroll>
      {footer ? <footer className="panel__foot">{footer}</footer> : null}
    </section>
  );
}

function Cards<Sort extends string>({ title, sort, loading = false, items }: PanelCards<Sort>) {
  return (
    <div className="panel__cards" aria-busy={loading}>
      <div className="panel__count">
        <h3 className="panel__count-title">{title}</h3>
        {sort ? <SegmentedControl {...sort} look="text" /> : null}
      </div>
      {loading ? (
        ["1", "2", "3", "4", "5"].map((at) => <Waiting key={at} />)
      ) : (
        <ul className="panel__list">
          {items.map(({ id, ...card }) => (
            <li key={id}>
              {card.label === undefined ? (
                <div className="press-card">{card.children}</div>
              ) : (
                <PressCard {...card} />
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function Waiting() {
  return (
    <div className="press-card">
      <div className="panel__wait">
        <div className="panel__wait-lines">
          <Skeleton />
          <Skeleton />
          <Skeleton />
        </div>
        <Skeleton size="photo" />
      </div>
    </div>
  );
}

/** 판의 흰 몸통을 나누는 묶음. 앞 묶음과는 회색 띠로 갈린다. */
export function PanelSection({
  title,
  side,
  id,
  children,
}: {
  title?: string;
  /** 제목 오른쪽 끝의 짧은 글이나 단추. */
  side?: ReactNode;
  id?: string;
  children: ReactNode;
}) {
  return (
    <section id={id} className="panel-section">
      {title ? (
        <div className="panel-section__head">
          <h3 className="panel-section__title">{title}</h3>
          {side}
        </div>
      ) : null}
      {children}
    </section>
  );
}

"use client";

import type { ReactNode } from "react";
import { cls } from "../cls";
import { Accordion } from "./Accordion";
import { PanelSection } from "./PanelSection";
import { PressCard, type PressCardProps } from "./PressCard";
import { Scroll } from "./Scroll";
import { SegmentedControl, type SegmentedControlProps } from "./SegmentedControl";
import { Skeleton } from "./Skeleton";
import { useNarrow } from "./useNarrow";

/** 누르는 카드, 또는 누를 것이 없는 흰 카드(없음, 실패). */
export type PanelCard = { id: string; children: ReactNode } & (
  | Omit<Extract<PressCardProps, { href: string }>, "flat">
  | Omit<Extract<PressCardProps, { onPress: () => void }>, "flat">
  | { label?: never }
);

type TextTabs<Value extends string> = Omit<SegmentedControlProps<Value>, "size" | "look">;

export type PanelCards<Sort extends string> = (
  | {
      /** 「매물 105개」 */
      title: string;
      sort?: TextTabs<Sort>;
      tabs?: never;
    }
  | {
      /** 제목 자리에 놓는 갈래: 전체 5 · 고칠 곳 1. */
      tabs: TextTabs<Sort>;
      title?: never;
      sort?: never;
    }
) & {
  /** 기다리는 동안에는 카드 모양의 회색 자리가 보인다. */
  loading?: boolean;
  items: PanelCard[];
};

export type PanelAside = {
  title: string;
  items: PanelCard[];
  /**
   * 휴대폰에는 오른쪽이 없다. `above` 는 위에 접어 두고, `above-open` 은 펼쳐 둔다: 견줘 봐야 하는 것.
   * `below` 는 아래에 잇고, `none` 은 뺀다.
   */
  narrow: "above" | "above-open" | "below" | "none";
};

/** 판의 머리 아래. 흰 몸통이나 회색 몸통 하나, 또는 나란한 둘. */
export function PanelBody<Sort extends string>({
  cards,
  aside,
  onScrolled,
  children,
}: {
  cards: PanelCards<Sort> | undefined;
  aside: PanelAside | undefined;
  onScrolled: (scrolled: boolean) => void;
  children: ReactNode;
}) {
  const narrow = useNarrow();
  if (aside && !narrow) {
    return (
      <div className={cls("panel__body", { halves: true })}>
        <Scroll onScrolled={onScrolled}>{children}</Scroll>
        <Scroll>
          <Cards title={aside.title} items={aside.items} />
        </Scroll>
      </div>
    );
  }
  return (
    <div className="panel__body">
      <Scroll onScrolled={onScrolled}>
        {cards ? <Cards {...cards} /> : null}
        {aside ? <Folded aside={aside}>{children}</Folded> : children}
      </Scroll>
    </div>
  );
}

/** 휴대폰에서 오른쪽 절반이 가는 자리. */
function Folded({ aside, children }: { aside: PanelAside; children: ReactNode }) {
  const { title, items, narrow } = aside;
  if (narrow === "none") return children;
  const inside = (
    <div className="panel__aside">
      {items.map(({ id, ...card }) =>
        card.label === undefined ? (
          <div key={id}>{card.children}</div>
        ) : (
          <PressCard key={id} {...card} flat />
        ),
      )}
    </div>
  );
  if (narrow === "below") {
    return (
      <>
        {children}
        <PanelSection title={title}>{inside}</PanelSection>
      </>
    );
  }
  const open = narrow === "above-open";
  return (
    <>
      <PanelSection>
        <Accordion
          key={narrow}
          level={3}
          items={[{ id: "aside", title, summary: "펼쳐서 견줘 보세요", open, children: inside }]}
        />
      </PanelSection>
      {children}
    </>
  );
}

function Cards<Sort extends string>({
  title,
  sort,
  tabs,
  loading = false,
  items,
}: PanelCards<Sort>) {
  return (
    <div className="panel__cards" aria-busy={loading}>
      <div className="panel__count">
        {tabs ? (
          <SegmentedControl {...tabs} look="text" />
        ) : (
          <h3 className="panel__count-title">{title}</h3>
        )}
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

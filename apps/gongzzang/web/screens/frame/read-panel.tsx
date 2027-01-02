/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Button,
  Panel,
  type PanelCard,
  PanelSection,
  Result,
  Skeleton,
  Stack,
} from "@perfectory/ui";
import { type Lost, LostReads, type Pages, Read } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import type { ReactElement, ReactNode } from "react";
import { isNotMember } from "@/lib/api/refusal";
import { Seen } from "@/parts/card";
import { JoinInstead } from "./join-first";

/** 읽지 못한 자리에: 그렇다는 말과 다시 읽기. 가입 전이라 거절됐으면 가입하러 가는 길이에요. */
export function Failed({ lost: { error, again } }: { readonly lost: Lost }): ReactElement {
  const t = useTranslations("frame.waiting");
  if (isNotMember(error)) return <JoinInstead />;
  return (
    <Result
      failed
      title={t("failed")}
      action={
        <Button size="s" color="neutral" variant="weak" onPress={again}>
          {t("reload")}
        </Button>
      }
    />
  );
}

/** 판 안의 한 자리. 읽은 것으로만 그려요. */
export function ReadPart<T>({
  read,
  lines,
  children,
}: {
  readonly read: Read<T>;
  /** 올 것이 글 몇 줄이면 그 수. 큰 회색 자리가 줄었다 늘지 않아요. */
  readonly lines?: number;
  readonly children: (value: T) => ReactNode;
}): ReactNode {
  return read.match<ReactNode>({
    waiting: () =>
      lines === undefined ? (
        <Skeleton size="block" />
      ) : (
        <Stack gap="4">
          {Array.from({ length: lines }, (_, at) => (
            <Skeleton key={String(at)} />
          ))}
        </Stack>
      ),
    lost: (lost) => <Failed lost={lost} />,
    read: children,
  });
}

/** 판 안의 구역들. 읽은 것으로만 그려요. */
export function ReadSections<T>({
  read,
  children,
}: {
  readonly read: Read<T>;
  readonly children: (value: T) => ReactNode;
}): ReactNode {
  return read.match<ReactNode>({
    waiting: () => (
      <PanelSection>
        <Skeleton size="block" />
      </PanelSection>
    ),
    lost: (lost) => (
      <PanelSection>
        <Failed lost={lost} />
      </PanelSection>
    ),
    read: children,
  });
}

export interface ReadPanelProps<T> {
  /** 읽은 것이 오기 전과, 보일 것이 없을 때의 제목. */
  readonly title: string;
  readonly way: { readonly onBack?: () => void; readonly onClose?: () => void };
  readonly read: Read<T>;
  /** 읽어 보니 없을 때(`null`, `undefined`)의 말과, 다음에 할 일. */
  readonly none?: { readonly title: string; readonly what: string; readonly action?: ReactNode };
  /** 읽은 것으로 그리는 판이 제 자리까지 정할 때, 그 앞의 판이 서는 자리. */
  readonly board?: (props: { readonly children: ReactNode }) => ReactNode;
  /** 읽은 것으로 그리는 판. */
  readonly children: (value: NonNullable<T>) => ReactNode;
}

const Here: NonNullable<ReadPanelProps<never>["board"]> = ({ children }) => children;

/** 읽은 것 하나로 그리는 판. 기다리는 동안과, 읽지 못했거나 볼 것이 없을 때의 판은 여기서 그려요. */
export function ReadPanel<T>({
  title,
  way,
  read,
  none,
  board: Board = Here,
  children,
}: ReadPanelProps<T>): ReactNode {
  const t = useTranslations("frame.waiting");
  // 곁의 것을 못 읽은 것은 이 판이 할 말이 아니에요. 읽은 것으로 그리는 판이 말해요.
  const instead = (said: ReactNode) => (
    <Board>
      <LostReads apart>
        <Panel title={title} {...way}>
          <PanelSection>{said}</PanelSection>
        </Panel>
      </LostReads>
    </Board>
  );
  return read.match<ReactNode>({
    waiting: () => instead(<Skeleton size="block" />),
    lost: (lost) => instead(<Failed lost={lost} />),
    read: (value) =>
      value === null || value === undefined
        ? instead(
            <Result
              title={none?.title ?? t("gone.title")}
              description={none?.what ?? t("gone.what")}
              action={none?.action}
            />,
          )
        : children(value),
  });
}

/** 판의 코드를 받는 동안의 판. */
export const ComingPanel = (
  panel: Pick<ReadPanelProps<never>, "title" | "way" | "board">,
): ReactElement => (
  <ReadPanel {...panel} read={Read.waiting}>
    {() => null}
  </ReadPanel>
);

/** 목록을 못 읽었을 때 그 자리에 놓는 카드. */
export const lostCard = (lost: Lost): PanelCard => ({
  id: "failed",
  children: <Failed lost={lost} />,
});

interface Page<One> {
  readonly items: readonly One[];
}

/** 읽은 것들과, 다음 쪽을 부르거나 못 읽었다고 말하는 그 목록의 끝. 다 읽었으면 끝에 놓을 것이 없어요. */
function drawn<One>(listed: Pages<Page<One>>): {
  readonly all: readonly One[];
  readonly end: ReactNode;
} {
  const flat = (pages: readonly Page<One>[]) => pages.flatMap(({ items }) => items);
  return listed.match<{ all: readonly One[]; end: ReactNode }>({
    whole: (pages) => ({ all: flat(pages), end: null }),
    more: (pages, next) => ({
      all: flat(pages),
      // 쪽마다 새로 지켜봐요: 받아도 끝이 아직 보이면 또 받아요.
      end: (
        <Seen key={pages.length} onSeen={next}>
          <Skeleton size="block" />
        </Seen>
      ),
    }),
    lost: (pages, again) => ({ all: flat(pages), end: <Failed lost={{ error: null, again }} /> }),
  });
}

/** 판 안의 한 자리에 놓는, 한 쪽씩 읽는 목록. */
export function ReadList<One>({
  read,
  none,
  children,
}: {
  readonly read: Read<Pages<Page<One>>>;
  /** 하나도 없을 때. */
  readonly none: ReactNode;
  readonly children: (items: readonly One[]) => readonly ReactElement[];
}): ReactNode {
  return (
    <ReadPart read={read}>
      {(listed) => {
        const { all, end } = drawn(listed);
        const cards = children(all);
        return cards.length > 0 || end ? (
          <Stack gap="8">
            {cards}
            {end}
          </Stack>
        ) : (
          none
        );
      }}
    </ReadPart>
  );
}

type Listed<One> = Read<Pages<Page<One>> | undefined>;

const unread = () => [];

/** 지금까지 읽은 것들로 더 물을 것이 있을 때. 그리는 것은 `cardsOf` 예요: 기다리는지, 못 읽었는지, 더 있는지를 함께 말해요. */
export const itemsOf = <One,>(read: Listed<One>): readonly One[] =>
  read.match<readonly One[]>({
    waiting: unread,
    lost: unread,
    read: (listed) => (listed ? drawn(listed).all : []),
  });

type Cards = {
  readonly title: string;
  readonly loading?: boolean;
  readonly items: PanelCard[];
};

/** 읽은 목록 하나로 그리는 판의 카드들. */
export function cardsOf<One>(
  read: Listed<One>,
  {
    some,
    count,
    cards,
    none,
  }: {
    /** 몇 개인지 모를 때의 제목. */
    readonly some: string;
    /** 끝까지 읽었을 때의 제목. 덜 읽은 수는 틀린 수예요. */
    readonly count: (all: readonly One[]) => string;
    readonly cards: (items: readonly One[]) => readonly PanelCard[];
    /** 하나도 없을 때. */
    readonly none: ReactNode;
  },
): Cards {
  return read.match<Cards>({
    waiting: () => ({ title: some, loading: true, items: [] }),
    lost: (lost) => ({ title: some, items: [lostCard(lost)] }),
    read: (listed) => {
      const { all, end } = listed ? drawn(listed) : { all: [], end: null };
      const items = [...cards(all), ...(end ? [{ id: "more", children: end }] : [])];
      return {
        title: end ? some : count(all),
        items: items.length > 0 ? items : [{ id: "none", children: none }],
      };
    },
  });
}

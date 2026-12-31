/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Button,
  Icon,
  type PanelCard,
  type PanelProps,
  Result,
  Skeleton,
  Stack,
  Text,
} from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useState } from "react";
import dealsWords from "@/lib/i18n/messages/deals.ko.json";
import findListWords from "@/lib/i18n/messages/find-list.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { LISTING_SORTS, type ListingSort } from "@/lib/listings/address";
import { DEFAULT_LISTING_FILTERS } from "@/lib/listings/filters";
import { changeFind, useFind } from "@/lib/listings/use-find";
import { countText, useListings } from "@/lib/listings/use-listings";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { ROUTES } from "@/lib/routes";
import { Seen } from "@/parts/card";
import { useToldCard } from "../deals/told-card";
import { isNotMember, JoinInstead } from "../frame/join-first";
import { useListingCard } from "./listing-card";

const useTranslations = translationsFrom(dealsWords, findListWords);

type Cards = NonNullable<PanelProps<ListingSort>["cards"]>;

/** 숨겨진 매물의 수가 놓이는 자리: 몇 개를 보고 나서. */
const LOCKED_AT = 3;

/** 지도에 보이는 매물들: 판의 회색 몸통. `failed` 는 읽지 못해 눌러야 할 것이 있다는 말이에요. */
export function useListingCards(): { readonly cards: Cards; readonly failed: boolean } {
  const t = useTranslations("find.list");
  const { sort } = useFind();
  const { list, count } = useListings();
  const { stack, open } = usePanelStack();
  const cardOf = useListingCard();
  const told = useToldCard();
  const locked = useLocked(count?.locked_count ?? 0);
  const opened = stack.entries.findLast(({ kind }) => kind === "listing")?.id;
  const failed = list.isLoadingError;
  const views = list.data?.pages.flatMap(({ items }) => items) ?? [];

  const items = ((): PanelCard[] => {
    if (failed) return [asCard("failed", <Failed again={() => void list.refetch()} />)];
    if (views.length === 0)
      return [...told, asCard("none", <None told={told.length > 0} />), ...locked];
    const cards = views.map((view): PanelCard => {
      const id = view.listing.listing_id;
      return cardOf(view, {
        current: id === opened,
        onPress: () => open({ kind: "listing", id, view: "summary" }),
      });
    });
    return [...told, ...cards.toSpliced(LOCKED_AT, 0, ...locked)];
  })();
  const next = () => void list.fetchNextPage();
  if (list.isFetchNextPageError) items.push(asCard("more", <Failed again={next} />));
  else if (list.hasNextPage) {
    // 이어 온 쪽마다 새로 지켜봐요: 받아도 끝이 아직 보이면 또 받아요.
    const more = (
      <Seen key={views.length} onSeen={next}>
        <Skeleton size="block" />
      </Seen>
    );
    items.push(asCard("more", more));
  }

  return {
    failed,
    cards: {
      title: count && !failed ? t("count", { count: countText(count) }) : t("listings"),
      loading: list.isPending,
      items,
      sort: {
        label: t("sort"),
        value: sort,
        items: LISTING_SORTS.map((value) => ({ value, label: t(`sorts.${value}`) })),
        onChange: (value) => changeFind({ sort: value }),
      },
    },
  };
}

const asCard = (id: string, children: React.ReactNode): PanelCard => ({ id, children });

/** `of` 는 회원만 읽는 목록의 오류: 가입 전이라 거절됐으면 다시 읽기 대신 가입하러 가요. */
export function Failed({ again, of }: { readonly again: () => void; readonly of?: unknown }) {
  const t = useTranslations("find.list");
  if (isNotMember(of)) return <JoinInstead />;
  return (
    <Result
      failed
      title={t("failed")}
      description={t("failedWhat")}
      action={
        <Button color="neutral" variant="weak" onPress={again}>
          {t("again")}
        </Button>
      }
    />
  );
}

function None({ told }: { readonly told: boolean }) {
  const t = useTranslations("find.list");
  const helped = useTranslations("deals.help.told")("none");
  const router = useRouter();
  const { filters } = useFind();
  const filtered = Object.keys(filters).length > 0;
  return (
    <Result
      title={t("none")}
      description={told ? helped : t(filtered ? "noneFiltered" : "noneWhat")}
      action={
        <Stack row gap="8">
          {filtered && (
            <Button
              color="neutral"
              variant="weak"
              onPress={() => changeFind({ filters: DEFAULT_LISTING_FILTERS })}
            >
              {t("clear")}
            </Button>
          )}
          {!told && (
            <Button variant="weak" onPress={() => router.push(ROUTES.me.help as Route)}>
              {t("help")}
            </Button>
          )}
        </Stack>
      }
    />
  );
}

/** 인증한 사업자에게만 보이는 매물이 근처에 몇 개인지. 누르면 볼 수 있는 길을 말해요. */
function useLocked(count: number): PanelCard[] {
  const t = useTranslations("find.list");
  const router = useRouter();
  const [open, setOpen] = useState(false);
  if (count === 0) return [];
  const label = t("locked", { count: count.toLocaleString("ko-KR") });
  return [
    {
      id: "locked",
      label,
      onPress: () => setOpen(!open),
      foot: open && (
        <Stack row gap="8" wrap>
          <Button variant="weak" onPress={() => router.push(ROUTES.me.business as Route)}>
            {t("verify")}
          </Button>
          <Button
            color="neutral"
            variant="weak"
            onPress={() => router.push(ROUTES.me.help as Route)}
          >
            {t("help")}
          </Button>
        </Stack>
      ),
      children: (
        <Stack row gap="12" align={open ? "start" : "center"}>
          <Icon name="lock" />
          <Stack gap="4" grow>
            <Text typography="body-small" strong>
              {label}
            </Text>
            {open && (
              <Text typography="caption" color="tertiary">
                {t("lockedWhy")}
              </Text>
            )}
          </Stack>
          <Icon name="down" size={16} />
        </Stack>
      ),
    },
  ];
}

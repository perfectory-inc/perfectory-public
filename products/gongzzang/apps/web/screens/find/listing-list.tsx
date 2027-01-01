/** @jsxImportSource @perfectory/ui */
"use client";

import { formatNumber } from "@perfectory/korean";
import { Button, Icon, type PanelCard, type PanelProps, Result, Stack, Text } from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { useAside } from "@/lib/aside";
import { LISTING_SORTS, type ListingSort } from "@/lib/listings/address";
import { DEFAULT_LISTING_FILTERS } from "@/lib/listings/filters";
import { changeFind, useFind } from "@/lib/listings/use-find";
import { countText, useInCapital, useListingCount, useListings } from "@/lib/listings/use-listings";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { ROUTES } from "@/lib/routes";
import { useToldCard } from "../deals/told-card";
import { cardsOf } from "../frame/read-panel";
import { useListingCard } from "./listing-card";

type Cards = NonNullable<PanelProps<ListingSort>["cards"]>;

/** 숨겨진 매물의 수가 놓이는 자리: 몇 개를 보고 나서. */
const LOCKED_AT = 3;

const no = () => false;

/** 목록의 제목과 차례. 아직 몇 개인지는 몰라요. */
export function useListHead(): {
  readonly title: string;
  readonly sort: NonNullable<Cards["sort"]>;
} {
  const t = useTranslations("find.list");
  const { sort } = useFind();
  return {
    title: t(useInCapital() ? "capital" : "listings"),
    sort: {
      label: t("sort"),
      value: sort,
      items: LISTING_SORTS.map((value) => ({ value, label: t(`sorts.${value}`) })),
      onChange: (value) => changeFind({ sort: value }),
    },
  };
}

/** 지도에 보이는 매물들: 판의 회색 몸통. `failed` 는 읽지 못해 눌러야 할 것이 있다는 말이에요. */
export function useListingCards(): { readonly cards: Cards; readonly failed: boolean } {
  const t = useTranslations("find.list");
  const head = useListHead();
  const capital = useInCapital();
  const list = useListings();
  const count = useAside(useListingCount(), "count");
  const { stack, open } = usePanelStack();
  const cardOf = useListingCard();
  const told = useToldCard();
  const locked = useLocked(count?.locked_count ?? 0);
  const opened = stack.entries.findLast(({ kind }) => kind === "listing")?.id;
  const failed = list.match({ waiting: no, lost: () => true, read: no });
  const cards = cardsOf(list, {
    some: head.title,
    count: () => head.title,
    cards: (views) => {
      const cards = views.map((view): PanelCard => {
        const id = view.listing.listing_id;
        return cardOf(view, {
          current: id === opened,
          onPress: () => open({ kind: "listing", id, view: "summary" }),
        });
      });
      if (cards.length === 0) cards.push({ id: "none", children: <None told={told.length > 0} /> });
      return [...told, ...cards.toSpliced(LOCKED_AT, 0, ...locked)];
    },
    none: null,
  });

  return {
    failed,
    cards: {
      ...cards,
      sort: head.sort,
      ...(count &&
        !failed && {
          title: t(capital ? "capitalCount" : "count", { count: countText(count) }),
        }),
    },
  };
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
  const label = t("locked", { count: formatNumber(count) });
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

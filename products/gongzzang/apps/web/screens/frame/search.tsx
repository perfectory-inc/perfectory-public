/** @jsxImportSource @perfectory/ui */
"use client";

import { Dialog, type IconName, InfoList, SearchSuggest, Stack, Text, toast } from "@perfectory/ui";
import { useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { usePathname, useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useState } from "react";
import { wordOf } from "@/lib/i18n/word-of";
import { addressOf, isMap } from "@/lib/panel/codec";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { tellNumber } from "@/lib/parcels/place";
import { ROUTES } from "@/lib/routes";
import {
  complexPointKey,
  type HitTarget,
  lotsFound,
  lotTarget,
  type NameHit,
  nameTarget,
  type SearchResponse,
  type Unplaced,
} from "@/lib/search/data-api";
import { useSearch } from "@/lib/search/use-search";
import { focusMap } from "@/stores/map";
import { parcelAhead } from "../find/parcel-ahead";

type Found = { id: string; icon: IconName; label: string; target: HitTarget };

const ICONS: Record<string, IconName> = { complex: "factory", region: "map", factory: "factory" };

/** 꼭 맞는 것을 앞에. 꼭 맞는 것끼리, 아닌 것끼리는 온 차례 그대로예요. */
const exactFirst = <T,>(items: readonly T[], exact: (item: T) => boolean): T[] =>
  [...items].sort((a, b) => Number(exact(b)) - Number(exact(a)));

const isExact = ({ matched }: NameHit) => matched === "exact";

/** 찾은 것을 묶음으로: 적은 글과 꼭 맞는 주소, 꼭 맞는 이름이 있는 묶음의 차례이고, 비슷하기만 한 주소는 맨 뒤예요. */
function groupsOf(found: SearchResponse, title: (kind: string) => string) {
  const lots = (matched: "exact" | "similar") =>
    lotsFound(found)
      .filter((lot) => lot.matched === matched)
      .map(
        (lot): Found => ({
          id: `lot:${lot.pnu}`,
          icon: "locate",
          label: lot.label,
          target: lotTarget(lot),
        }),
      );
  return [
    { title: title("lot"), items: lots("exact") },
    ...exactFirst(found.groups, ({ hits }) => hits.some(isExact)).map(({ kind, hits }) => ({
      title: title(kind),
      items: exactFirst(hits, isExact).map(
        (hit): Found => ({
          id: `name:${hit.name_id}`,
          icon: ICONS[kind] ?? "locate",
          label: hit.display_name,
          target: nameTarget(hit),
        }),
      ),
    })),
    { title: title("lotSimilar"), items: lots("similar") },
  ];
}

/** 머리의 찾기: 고른 것의 판을 열거나 지도를 그리로 옮겨요. 지도가 아닌 화면에서는 지도로 가요. */
export function Search(): React.ReactElement {
  const t = useTranslations("frame.search");
  const router = useRouter();
  const onMap = isMap(usePathname());
  const { open } = usePanelStack();
  const client = useQueryClient();
  const { text, setText, found, loading } = useSearch();
  const [unplaced, setUnplaced] = useState<Unplaced>();
  const { groups, none } = found.match<{ groups: ReturnType<typeof groupsOf>; none: string }>({
    waiting: () => ({ groups: [], none: t("empty") }),
    lost: () => ({ groups: [], none: t("failed") }),
    read: (all) => ({
      groups: all ? groupsOf(all, (kind) => wordOf(t, `group.${kind}`) ?? kind) : [],
      none: t("empty"),
    }),
  });
  const top = groups[0]?.items[0]?.target;
  const likely = top && "pnu" in top ? top.pnu : undefined;
  useEffect(() => {
    if (likely) parcelAhead(client, likely);
  }, [client, likely]);

  const pick = (id: string) => {
    const target = groups.flatMap(({ items }) => items).find((item) => item.id === id)?.target;
    setText("");
    if (!target) return toast(t("unavailable"), { done: false });
    if ("unplaced" in target) return setUnplaced(target.unplaced);
    if ("focus" in target) {
      focusMap(target.focus);
      if (!onMap) router.push(ROUTES.listings.index as Route);
      return;
    }
    if (target.at) client.setQueryData(complexPointKey(target.panel.id), target.at);
    if (target.pnu) tellNumber(client, target.panel.id, target.pnu);
    if (onMap) return open(target.panel);
    const map = { pathname: ROUTES.listings.index, search: "" };
    router.push(addressOf(map, { v: 1, entries: [target.panel] }) as Route);
  };

  return (
    <>
      <SearchSuggest
        label={t("label")}
        value={text}
        onChange={setText}
        groups={groups}
        loading={loading}
        none={none}
        onPick={pick}
      />
      <Register of={unplaced} onClose={() => setUnplaced(undefined)} />
    </>
  );
}

/** 땅을 못 찾은 공장: 지도로 갈 곳이 없어서, 등록부에 적힌 것을 그 자리에서 보여요. */
function Register({
  of: factory,
  onClose,
}: {
  readonly of: Unplaced | undefined;
  readonly onClose: () => void;
}) {
  const t = useTranslations("frame.search.unplaced");
  const known = (["address", "complex_name", "products"] as const).filter((key) => factory?.[key]);
  return (
    <Dialog open={factory !== undefined} onClose={onClose} title={factory?.name ?? ""}>
      <Stack gap="16">
        <Text as="p" typography="body-small" color="secondary">
          {t("why")}
        </Text>
        {known.length > 0 && <InfoList rows={known.map((key) => [t(key), factory?.[key]])} />}
      </Stack>
    </Dialog>
  );
}

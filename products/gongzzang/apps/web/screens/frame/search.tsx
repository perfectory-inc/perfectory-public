/** @jsxImportSource @perfectory/ui */
"use client";

import { Dialog, type IconName, InfoList, SearchSuggest, Stack, Text, toast } from "@perfectory/ui";
import type { Route } from "next";
import { usePathname, useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { wordOf } from "@/lib/i18n/word-of";
import { jibunOf } from "@/lib/identity/jibun";
import { g1Codec } from "@/lib/panel/codec";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { ROUTES } from "@/lib/routes";
import {
  endedLots,
  type HitTarget,
  type LotHit,
  lotTarget,
  nameTarget,
  oldNumber,
  type SearchResponse,
  type Unplaced,
} from "@/lib/search/data-api";
import { targetOf, useSearch } from "@/lib/search/use-search";
import { focusMap } from "@/stores/map";

type Found = { id: string; icon: IconName; label: string; note?: string; target: HitTarget };

const ICONS: Record<string, IconName> = { complex: "factory", region: "map", factory: "factory" };

/** 찾은 것을 묶음으로: 산업단지와 지역이 먼저, 주소는 그다음이에요. */
function groupsOf(
  found: SearchResponse,
  title: (kind: string) => string,
  /** 지금의 지번과 다른 옛 지번이나, 지금은 없는 지번이라는 말. */
  said: (old: string | null) => string,
) {
  // 옛 번호로 열어요: 판이 그 번호가 어떻게 되었는지 말해요.
  const lotOf = (lot: LotHit, ended = false): Found => {
    const old = oldNumber(lot);
    return {
      id: `lot:${lot.pnu}`,
      icon: "locate",
      label: lot.label,
      ...((ended || old) && { note: said(old) }),
      target: lotTarget({ ...lot, pnu: old ?? lot.pnu }),
    };
  };
  const lots = (matched: "exact" | "similar") =>
    found.lots.filter((lot) => lot.matched === matched).map((lot) => lotOf(lot));
  return [
    ...found.groups.map(({ kind, hits }) => ({
      title: title(kind),
      items: hits.map(
        (hit): Found => ({
          id: `name:${hit.name_id}`,
          icon: ICONS[kind] ?? "locate",
          label: hit.display_name,
          target: nameTarget(hit),
        }),
      ),
    })),
    {
      title: title("lot"),
      items: [...lots("exact"), ...endedLots(found).map((lot) => lotOf(lot, true))],
    },
    { title: title("lotSimilar"), items: lots("similar") },
  ];
}

/** 머리의 찾기: 고른 것의 판을 열거나 지도를 그리로 옮겨요. 지도가 아닌 화면에서는 지도로 가요. */
export function Search(): React.ReactElement {
  const t = useTranslations("frame.search");
  const router = useRouter();
  const onMap = usePathname() === ROUTES.listings.index;
  const { open } = usePanelStack();
  const { text, setText, found, loading, failed } = useSearch();
  const [unplaced, setUnplaced] = useState<Unplaced>();
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const groups = found
    ? groupsOf(
        found,
        (kind) => wordOf(t, `group.${kind}`) ?? kind,
        (old) => (old ? t("was", { old: jibunOf(old, mountain) }) : t("gone")),
      )
    : [];

  const pick = async (id: string) => {
    const picked = groups.flatMap(({ items }) => items).find((item) => item.id === id)?.target;
    setText("");
    const target = await targetOf(picked ?? null);
    if (!target) return toast(t("unavailable"), { done: false });
    if ("unplaced" in target) return setUnplaced(target.unplaced);
    if ("focus" in target) {
      focusMap(target.focus);
      if (!onMap) router.push(ROUTES.listings.index as Route);
      return;
    }
    if (target.at) focusMap(target.at);
    if (onMap) return open(target.panel);
    const opened = new URLSearchParams({ p: g1Codec.serialize({ v: 1, entries: [target.panel] }) });
    router.push(`${ROUTES.listings.index}?${opened}` as Route);
  };

  return (
    <>
      <SearchSuggest
        label={t("label")}
        value={text}
        onChange={setText}
        groups={groups}
        loading={loading}
        none={t(failed ? "failed" : "empty")}
        onPick={(id) => void pick(id)}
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

/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Button,
  Checkbox,
  ChipGroup,
  MapButton,
  Popover,
  SegmentedControl,
  Stack,
  Switch,
  Text,
} from "@perfectory/ui";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { DEAL_KINDS, type DealsOnMap, PER, SINCE, unplacedKinds } from "@/lib/deals/on-map";
import { useDealsOnMap } from "@/lib/deals/use-deals-on-map";
import { MAP_LAYER_COLORS } from "@/lib/map/colors";
import {
  ZONING_FAMILIES,
  zoningFamilyPending,
  zoningPendingLayers,
} from "@/lib/map/zoning-families";
import { DATA_API_SERVING, type DealKind } from "@/lib/search/data-api";
import { Held, OnChip, OnRow, Swatch } from "@/parts/ground";
import { look, type MapLayers, useMapStore } from "@/stores/map";

/** 지도가 그릴 것이 있는 구역들. */
const DRAWN = ZONING_FAMILIES.filter(({ key }) => zoningFamilyPending(key) !== "all");

/** 지도에 겹쳐 볼 것을 고르는 창. 모두 꺼진 채로 시작해요. */
export function Layers({ zoned }: { readonly zoned: boolean }): React.ReactElement | null {
  const t = useTranslations("find.layers");
  const { deals, zones } = useMapStore((state) => state.layers);
  const offered = useMapStore((state) => state.dealsOffered) && DATA_API_SERVING;
  if (!zoned && !offered) return null;
  const on = deals.kinds.length > 0 || zones.length > 0;
  return (
    <Popover
      wide
      title={t("title")}
      placement="left top"
      trigger={<MapButton opens icon="layers" text={t("name")} label={t("open")} on={on} />}
    >
      <Stack gap="32">
        {offered && <Deals deals={deals} />}
        {zoned && <Zones on={zones} />}
      </Stack>
    </Popover>
  );
}

function Note({ children }: { readonly children: ReactNode }) {
  return (
    <Text as="p" typography="caption" color="tertiary">
      {children}
    </Text>
  );
}

function Deals({ deals }: { readonly deals: DealsOnMap }) {
  const t = useTranslations("find.layers");
  const kindOf = useTranslations("find.townDeals.kinds");
  const set = (patch: Partial<DealsOnMap>) => look({ deals: { ...deals, ...patch } });
  const on = deals.kinds.length > 0;
  return (
    <Stack gap="12">
      <Switch
        label={t("deals")}
        help={t("dealsWhat")}
        on={on}
        onChange={(next) => set({ kinds: next ? ["factory"] : [] })}
      />
      {on && (
        <>
          <ChipGroup
            label={t("kinds")}
            options={DEAL_KINDS.map((value) => ({ value, label: kindOf(value) }))}
            value={[...deals.kinds]}
            onChange={(kinds) => set({ kinds })}
          />
          <Stack row wrap gap="8">
            <SegmentedControl
              label={t("perOf")}
              value={deals.per}
              onChange={(per) => set({ per })}
              items={PER.map((value) => ({ value, label: t(`per.${value}`) }))}
            />
            <SegmentedControl
              label={t("sinceOf")}
              value={deals.since}
              onChange={(since) => set({ since })}
              items={SINCE.map((value) => ({ value, label: t(`since.${value}`) }))}
            />
          </Stack>
          <Stack gap="4">
            <Note>{t("perWhat")}</Note>
            <Note>{t("farWhat")}</Note>
            <Note>{t("ageWhat")}</Note>
            <NotOnMap />
          </Stack>
        </>
      )}
    </Stack>
  );
}

/** 지도에 없는 거래. 말없이 빠지면 거래가 없는 땅으로 읽혀요. */
function NotOnMap() {
  const t = useTranslations("find.layers");
  const kindOf = useTranslations("find.townDeals.kinds");
  const { regions, cells } = useDealsOnMap();
  const left = cells.reduce((sum, cell) => sum + cell.left_out_deal_count, 0);
  const said = (unplaced: readonly DealKind[], count: number) => (
    <Stack gap="4">
      {unplaced.length > 0 && (
        <Note>{t("unplaced", { kinds: unplaced.map((kind) => kindOf(kind)).join(", ") })}</Note>
      )}
      {count > 0 && <Note>{t("leftOut", { count })}</Note>}
    </Stack>
  );
  return <Held most={said(DEAL_KINDS, 999_999)}>{said(unplacedKinds(regions), left)}</Held>;
}

function Zones({ on }: { readonly on: MapLayers["zones"] }) {
  const t = useTranslations("find.layers");
  const words = useTranslations("map.zoning");
  return (
    <Stack gap="12">
      <Text typography="body" strong>
        {t("zones")}
      </Text>
      {DRAWN.map(({ key }) => {
        const missing = on.includes(key) ? zoningPendingLayers(key) : [];
        const layers = missing.map((code) => words(`pendingLayers.${code}`)).join("·");
        return (
          <Stack key={key} row between gap="12" align="center">
            <Checkbox
              label={words(`families.${key}`)}
              checked={on.includes(key)}
              onChange={(checked) =>
                look({ zones: checked ? [...on, key] : on.filter((one) => one !== key) })
              }
              {...(layers && { help: words("notYet", { layers }) })}
            />
            <Swatch color={MAP_LAYER_COLORS.zoning[key]} />
          </Stack>
        );
      })}
      <Note>{t("linesNear")}</Note>
    </Stack>
  );
}

/** 지도에 켠 것. 무엇이 겹쳐 있는지 말하고, 누르면 꺼요. `children` 은 그것들을 지도에 그려요. */
export function LayersOn({ children }: { children?: ReactNode }): React.ReactElement | null {
  const t = useTranslations("find.layers");
  const none = useMapStore((state) => state.layers.deals.kinds.length === 0);
  if (none) return null;
  return (
    <OnRow label={t("on")}>
      <DealsOn />
      {children}
      <DealsFailed />
    </OnRow>
  );
}

function DealsOn() {
  const t = useTranslations("find.layers");
  const kindOf = useTranslations("find.townDeals.kinds");
  const { kinds, per, since } = useMapStore((state) => state.layers.deals);
  const [first, second] = kinds;
  if (!first) return null;
  const said = [
    t("dealsOf", { kind: second ? "many" : "one", one: kindOf(first), count: kinds.length }),
    per === "area" && t("per.area"),
    since !== "all" && t(`since.${since}`),
  ];
  const name = said.filter(Boolean).join(" ");
  return (
    <OnChip
      mark={<Swatch />}
      label={t("off", { name })}
      onPress={() => look({ deals: { kinds: [], per, since } })}
    >
      {name}
    </OnChip>
  );
}

/** 늦게 나타나므로 줄의 끝에 서요: 앞의 단추를 밀지 않아요. */
function DealsFailed() {
  const t = useTranslations("find.layers");
  const { failed, again } = useDealsOnMap();
  if (!failed) return null;
  return (
    <Button size="s" color="danger" variant="weak" onPress={again}>
      {t("failed")}
    </Button>
  );
}

/** 지도에 그리다 멈춘 레이어 하나. 지도와 매물은 그대로 있어요. */
export function LayerBroken(): React.ReactElement {
  const t = useTranslations("find.layers");
  return (
    <Button size="s" color="danger" variant="weak" onPress={() => location.reload()}>
      {t("broken")}
    </Button>
  );
}

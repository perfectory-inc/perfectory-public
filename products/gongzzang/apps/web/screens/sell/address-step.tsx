/** @jsxImportSource @perfectory/ui */
"use client";

import { formatArea } from "@perfectory/korean";
import {
  Accordion,
  Button,
  IconButton,
  List,
  ListRow,
  Stack,
  Text,
  TextButton,
  TextField,
  toast,
} from "@perfectory/ui";
import { isWaiting, useReads } from "@perfectory/ui/read";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useCallback, useEffect } from "react";
import { useAddresses } from "@/lib/api/use-addresses";
import { useAsides } from "@/lib/aside";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import { countedIn, type Land, type Lot, landOf, sitesOf } from "@/lib/listings/land";
import { keepsLand, newPlace, type Place } from "@/lib/listings/schema";
import { nameOf, type Parcel, parcelQuery, saidOf } from "@/lib/parcels/parcel";
import { lotsFound, lotTarget, nameTarget, type SearchResponse } from "@/lib/search/data-api";
import { useSearch } from "@/lib/search/use-search";
import { Split } from "@/parts/card";
import { useMapStore } from "@/stores/map";
import { type Asked, useLacks } from "./steps";

/** 찾은 것 가운데 땅을 가리키는 것: 주소와, 그 자리에 선 공장의 이름. */
const hitsOf = (found: SearchResponse) =>
  [
    ...lotsFound(found).map((lot) => ({ id: lot.pnu, label: lot.label, target: lotTarget(lot) })),
    ...found.groups
      .flatMap(({ hits }) => hits)
      .map((hit) => ({ id: hit.name_id, label: hit.display_name, target: nameTarget(hit) })),
  ].flatMap(({ target, ...hit }) =>
    target && "panel" in target && target.panel.kind === "parcel"
      ? [{ ...hit, parcel: target.panel.id }]
      : [],
  );

type Found = {
  readonly hits: ReturnType<typeof hitsOf>;
  /** 찾은 것이 없을 때의 말. */
  readonly none: "none" | "failed";
};

/** 주소를 적어 찾거나 지도에서 땅을 눌러 골라요. 첫 주소가 매물의 주소예요. */
export function AddressStep({ answers, change }: Asked): React.ReactElement {
  const t = useTranslations("sell.address");
  const search = useSearch();
  const lack = useLacks(answers)("places");
  const { places, kept, category } = answers;
  const land = category === "land";
  const keeps = keepsLand(answers);
  const client = useQueryClient();
  // 지도에는 예전 번호가 남아 있고, 나뉘거나 합쳐진 땅을 고를 수도 있어요. 지금 그 자리의 땅을 지금 번호로 담고,
  // 어느 이름으로 골랐든 한 땅은 한 번만 담아요.
  const add = useCallback(
    async (asked: string, label?: string) => {
      const found = await client.fetchQuery(parcelQuery(asked)).catch(() => null);
      const pnu = found?.pnu ?? asked;
      if (!PNU_PATTERN.test(pnu)) return void toast(t("unavailable"), { done: false });
      const numbers = [pnu, asked, ...(found?.numbers ?? []).map((one) => one.pnu)];
      // 고를 때의 이름은 그때 그 땅의 것이라, 다른 땅이 들어섰으면 쓰지 않아요.
      const called = label && !found?.instead_of && { label };
      change((now) =>
        now.places.some((one) => numbers.includes(one.pnu))
          ? now
          : {
              ...now,
              places: [...now.places, { ...newPlace(pnu, now.category === "land"), ...called }],
            },
      );
    },
    [change, client, t],
  );
  const pnus = places.map(({ pnu }) => pnu).join();
  useEffect(
    () =>
      useMapStore.setState({
        picking: { pnus: pnus ? pnus.split(",") : [], onPick: (pnu) => void add(pnu) },
      }),
    [pnus, add],
  );
  useEffect(() => () => useMapStore.setState({ picking: null }), []);

  const reads = useReads(places.map(({ pnu }) => parcelQuery(pnu)));
  const asking = reads.map(isWaiting);
  const parcels = useAsides(reads, "landArea");
  const named = places.map(({ pnu }, at) => ({
    pnu,
    place_id: parcels[at]?.place_id,
    area_m2: saidOf(parcels[at], "land_register")?.area_m2,
    // 땅으로 내놓으면 건물이 함께 선 필지는 세지 않아요.
    sites: land ? undefined : sitesOf(parcels[at]),
  }));
  /** 앞의 주소들이 이미 센 땅. */
  const countedBefore = (at: number) =>
    land ? [] : named.slice(0, at).flatMap((one) => countedIn(one, keeps ? kept : []));

  const { hits, none } = search.found.match<Found>({
    waiting: () => ({ hits: [], none: "none" }),
    lost: () => ({ hits: [], none: "failed" }),
    read: (found) => ({ hits: found ? hitsOf(found) : [], none: "none" }),
  });
  const searched = search.text.trim() !== "" && !search.loading;
  return (
    <Stack gap="16">
      <TextField
        size="l"
        label={t(places.length > 0 ? "more" : "find")}
        help={t("help")}
        value={search.text}
        onChange={search.setText}
        {...(hits.length > 0 ? { check: t("pick") } : lack)}
      />
      {hits.length > 0 && (
        <List>
          {hits.map((hit) => (
            <ListRow
              key={hit.id}
              icon="locate"
              title={hit.label}
              onPress={() => {
                search.setText("");
                void add(hit.parcel, hit.label);
              }}
            />
          ))}
        </List>
      )}
      {searched && hits.length === 0 && (
        <Text as="p" typography="body-small" color="tertiary" role="status">
          {t(none)}
        </Text>
      )}
      {places.map((place, at) => (
        <Chosen
          key={place.pnu}
          place={place}
          main={at === 0 && places.length > 1}
          parcel={parcels[at]}
          asking={asking[at] ?? false}
          within={countedBefore(at).includes(nameOf(named[at] ?? place))}
          land={landOf(named.slice(at, at + 1), {
            counted: countedBefore(at),
            ...(keeps && { kept }),
          })}
          {...(at > 0 && {
            onMain: () =>
              change((now) => ({
                ...now,
                places: [place, ...now.places.filter(({ pnu }) => pnu !== place.pnu)],
              })),
          })}
          {...(keeps && {
            onKeep: (id: string, keep: boolean) =>
              change((now) => ({
                ...now,
                kept: keep ? [...now.kept, id] : now.kept.filter((other) => other !== id),
              })),
          })}
          onRemove={() => {
            const lots = named[at]?.sites?.flatMap((site) => site.lots) ?? [];
            change((now) => ({
              ...now,
              places: now.places.filter(({ pnu }) => pnu !== place.pnu),
              // 다시 고르면 처음처럼 모두 들어 있어요.
              kept: now.kept.filter((id) => !lots.some(({ place_id }) => place_id === id)),
            }));
          }}
        />
      ))}
    </Stack>
  );
}

const area = (m2: number | null) => (m2 ? formatArea(m2) : null);

type Keep = (place_id: string, keep: boolean) => void;

/** 고른 주소 하나: 면적과, 그 건물이 함께 서 있는 다른 필지. */
function Chosen({
  place: { pnu, label },
  parcel,
  main,
  asking,
  within,
  land,
  onMain,
  onKeep,
  onRemove,
}: {
  readonly place: Place;
  /** 그 땅의 답. 아직 안 왔거나 못 읽었으면 없어요. */
  readonly parcel: Parcel | null | undefined;
  readonly main: boolean;
  /** 아직 묻는 중이에요. */
  readonly asking: boolean;
  /** 앞 주소의 땅에 이미 들어 있어요. */
  readonly within: boolean;
  readonly land: Land;
  readonly onMain?: () => void;
  readonly onKeep?: Keep;
  readonly onRemove: () => void;
}) {
  const t = useTranslations("sell.address");
  const [address = ""] = useAddresses([{ pnu, label }]);
  const alone = area(land.named_m2) ?? (parcel !== undefined && t("missing"));
  const notes = [
    asking ? t("loading") : alone,
    saidOf(parcel, "land_register")?.land_category,
    main && t("main"),
  ];
  return (
    <Stack gap="8">
      <Stack row between align="center">
        <Stack grow>
          <Text typography="body" strong>
            {address}
          </Text>
          <Text typography="caption" color="tertiary">
            <Split items={notes} />
          </Text>
        </Stack>
        <IconButton icon="close" size="s" label={t("remove", { address })} onPress={onRemove} />
      </Stack>
      {within && <Note>{t("within")}</Note>}
      {onMain && (
        <TextButton size="body-small" onPress={onMain}>
          {t("makeMain")}
        </TextButton>
      )}
      <Together land={land} {...(onKeep && { onKeep })} />
    </Stack>
  );
}

/** 건물이 함께 서 있는 다른 필지들과, 모두 더한 면적. */
function Together({ land, onKeep }: { readonly land: Land; readonly onKeep?: Keep }) {
  const t = useTranslations("sell.address");
  const lots = [
    ...land.others.map((lot) => ({ lot, out: false })),
    ...land.kept.map((lot) => ({ lot, out: true })),
  ].sort((a, b) => a.lot.pnu.localeCompare(b.lot.pnu));
  if (lots.length === 0) return null;
  const alone = area(land.named_m2);
  const together = land.others.length > 0 && area(land.total_m2);
  const summary = [
    together ? t("total", { area: together }) : alone && t("alone", { area: alone }),
    land.kept.length > 0 && t("kept", { count: land.kept.length }),
  ];
  return (
    <Accordion
      items={[
        {
          id: "lots",
          title: t("lots", { count: lots.length }),
          summary: summary.filter(Boolean).join(" · "),
          open: true,
          children: <Lots lots={lots} {...(onKeep && { onKeep })} />,
        },
      ]}
    />
  );
}

const Note = ({ children }: { readonly children: string }) => (
  <Text as="p" typography="caption" color="tertiary">
    {children}
  </Text>
);

function Lots({
  lots,
  onKeep,
}: {
  readonly lots: readonly { readonly lot: Lot; readonly out: boolean }[];
  readonly onKeep?: Keep;
}) {
  const t = useTranslations("sell.address");
  const addresses = useAddresses(lots.map(({ lot }) => lot.pnu));
  return (
    <Stack gap="12">
      {lots.map(({ lot: { pnu, place_id, area_m2 }, out }, at) => (
        <Stack key={pnu} row between align="center">
          <Stack grow>
            <Text typography="body-small" color={out ? "tertiary" : "primary"}>
              {addresses[at]}
            </Text>
            <Text typography="caption" color="tertiary">
              {area_m2 ? formatArea(area_m2) : t("missing")}
            </Text>
          </Stack>
          {onKeep && place_id && (
            <Button
              size="s"
              color="neutral"
              variant="weak"
              aria-label={t(out ? "putBackOf" : "remove", { address: addresses[at] ?? "" })}
              onPress={() => onKeep(place_id, !out)}
            >
              {t(out ? "putBack" : "takeOut")}
            </Button>
          )}
        </Stack>
      ))}
    </Stack>
  );
}

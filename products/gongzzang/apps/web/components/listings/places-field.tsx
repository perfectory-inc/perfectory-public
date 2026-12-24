"use client";

import { Button, Field } from "@gongzzang/ui";
import { type UseQueryResult, useQueries, useQuery } from "@tanstack/react-query";
import { X } from "lucide-react";
import { useTranslations } from "next-intl";
import { type Ref, useRef, useState } from "react";
import { FoldLine } from "@/components/listings/facilities-fold";
import { SearchBox } from "@/components/listings/search-box";
import { Facts } from "@/components/panels/facts";
import { parcelBuildingSitesQuery } from "@/components/panels/parcel/queries";
import { parcelAddress, parcelQuery } from "@/lib/api/parcels";
import { formatArea } from "@/lib/listings/format";
import { countedIn, type Land, type Lot, landOf } from "@/lib/listings/land";
import { newPlace, type Place } from "@/lib/listings/schema";
import type { BuildingSites } from "@/lib/search/data-api";

/**
 * Where the property is: each address found and shown back with its area, together with the other parcels its buildings
 * stand on. The first is the listing's own.
 */
export function PlacesField({
  value,
  onChange,
  land,
  kept,
  onKept,
  error,
  inputRef,
}: {
  value: readonly Place[];
  onChange: (places: Place[]) => void;
  /** The listing is of land: its addresses are offered as they are. */
  land: boolean;
  /** The parcels under the buildings that the seller keeps, by place. */
  kept: readonly string[];
  /** None where the answer offers no land to keep a parcel of. */
  onKept: ((kept: string[]) => void) | undefined;
  error: string | undefined;
  inputRef: (input: HTMLInputElement | null) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.parcels");
  // What the search called each parcel, for one whose own record cannot be read.
  const [labels, setLabels] = useState<Readonly<Record<string, string>>>({});
  const sites = useQueries({
    queries: value.map(({ pnu }) => ({ ...parcelBuildingSitesQuery(pnu), enabled: !land })),
  });
  const sitesAt = (at: number) => (land ? undefined : sites[at]?.data);
  const countedBefore = (at: number) =>
    value.slice(0, at).flatMap((_, before) => countedIn(sitesAt(before), onKept ? kept : []));
  const search = useRef<HTMLInputElement>(null);
  const searchRef: Ref<HTMLInputElement> = (input) => {
    search.current = input;
    inputRef(input);
  };
  return (
    <Field
      id="places"
      label={t("label")}
      hint={value.length > 0 ? t("hint") : undefined}
      error={error}
    >
      {(control) => (
        <>
          {value.length > 0 && (
            <ul aria-label={t("chosen")} className="flex flex-col gap-3">
              {value.map((place, at) => (
                <ChosenPlace
                  key={place.pnu}
                  pnu={place.pnu}
                  sites={land ? undefined : sites[at]}
                  land={(area_m2) =>
                    landOf([{ pnu: place.pnu, area_m2, sites: sitesAt(at) }], {
                      counted: countedBefore(at),
                      kept: onKept && kept,
                    })
                  }
                  within={countedBefore(at).includes(sitesAt(at)?.pnu ?? place.pnu)}
                  label={labels[place.pnu]}
                  main={at === 0 && value.length > 1}
                  onMain={
                    at > 0
                      ? () => onChange([place, ...value.filter(({ pnu }) => pnu !== place.pnu)])
                      : undefined
                  }
                  onKeep={
                    onKept &&
                    ((id, keep) =>
                      onKept(keep ? [...kept, id] : kept.filter((other) => other !== id)))
                  }
                  onRemove={() => {
                    onChange(value.filter(({ pnu }) => pnu !== place.pnu));
                    // Chosen again, it is whole again.
                    const lots = sitesAt(at)?.sites.flatMap((site) => site.lots) ?? [];
                    onKept?.(kept.filter((id) => !lots.some(({ place_id }) => place_id === id)));
                    // The button pressed is gone: focus goes to the search, not to the page's start.
                    search.current?.focus();
                  }}
                />
              ))}
            </ul>
          )}
          <SearchBox
            parcelsOnly
            placeholder={t(value.length > 0 ? "addAnother" : "placeholder")}
            empty={t("empty")}
            control={control}
            inputRef={searchRef}
            onChoose={(found, label) => {
              if (!("panel" in found)) return;
              const pnu = found.panel.id;
              setLabels((now) => ({ ...now, [pnu]: label }));
              if (!value.some((place) => place.pnu === pnu)) {
                onChange([...value, newPlace(pnu, land)]);
              }
            }}
          />
        </>
      )}
    </Field>
  );
}

type State = "loading" | "unread" | "missing";

/**
 * The area of an address together with the other parcels its buildings stand on, or its own alone when one of them is
 * not known; of an address that stands by itself also its land category.
 */
function PlaceFacts({
  land: { named_m2, others, kept, total_m2 },
  category,
  state,
}: {
  land: Land;
  category: string | null | undefined;
  state: State;
}): React.ReactElement {
  const t = useTranslations("listingForm.parcels");
  const area = (m2: number | null) => (m2 ? formatArea(m2) : null);
  const [alone, together] = [area(named_m2), area(total_m2)];
  const facts =
    others.length === 0
      ? [alone, category]
      : [together ? t("total", { area: together }) : alone && t("alone", { area: alone })];
  const known = facts.filter((fact) => typeof fact === "string");
  if (state === "loading" || known.length === 0) return <>{t(`${state}Facts`)}</>;
  return <Facts of={[...known, ...(kept.length > 0 ? [t("kept", { count: kept.length })] : [])]} />;
}

/** The address's own parcel and the others its buildings stand on, each of those to be kept out of the listing and put back. */
function Lots({
  own,
  land: { named_m2, others, kept },
  onKeep,
}: {
  own: string;
  land: Land;
  onKeep: ((place_id: string, keep: boolean) => void) | undefined;
}): React.ReactElement {
  const t = useTranslations("listingForm.parcels");
  const lots = [
    ...others.map((lot) => ({ lot, out: false })),
    ...kept.map((lot) => ({ lot, out: true })),
  ].sort((a, b) => a.lot.pnu.localeCompare(b.lot.pnu));
  return (
    <ul aria-label={t("lots")} className="mt-2 divide-y divide-hairline border-hairline border-t">
      <LotRow
        lot={{ pnu: own, place_id: null, area_m2: named_m2 }}
        out={false}
        onKeep={undefined}
      />
      {lots.map(({ lot, out }) => (
        <LotRow key={lot.pnu} lot={lot} out={out} onKeep={onKeep} />
      ))}
    </ul>
  );
}

function LotRow({
  lot: { pnu, place_id, area_m2 },
  out,
  onKeep,
}: {
  lot: Lot;
  out: boolean;
  onKeep: ((place_id: string, keep: boolean) => void) | undefined;
}): React.ReactElement {
  const t = useTranslations("listingForm.parcels");
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const dong = useQuery(parcelQuery(pnu)).data?.legal_dong;
  const address = parcelAddress(pnu, dong?.name, mountain);
  return (
    <li className="flex min-h-11 items-center justify-between gap-3 py-1">
      <div className={out ? "text-muted line-through" : "text-ink"}>
        <p>{address}</p>
        <p className="text-muted">{area_m2 ? formatArea(area_m2) : t("missingFacts")}</p>
      </div>
      {onKeep && place_id && (
        <Button
          type="button"
          variant={out ? "link" : "ghost"}
          size={out ? "sm" : "icon"}
          className="shrink-0"
          aria-label={t(out ? "putBack" : "keep", { address })}
          onClick={() => onKeep(place_id, !out)}
        >
          {out ? t("back") : <X className="size-4" aria-hidden="true" />}
        </Button>
      )}
    </li>
  );
}

function ChosenPlace({
  pnu,
  sites,
  land,
  within,
  label,
  main,
  onMain,
  onKeep,
  onRemove,
}: {
  pnu: string;
  /** The read of its buildings' land; undefined for an address offered as land. */
  sites: UseQueryResult<BuildingSites> | undefined;
  /** What its buildings stand on beside it, but for what the addresses before it count. */
  land: (area_m2: number | null | undefined) => Land;
  /** The land of an address before it holds it already. */
  within: boolean;
  label: string | undefined;
  main: boolean;
  onMain: (() => void) | undefined;
  onKeep: ((place_id: string, keep: boolean) => void) | undefined;
  onRemove: () => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.parcels");
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const parcel = useQuery(parcelQuery(pnu));
  const dong = parcel.data?.legal_dong;
  const written = dong ? parcelAddress(pnu, dong.name, mountain) : label;
  const ledger = parcel.data?.characteristics;
  const under = land(ledger?.area_m2);
  const count = under.others.length;
  const address =
    written && count > 0 ? t("withOthers", { address: written, others: count }) : written;
  const state = stateOf(parcel, sites);
  const facts = <PlaceFacts land={under} category={ledger?.land_category} state={state} />;
  return (
    <li className="flex items-start justify-between gap-3 rounded-md border border-hairline bg-surface-soft p-3.5">
      <div className="min-w-0 grow text-body-sm">
        <p className="font-medium text-ink">{address ?? t(state)}</p>
        {address &&
          (count + under.kept.length > 0 ? (
            <details>
              <FoldLine className="text-muted">
                <span>{facts}</span>
              </FoldLine>
              <Lots own={pnu} land={under} onKeep={onKeep} />
            </details>
          ) : (
            <p className="text-muted">{facts}</p>
          ))}
        {within && <p className="text-muted">{t("within")}</p>}
        {sites?.isError && <p className="text-muted">{t("othersUnread")}</p>}
        {main && <p className="text-muted">{t("main")}</p>}
        {onMain && (
          <Button type="button" variant="link" size="sm" className="px-0" onClick={onMain}>
            {t("makeMain")}
          </Button>
        )}
      </div>
      <Button
        type="button"
        variant="ghost"
        size="icon"
        className="shrink-0"
        aria-label={t("remove", { address: written ?? t(state) })}
        onClick={onRemove}
      >
        <X className="size-4" aria-hidden="true" />
      </Button>
    </li>
  );
}

function stateOf(
  parcel: { isPending: boolean; isError: boolean },
  sites: { isPending: boolean } | undefined,
): State {
  if (parcel.isPending || sites?.isPending) return "loading";
  return parcel.isError ? "unread" : "missing";
}

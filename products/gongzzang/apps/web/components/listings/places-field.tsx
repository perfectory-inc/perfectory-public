"use client";

import { Button, Checkbox, Field, LoadFailed, NativeSelect } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import { X } from "lucide-react";
import { useTranslations } from "next-intl";
import { type Ref, useEffect, useId, useRef, useState } from "react";
import { AssetOptions } from "@/components/listings/asset-options";
import { SearchBox } from "@/components/listings/search-box";
import { Facts } from "@/components/panels/facts";
import { useBuildingWords } from "@/components/panels/parcel/building-words";
import { parcelBuildingsQuery } from "@/components/panels/parcel/queries";
import { BuildingNotServedError } from "@/lib/api/building-edge";
import type { Building } from "@/lib/api/buildings";
import { parcelAddress, parcelQuery } from "@/lib/api/parcels";
import { type Asset, type AssetType, optionsOf, withOptions } from "@/lib/listings/asset-fields";
import { formatArea } from "@/lib/listings/format";
import { newAsset, newPlace, OFFERS, type Place } from "@/lib/listings/schema";

/**
 * What a listing offers and where: each address found and shown back with its area, and on it the buildings the
 * register names, all offered until one is taken off. The first address is the listing's own.
 */
export function PlacesField({
  value,
  onChange,
  offers,
  error,
  inputRef,
}: {
  value: readonly Place[];
  onChange: (places: Place[]) => void;
  /** What a newly found address offers at first. */
  offers: AssetType;
  error: string | undefined;
  inputRef: (input: HTMLInputElement | null) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.parcels");
  // What the search called each parcel, for one whose own record cannot be read.
  const [labels, setLabels] = useState<Readonly<Record<string, string>>>({});
  const search = useRef<HTMLInputElement>(null);
  const searchRef: Ref<HTMLInputElement> = (input) => {
    search.current = input;
    inputRef(input);
  };
  return (
    <Field id="places" label={t("label")} hint={t("hint")} error={error}>
      {(control) => (
        <>
          {value.length > 0 && (
            <ul aria-label={t("chosen")} className="flex flex-col gap-3">
              {value.map((place, at) => (
                <ChosenPlace
                  key={place.pnu}
                  place={place}
                  label={labels[place.pnu]}
                  main={at === 0 && value.length > 1}
                  onChange={(changed) =>
                    onChange(value.map((other) => (other.pnu === place.pnu ? changed : other)))
                  }
                  onMain={
                    at > 0
                      ? () => onChange([place, ...value.filter(({ pnu }) => pnu !== place.pnu)])
                      : undefined
                  }
                  onRemove={() => {
                    onChange(value.filter(({ pnu }) => pnu !== place.pnu));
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
                onChange([...value, newPlace(pnu, offers)]);
              }
            }}
          />
        </>
      )}
    </Field>
  );
}

function ChosenPlace({
  place,
  label,
  main,
  onChange,
  onMain,
  onRemove,
}: {
  place: Place;
  label: string | undefined;
  main: boolean;
  onChange: (place: Place) => void;
  onMain: (() => void) | undefined;
  onRemove: () => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.parcels");
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const { pnu } = place;
  const offersId = useId();
  const parcel = useQuery(parcelQuery(pnu));
  const dong = parcel.data?.legal_dong;
  const address = dong ? parcelAddress(pnu, dong.name, mountain) : label;
  const land = parcel.data?.characteristics;
  const facts = [land?.area_m2 ? formatArea(land.area_m2) : null, land?.land_category].filter(
    (fact) => typeof fact === "string",
  );
  return (
    <li className="flex flex-col gap-3 rounded-md border border-hairline bg-surface-soft p-3.5">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0 text-body-sm">
          <p className="font-medium text-ink">
            {address ?? t(parcel.isPending ? "loading" : "unread")}
          </p>
          {address && (
            <p className="text-muted">
              {facts.length > 0 ? (
                <Facts of={facts} />
              ) : (
                t(parcel.isPending ? "loadingFacts" : "noFacts")
              )}
            </p>
          )}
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
          aria-label={t("remove", { address: address ?? t("unread") })}
          onClick={onRemove}
        >
          <X className="size-4" aria-hidden="true" />
        </Button>
      </div>
      <div className="flex flex-col gap-1.5">
        <label htmlFor={offersId} className="font-medium text-body-sm text-ink">
          {t("offers")}
        </label>
        <NativeSelect
          id={offersId}
          value={place.offers}
          onChange={(event) => onChange(newPlace(pnu, event.target.value as AssetType))}
        >
          {OFFERS.map((type) => (
            <option key={type} value={type}>
              {t(`offered.${type}`)}
            </option>
          ))}
        </NativeSelect>
      </div>
      {place.offers === "building" ? (
        <Buildings place={place} onChange={onChange} />
      ) : (
        <Others place={place} assets={place.assets ?? []} onChange={onChange} />
      )}
    </li>
  );
}

/** The buildings the register names on the parcel, and those of the listing it does not. */
function Buildings({
  place,
  onChange,
}: {
  place: Place;
  onChange: (place: Place) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.parcels.buildings");
  const words = useBuildingWords();
  const { pnu, assets } = place;
  const read = useQuery({
    ...parcelBuildingsQuery(pnu),
    retry: (failed, error) => failed < 1 && !(error instanceof BuildingNotServedError),
  });
  const registered =
    read.data?.buildings ?? (read.error instanceof BuildingNotServedError ? NONE : undefined);
  // What was written of a building taken off, for when it is put back.
  const taken = useRef(new Map<string, Asset>());

  useEffect(() => {
    if (assets !== null || !registered) return;
    onChange({
      ...place,
      assets:
        registered.length > 0
          ? registered.map((building) => newAsset("building", pnu, building.register_pk))
          : [newAsset("building", pnu)],
    });
  }, [assets, registered, onChange, place, pnu]);

  if (!registered && read.isLoadingError) {
    return (
      <div className="flex flex-col items-start gap-1">
        <LoadFailed
          className="self-stretch"
          what={t("unread")}
          error={read.error}
          retry={read.refetch}
        />
        {assets === null ? (
          <Button
            type="button"
            variant="link"
            size="sm"
            className="px-0"
            onClick={() => onChange({ ...place, assets: [newAsset("building", pnu)] })}
          >
            {t("without")}
          </Button>
        ) : (
          <Others place={place} assets={assets} onChange={onChange} />
        )}
      </div>
    );
  }
  if (!registered || assets === null) {
    return (
      <p role="status" className="text-body-sm text-muted">
        {t("loading")}
      </p>
    );
  }
  const offered = (building: Building) =>
    assets.find((asset) => asset.building_register_key === building.register_pk);
  const orderOf = (asset: Asset) =>
    registered.findIndex((building) => building.register_pk === asset.building_register_key);
  const toggle = (building: Building, on: boolean) => {
    const key = building.register_pk;
    const asset = offered(building);
    if (asset) taken.current.set(key, asset);
    if (!on) return onChange({ ...place, assets: assets.filter((other) => other !== asset) });
    // Put back where the register lists it, so the first one stays the listing's main asset.
    const after = assets.findIndex((other) => orderOf(other) > registered.indexOf(building));
    const at = after < 0 ? assets.length : after;
    const back = taken.current.get(key) ?? newAsset("building", pnu, key);
    onChange({ ...place, assets: [...assets.slice(0, at), back, ...assets.slice(at)] });
  };
  const others = assets.filter((asset) => orderOf(asset) < 0);
  return (
    <div className="flex flex-col gap-3">
      {registered.length === 0 && <p className="text-body-sm text-muted">{t("none")}</p>}
      {registered.length > 1 && <p className="text-body-sm text-ink">{t("choose")}</p>}
      {registered.length > 0 && (
        <ul aria-label={t("list")} className="flex flex-col gap-3">
          {registered.map((building) => {
            const { name, facts } = words(building);
            const asset = offered(building);
            const said = (
              <span className="min-w-0">
                <span className="block font-medium text-ink">{name}</span>
                <span className="block text-muted">
                  <Facts of={facts} />
                </span>
              </span>
            );
            return (
              <li
                key={building.register_pk}
                className="flex flex-col gap-1 rounded-md bg-canvas px-3 py-2 text-body-sm"
              >
                {registered.length > 1 || !asset ? (
                  <Checkbox
                    checked={asset !== undefined}
                    onChange={(event) => toggle(building, event.target.checked)}
                  >
                    {said}
                  </Checkbox>
                ) : (
                  said
                )}
                {asset && (
                  <Written
                    asset={asset}
                    among={assets}
                    onChange={(to) => onChange({ ...place, assets: swapped(assets, asset, to) })}
                  />
                )}
              </li>
            );
          })}
        </ul>
      )}
      {others.length > 0 && <Others place={place} assets={others} onChange={onChange} unlisted />}
    </div>
  );
}

const NONE: Building[] = [];

const swapped = (assets: readonly Asset[], from: Asset, to: Asset) =>
  assets.map((asset) => (asset === from ? to : asset));

/** An asset's options, and a way to say them as the building before has them. */
function Written({
  asset,
  among,
  onChange,
}: {
  asset: Asset;
  among: readonly Asset[];
  onChange: (asset: Asset) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.options");
  const before = among[among.indexOf(asset) - 1];
  const copied =
    before && before.asset_type === asset.asset_type && Object.keys(optionsOf(asset)).length === 0
      ? optionsOf(before)
      : {};
  return (
    <>
      <AssetOptions asset={asset} onChange={onChange} />
      {Object.keys(copied).length > 0 && (
        <Button
          type="button"
          variant="link"
          size="sm"
          className="self-start px-0"
          onClick={() => onChange(withOptions(asset, copied))}
        >
          {t("sameAsBefore")}
        </Button>
      )}
    </>
  );
}

/** The place's assets no register building stands for: its land, its units, a building the register does not name. */
function Others({
  place,
  assets,
  onChange,
  unlisted = false,
}: {
  place: Place;
  assets: readonly Asset[];
  onChange: (place: Place) => void;
  /** The register answered, and names none of these buildings. */
  unlisted?: boolean;
}): React.ReactElement {
  const t = useTranslations("listingForm.parcels");
  const all = place.assets ?? [];
  const nameOf = ({ asset_type }: Asset, at: number) =>
    t(`other.${unlisted && asset_type === "building" ? "unlisted" : asset_type}`, { n: at + 1 });
  return (
    <div className="flex flex-col gap-3 self-stretch">
      {assets.map((asset, at) => (
        <div
          // biome-ignore lint/suspicious/noArrayIndexKey: an asset has no id of its own; its order is its identity.
          key={at}
          className="flex flex-col gap-1 rounded-md bg-canvas px-3 py-2 text-body-sm"
        >
          <div className="flex items-center justify-between gap-3">
            <span className="font-medium text-ink">{nameOf(asset, at)}</span>
            {all.length > 1 && (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                aria-label={t("removeOther", { what: nameOf(asset, at) })}
                onClick={() =>
                  onChange({ ...place, assets: all.filter((other) => other !== asset) })
                }
              >
                <X className="size-4" aria-hidden="true" />
              </Button>
            )}
          </div>
          <Written
            asset={asset}
            among={all}
            onChange={(changed) => onChange({ ...place, assets: swapped(all, asset, changed) })}
          />
        </div>
      ))}
      {place.offers === "unit" && (
        <Button
          type="button"
          variant="secondary"
          size="sm"
          className="self-start"
          onClick={() => onChange({ ...place, assets: [...all, newAsset("unit", place.pnu)] })}
        >
          {t("addUnit")}
        </Button>
      )}
    </div>
  );
}

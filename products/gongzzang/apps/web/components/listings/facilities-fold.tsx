"use client";

import { Button } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import { ChevronDown } from "lucide-react";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { AssetFields } from "@/components/listings/asset-options";
import { useBuildingWords } from "@/components/panels/parcel/building-words";
import { parcelBuildingsQuery } from "@/components/panels/parcel/queries";
import { parcelAddress, parcelQuery } from "@/lib/api/parcels";
import { type Asset, optionsOf, withOptions } from "@/lib/listings/asset-fields";
import { isLand, type Place } from "@/lib/listings/schema";
import { unitsOf, useUnitWords } from "@/lib/listings/units";

/** A fold's own line, with where it stands. */
function FoldLine({ children, className = "" }: { children: ReactNode; className?: string }) {
  return (
    <summary
      className={`flex cursor-pointer list-none items-center justify-between gap-3 text-ink text-sm pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden ${className}`}
    >
      {children}
      <ChevronDown
        className="size-4 shrink-0 text-muted transition-transform [[open]>summary>&]:rotate-180"
        aria-hidden="true"
      />
    </summary>
  );
}

/** An address over what is written of it, when the listing has more than one. */
export function PlaceName({ pnu }: { pnu: string }): React.ReactElement | null {
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const dong = useQuery(parcelQuery(pnu)).data?.legal_dong;
  return dong ? (
    <p className="text-body-sm text-muted">{parcelAddress(pnu, dong.name, mountain)}</p>
  ) : null;
}

/** What the lines facilities are written of: not the land that goes with a building, unless something is said of it. */
const described = (assets: readonly Asset[]) =>
  assets.filter(
    (asset) => !isLand(asset) || assets.every(isLand) || Object.keys(optionsOf(asset)).length > 0,
  );

/** The facilities of everything offered (floor height, power, cranes…): none of it asked for. */
export function FacilitiesFold({
  places,
  onChange,
}: {
  places: readonly Place[];
  onChange: (places: Place[]) => void;
}): React.ReactElement | null {
  const t = useTranslations("listingForm.options");
  const count = places.flatMap(({ assets }) => described(assets ?? [])).length;
  if (count === 0) return null;
  return (
    <details className="border-hairline border-t pt-4">
      <FoldLine className="font-medium">{t("fold")}</FoldLine>
      <div className="flex flex-col gap-5 pt-4">
        {places.map((place) => (
          <PlaceFacilities
            key={place.pnu}
            place={place}
            named={places.length > 1}
            alone={count === 1}
            onChange={(assets) =>
              onChange(
                places.map((other) => (other.pnu === place.pnu ? { ...other, assets } : other)),
              )
            }
          />
        ))}
      </div>
    </details>
  );
}

function PlaceFacilities({
  place,
  named,
  alone,
  onChange,
}: {
  place: Place;
  named: boolean;
  /** The listing's only line: its fields need no name and no fold of their own. */
  alone: boolean;
  onChange: (assets: Asset[]) => void;
}): React.ReactElement | null {
  const t = useTranslations("listingForm.options");
  const assets = place.assets ?? [];
  const lines = described(assets);
  const nameOf = useAssetNames(place);
  const swap = (from: Asset, to: Asset) =>
    onChange(assets.map((asset) => (asset === from ? to : asset)));
  if (lines.length === 0) return null;
  if (alone && lines[0]) {
    const only = lines[0];
    return <AssetFields asset={only} onChange={(to) => swap(only, to)} />;
  }
  return (
    <div className="flex flex-col gap-2">
      {named && <PlaceName pnu={place.pnu} />}
      {lines.map((asset, at) => {
        const before = lines[at - 1];
        const written = Object.keys(optionsOf(asset)).length;
        const same =
          before?.asset_type === asset.asset_type && written === 0 ? optionsOf(before) : {};
        const name = nameOf(asset, at);
        return (
          <div
            // biome-ignore lint/suspicious/noArrayIndexKey: an asset has no id of its own; its order is its identity.
            key={at}
            className="flex flex-col rounded-md border border-hairline px-3 py-2"
          >
            <details>
              <FoldLine>{written > 0 ? t("written", { name, count: written }) : name}</FoldLine>
              <AssetFields asset={asset} onChange={(to) => swap(asset, to)} />
            </details>
            {Object.keys(same).length > 0 && (
              <Button
                type="button"
                variant="link"
                size="sm"
                className="self-start px-0"
                onClick={() => swap(asset, withOptions(asset, same))}
              >
                {t("sameAsBefore")}
              </Button>
            )}
          </div>
        );
      })}
    </div>
  );
}

/** What to call each line of a place: its unit or building as the register names it, or its kind and number. */
function useAssetNames(place: Place): (asset: Asset, at: number) => string {
  const t = useTranslations("listingForm.options.names");
  const { unit: unitWords } = useUnitWords();
  const buildingWords = useBuildingWords();
  const lined = (place.assets ?? []).some((asset) => !isLand(asset));
  const register = useQuery({ ...parcelBuildingsQuery(place.pnu), enabled: lined }).data;
  const units = register ? unitsOf(register) : [];
  return (asset, at) => {
    const unit = units.find(({ id }) => id === asset.unit_id);
    if (unit) return unitWords(unit).name;
    const building = register?.buildings.find(
      ({ register_pk }) => register_pk === asset.building_register_key,
    );
    if (!building) return t(asset.asset_type, { n: at + 1 });
    const { name, facts } = buildingWords(building);
    return [name, ...facts].join(" · ");
  };
}

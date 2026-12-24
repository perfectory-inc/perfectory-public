"use client";

import { Button } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import { ChevronDown } from "lucide-react";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { FacilityFields } from "@/components/listings/facility-fields";
import { parcelBuildingsQuery, useBuildingWords } from "@/features/parcel";
import { parcelAddress, parcelQuery } from "@/lib/api/parcels";
import { FIELDS, facilitiesOf, type Options, withFacilities } from "@/lib/listings/facilities";
import { useOfferedParts } from "@/lib/listings/offered";
import {
  type CreateListingFormValues,
  isUnit,
  type Place,
  type Space,
} from "@/lib/listings/schema";

/** A fold's own line, with where it stands. */
export function FoldLine({
  children,
  className = "",
}: {
  children: ReactNode;
  className?: string;
}) {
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

/** A parcel's address, in a line of its own; nothing until it is read. */
export function PlaceName({ pnu }: { pnu: string }): React.ReactElement | null {
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const dong = useQuery(parcelQuery(pnu)).data?.legal_dong;
  return dong ? (
    <p className="text-body-sm text-muted">{parcelAddress(pnu, dong.name, mountain)}</p>
  ) : null;
}

const written = (options: object) => Object.keys(options).length;

/** Whether a parcel's own utilities are asked: of land, and of what already says some. */
const asksUtilities = (category: CreateListingFormValues["category"], { utilities }: Place) =>
  category === "land" || written(utilities) > 0;

/** The facilities of everything offered (floor height, power, cranes…): none of it asked for. */
export function FacilitiesFold({
  category,
  places,
  onChange,
}: {
  category: CreateListingFormValues["category"];
  places: readonly Place[];
  onChange: (places: Place[]) => void;
}): React.ReactElement | null {
  const t = useTranslations("listingForm.options");
  const count = places
    .map((place) => (place.spaces?.length ?? 0) + (asksUtilities(category, place) ? 1 : 0))
    .reduce((all, one) => all + one, 0);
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
            utilities={asksUtilities(category, place)}
            onChange={(to) =>
              onChange(places.map((other) => (other.pnu === place.pnu ? to : other)))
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
  utilities,
  onChange,
}: {
  place: Place;
  named: boolean;
  /** The listing's only line: its fields need no name and no fold of their own. */
  alone: boolean;
  utilities: boolean;
  onChange: (place: Place) => void;
}): React.ReactElement | null {
  const t = useTranslations("listingForm.options");
  const ofSpaces = useSpaceLines(place, (spaces) => onChange({ ...place, spaces }));
  const lines: Line[] = [
    ...ofSpaces,
    ...(utilities
      ? [
          {
            kind: "land" as const,
            name: t("names.land"),
            options: place.utilities as Options,
            write: (to: Options) => onChange({ ...place, utilities: to }),
          },
        ]
      : []),
  ];
  const [only] = lines;
  if (!only) return null;
  if (alone) {
    return (
      <FacilityFields fields={FIELDS[only.kind]} options={only.options} onChange={only.write} />
    );
  }
  return (
    <div className="flex flex-col gap-2">
      {named && <PlaceName pnu={place.pnu} />}
      {lines.map(({ kind, name, options, write }, at) => {
        const before = lines[at - 1];
        const count = written(options);
        const same = before?.kind === kind && count === 0 ? before.options : {};
        return (
          <div
            // biome-ignore lint/suspicious/noArrayIndexKey: a line has no id of its own; its order is its identity.
            key={at}
            className="flex flex-col rounded-md border border-hairline px-3 py-2"
          >
            <details>
              <FoldLine>{count > 0 ? t("written", { name, count }) : name}</FoldLine>
              <FacilityFields fields={FIELDS[kind]} options={options} onChange={write} />
            </details>
            {written(same) > 0 && (
              <Button
                type="button"
                variant="link"
                size="sm"
                className="self-start px-0"
                onClick={() => write(same)}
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

/** What facilities are written of at once: a parcel, a unit, a building, or a floor offered whole while its units are alike. */
interface Line {
  readonly kind: keyof typeof FIELDS;
  readonly name: string;
  readonly options: Options;
  readonly write: (options: Options) => void;
}

/** The buildings and units of a place, each as the register names it, or by its kind and number. */
function useSpaceLines(place: Place, onChange: (spaces: Space[]) => void): Line[] {
  const t = useTranslations("listingForm.options.names");
  const buildingWords = useBuildingWords();
  const spaces = place.spaces ?? [];
  const register = useQuery({
    ...parcelBuildingsQuery(place.pnu),
    enabled: spaces.length > 0,
  }).data;
  const units = spaces.filter(isUnit);
  const partsOf = useOfferedParts(units);
  const nameOf = (space: Space, at: number) => {
    const building = register?.buildings.find(
      ({ register_pk }) => register_pk === space.building_register_key,
    );
    if (!building) return t("building", { n: at + 1 });
    const { name, facts } = buildingWords(building);
    return [name, ...facts].join(" · ");
  };
  const alike = (some: readonly Space[]) =>
    new Set(some.map((space) => JSON.stringify(facilitiesOf(space)))).size === 1;
  const line = (kind: "building" | "unit", name: string, of: readonly Space[]): Line[] =>
    of.slice(0, 1).map((first) => ({
      kind,
      name,
      options: facilitiesOf(first),
      write: (to) =>
        onChange(spaces.map((space) => (of.includes(space) ? withFacilities(space, to) : space))),
    }));
  return [
    ...partsOf(units)
      .flatMap((part) =>
        alike(part.spaces) ? [part] : part.spaces.flatMap((unit) => partsOf([unit])),
      )
      .flatMap((part) => line("unit", part.name, part.spaces)),
    ...spaces
      .filter((space) => !isUnit(space))
      .flatMap((space, at) => line("building", nameOf(space, at), [space])),
  ];
}

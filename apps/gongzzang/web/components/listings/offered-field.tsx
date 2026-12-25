"use client";

import { Button, LoadFailed, RadioChip, RadioChips } from "@gongzzang/ui";
import { type UseQueryResult, useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useEffect, useId, useRef } from "react";
import { PlaceName } from "@/components/listings/facilities-fold";
import { WherePicker } from "@/components/listings/where-picker";
import { parcelBuildingsQuery } from "@/features/parcel";
import {
  type CreateListingFormValues,
  isUnit,
  offeredAt,
  type Place,
  SCOPES,
  type Scope,
  type Space,
} from "@/lib/listings/schema";
import { unitsOf } from "@/lib/listings/units";

/**
 * What of the addresses is offered: one question every factory and warehouse is asked, with no answer chosen for it.
 * All of a place is what the register names there; a part opens what there is to pick from.
 */
export function OfferedField({
  scope,
  deal,
  places,
  error,
  missing,
  onChange,
}: {
  scope: CreateListingFormValues["scope"];
  deal: CreateListingFormValues["deal_type"];
  places: readonly Place[];
  error: string | undefined;
  /** The form was refused for its places: one with nothing picked says so. */
  missing: boolean;
  onChange: (places: Place[], scope: CreateListingFormValues["scope"]) => void;
}): React.ReactElement {
  const t = useTranslations(`listingForm.scope.${deal}`);
  const name = useId();
  // What was written of each address, for when another answer or another building brings it back.
  const written = useRef(new Map<string, Space>());
  const was = (pnu: string) => [...written.current.values()].filter((space) => space.pnu === pnu);
  const keep = () => {
    for (const space of places.flatMap(({ spaces }) => spaces ?? [])) {
      const { pnu, unit_id, building_register_key } = space;
      written.current.set([pnu, unit_id, building_register_key].join(), space);
    }
  };
  const answer = (said: Scope) => {
    keep();
    onChange(
      places.map((place) => ({ ...place, spaces: null })),
      said,
    );
  };
  return (
    <div className="flex flex-col gap-4">
      <RadioChips legend={t("question")} error={error}>
        {SCOPES[deal].map((value) => (
          <RadioChip
            key={value}
            name={name}
            checked={scope === value}
            onChange={() => answer(value)}
          >
            {t(value)}
          </RadioChip>
        ))}
      </RadioChips>
      {scope !== null &&
        places.map((place) => (
          <OfferedAt
            key={place.pnu}
            place={place}
            scope={scope}
            deal={deal}
            named={places.length > 1}
            missing={missing}
            was={was}
            onChange={(spaces) => {
              keep();
              onChange(
                places.map((other) => (other.pnu === place.pnu ? { ...other, spaces } : other)),
                scope,
              );
            }}
          />
        ))}
    </div>
  );
}

function OfferedAt({
  place,
  scope,
  deal,
  named,
  missing,
  was,
  onChange,
}: {
  place: Place;
  scope: Scope | "unsaid";
  deal: CreateListingFormValues["deal_type"];
  named: boolean;
  missing: boolean;
  was: (pnu: string) => Space[];
  onChange: (spaces: Space[]) => void;
}): React.ReactElement | null {
  const { pnu, spaces } = place;
  const read = useQuery(parcelBuildingsQuery(pnu));
  const register = read.data;
  useEffect(() => {
    if (spaces !== null || !register) return;
    const keys = register.buildings.map(({ register_pk }) => register_pk);
    onChange(offeredAt(pnu, scope, { keys, divided: unitsOf(register).length > 0 }, was(pnu)));
  }, [spaces, register, onChange, pnu, scope, was]);

  if (spaces !== null && scope !== "part") return null;
  // What is picked needs the register to be read; a building gone on without it does not.
  const unread =
    !register && !spaces?.some((space) => !space.building_register_key && !isUnit(space));
  return (
    <div className="flex flex-col gap-5 rounded-md border border-hairline p-3.5">
      {named && <PlaceName pnu={pnu} />}
      {unread || spaces === null ? (
        <Unread
          read={read}
          missing={missing}
          onWithout={
            spaces === null
              ? () => onChange(offeredAt(pnu, scope, { keys: [], divided: false }, was(pnu)))
              : undefined
          }
        />
      ) : (
        <WherePicker
          pnu={pnu}
          deal={deal}
          register={register}
          spaces={spaces}
          missing={missing}
          was={was}
          onChange={onChange}
        />
      )}
    </div>
  );
}

/** The register still on its way, or not read: to be read again, or gone on without. */
function Unread({
  read,
  missing,
  onWithout,
}: {
  read: Pick<UseQueryResult, "isLoadingError" | "error" | "refetch">;
  missing: boolean;
  onWithout: (() => void) | undefined;
}): React.ReactElement {
  const t = useTranslations("listingForm.buildings");
  if (!read.isLoadingError) {
    return (
      <p role="status" className="text-body-sm text-muted">
        {t("loading")}
      </p>
    );
  }
  return (
    <div className="flex flex-col items-start gap-1" data-invalid={missing ? "" : undefined}>
      <LoadFailed
        className="self-stretch"
        what={t("unread")}
        error={read.error}
        retry={read.refetch}
      />
      {onWithout && (
        <Button type="button" variant="link" size="sm" className="px-0" onClick={onWithout}>
          {t("without")}
        </Button>
      )}
    </div>
  );
}

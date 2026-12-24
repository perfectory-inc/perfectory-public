"use client";

import {
  Button,
  Checkbox,
  Field,
  Input,
  LoadFailed,
  NativeSelect,
  RadioChip,
  RadioChips,
} from "@gongzzang/ui";
import { type UseQueryResult, useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useEffect, useId, useRef, useState } from "react";
import { NumberInput } from "@/components/listings/asset-options";
import { PlaceName } from "@/components/listings/facilities-fold";
import { Question } from "@/components/listings/question";
import { UnitPicker } from "@/components/listings/unit-picker";
import { Facts } from "@/components/panels/facts";
import { useBuildingWords } from "@/components/panels/parcel/building-words";
import { parcelBuildingsQuery } from "@/components/panels/parcel/queries";
import type { Building } from "@/lib/api/buildings";
import { unitFloorRank, unitFloorText } from "@/lib/api/unit-floor";
import type { Asset } from "@/lib/listings/asset-fields";
import {
  type CreateListingFormValues,
  isUnit,
  newAsset,
  offeredAt,
  type Place,
  partUnsaid,
  SCOPES,
  type Scope,
  withPart,
} from "@/lib/listings/schema";
import { floorsOf, type OfferedFloor, sameFloor, unitsOf } from "@/lib/listings/units";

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
  const written = useRef(new Map<string, Asset>());
  const was = (pnu: string) => [...written.current.values()].filter((asset) => asset.pnu === pnu);
  const keep = () => {
    for (const { pnu, assets } of places) {
      for (const asset of assets ?? []) {
        const key = [pnu, asset.asset_type, asset.building_register_key ?? asset.unit_id];
        written.current.set(key.join(), { ...asset, pnu });
      }
    }
  };
  const answer = (said: Scope) => {
    keep();
    onChange(
      places.map(({ pnu }) => ({ pnu, assets: null })),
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
            named={places.length > 1}
            missing={missing}
            was={was}
            onChange={(assets) => {
              keep();
              onChange(
                places.map((other) => (other.pnu === place.pnu ? { ...other, assets } : other)),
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
  named,
  missing,
  was,
  onChange,
}: {
  place: Place;
  scope: Scope | "unsaid";
  named: boolean;
  missing: boolean;
  was: (pnu: string) => Asset[];
  onChange: (assets: Asset[]) => void;
}): React.ReactElement | null {
  const { pnu, assets } = place;
  const read = useQuery(parcelBuildingsQuery(pnu));
  const register = read.data;
  useEffect(() => {
    if (assets !== null || !register) return;
    const keys = register.buildings.map(({ register_pk }) => register_pk);
    onChange(offeredAt(pnu, scope, { keys, divided: unitsOf(register).length > 0 }, was(pnu)));
  }, [assets, register, onChange, pnu, scope, was]);

  if (assets !== null && scope !== "part") return null;
  // What is picked needs the register to be read; a building gone on without it does not.
  const unread =
    !register && !assets?.some((asset) => !asset.building_register_key && !isUnit(asset));
  return (
    <div className="flex flex-col gap-5 rounded-md border border-hairline p-3.5">
      {named && <PlaceName pnu={pnu} />}
      {unread || assets === null ? (
        <Unread
          read={read}
          missing={missing}
          onWithout={
            assets === null
              ? () => onChange(offeredAt(pnu, scope, { keys: [], divided: false }, was(pnu)))
              : undefined
          }
        />
      ) : (
        <PartOf
          pnu={pnu}
          assets={assets}
          buildings={register?.buildings ?? []}
          units={register ? unitsOf(register) : []}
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

/** The part offered: units where the register divides, buildings where there are several, or floors and an area. */
function PartOf({
  pnu,
  assets,
  buildings,
  units,
  missing,
  was,
  onChange,
}: {
  pnu: string;
  assets: readonly Asset[];
  buildings: readonly Building[];
  units: ReturnType<typeof unitsOf>;
  missing: boolean;
  was: (pnu: string) => Asset[];
  onChange: (assets: Asset[]) => void;
}): React.ReactElement {
  if (units.length > 0 || assets.some(isUnit)) {
    return (
      <UnitPicker pnu={pnu} units={units} assets={assets} missing={missing} onChange={onChange} />
    );
  }
  const [only] = assets;
  const several = buildings.length > 1;
  return (
    <>
      {several && (
        <SomeBuildings
          pnu={pnu}
          buildings={buildings}
          assets={assets}
          missing={missing}
          was={was}
          onChange={onChange}
        />
      )}
      {only && assets.length === 1 && (
        <Part
          key={only.building_register_key}
          asset={only}
          floors={floorsOf(
            buildings.find(({ register_pk }) => register_pk === only.building_register_key),
          )}
          several={several}
          missing={missing}
          onChange={(asset) => onChange([asset])}
        />
      )}
    </>
  );
}

/** Which of the buildings the register names on the address. */
function SomeBuildings({
  pnu,
  buildings,
  assets,
  missing,
  was,
  onChange,
}: {
  pnu: string;
  buildings: readonly Building[];
  assets: readonly Asset[];
  missing: boolean;
  was: (pnu: string) => Asset[];
  onChange: (assets: Asset[]) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.buildings");
  const tError = useTranslations("listingForm.errors");
  const words = useBuildingWords();
  const offered = (key: string) => assets.find((asset) => asset.building_register_key === key);
  const press = (pressed: string) => {
    const kept = buildings
      .map(({ register_pk }) => register_pk)
      .filter((key) => (key === pressed) !== (offered(key) !== undefined));
    onChange(
      kept.map((key) => {
        // A floor or an area is said of one building alone.
        const { part: _before, ...whole } =
          offered(key) ??
          was(pnu).find((asset) => asset.building_register_key === key) ??
          newAsset("building", pnu, { building_register_key: key });
        return whole;
      }),
    );
  };
  return (
    <Question
      legend={t("which")}
      error={missing && assets.length === 0 ? tError("buildingUnsaid") : undefined}
    >
      <ul className="flex flex-col gap-2">
        {buildings.map((building) => {
          const { name, facts } = words(building);
          const key = building.register_pk;
          return (
            <li key={key}>
              <Checkbox checked={offered(key) !== undefined} onChange={() => press(key)}>
                <span className="min-w-0">
                  <span className="block font-medium">{name}</span>
                  <span className="block text-muted">
                    <Facts of={facts} />
                  </span>
                </span>
              </Checkbox>
            </li>
          );
        })}
      </ul>
    </Question>
  );
}

/** Which part of the one building: something must be said of the only one, and may be of one among several. */
function Part({
  asset,
  floors: registered,
  several,
  missing,
  onChange,
}: {
  asset: Asset;
  /** The floors the register names, to choose from. */
  floors: readonly OfferedFloor[];
  several: boolean;
  missing: boolean;
  onChange: (asset: Asset) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.part");
  const tError = useTranslations("listingForm.errors");
  const id = useId();
  const { floors, area_m2, unit_name } = asset.part ?? {};
  const say = (said: NonNullable<Asset["part"]>) => {
    const to = withPart(asset, said);
    onChange(several ? to : { ...to, part: to.part ?? {} });
  };
  return (
    <Question
      legend={t(several ? "whichOfOne" : "which")}
      hint={t(several ? "optional" : "either")}
      error={missing && partUnsaid(asset) ? tError("partUnsaid") : undefined}
    >
      <FloorsField
        registered={registered}
        chosen={floors ?? []}
        onChange={(to) => say({ floors: to.length > 0 ? to : undefined })}
      />
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <Field id={`${id}-area`} label={t("area")}>
          {(control) => (
            <NumberInput
              control={control}
              whole={false}
              value={area_m2}
              onChange={(to) => say({ area_m2: to || undefined })}
            />
          )}
        </Field>
        <Field id={`${id}-name`} label={t("unitName")}>
          {(control) => (
            <Input
              {...control}
              maxLength={30}
              placeholder={t("unitNamePlaceholder")}
              value={unit_name ?? ""}
              onChange={(event) => say({ unit_name: event.target.value })}
            />
          )}
        </Field>
      </div>
    </Question>
  );
}

/** The floors offered, chosen from the register's; one it names none of has its floor written. */
function FloorsField({
  registered,
  chosen,
  onChange,
}: {
  registered: readonly OfferedFloor[];
  chosen: readonly OfferedFloor[];
  onChange: (floors: OfferedFloor[]) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.part");
  const tFloor = useTranslations("panels.parcel.floors");
  const [written] = chosen;
  const [kind, setKind] = useState(written?.floor_kind ?? "above_ground");
  // One chosen before the register changed stays in sight, to be taken off.
  const listed = [
    ...registered,
    ...chosen.filter((floor) => !registered.some((other) => sameFloor(floor, other))),
  ].sort((a, b) => unitFloorRank(a) - unitFloorRank(b));
  const isChosen = (floor: OfferedFloor) => chosen.some((other) => sameFloor(floor, other));
  return (
    <fieldset>
      <legend className="mb-2 font-medium text-ink text-sm">{t("floor")}</legend>
      {registered.length > 0 ? (
        <div className="flex flex-wrap gap-x-5 gap-y-2">
          {listed.map((floor) => (
            <Checkbox
              key={`${floor.floor_kind}:${floor.floor_number}`}
              checked={isChosen(floor)}
              onChange={() =>
                onChange(listed.filter((other) => isChosen(other) !== sameFloor(other, floor)))
              }
            >
              {unitFloorText(floor, tFloor)}
            </Checkbox>
          ))}
        </div>
      ) : (
        <div className="grid grid-cols-2 gap-2">
          <NativeSelect
            aria-label={t("floorKind")}
            value={kind}
            onChange={({ target: { value } }) => {
              const to = value === "basement" ? "basement" : "above_ground";
              setKind(to);
              if (written) onChange([{ ...written, floor_kind: to }]);
            }}
          >
            <option value="above_ground">{t("aboveGround")}</option>
            <option value="basement">{t("basement")}</option>
          </NativeSelect>
          <NumberInput
            control={{ "aria-label": t("floorNumber"), placeholder: t("floorNumber") }}
            whole
            value={written?.floor_number}
            onChange={(to) => onChange(to ? [{ floor_kind: kind, floor_number: to }] : [])}
          />
        </div>
      )}
    </fieldset>
  );
}

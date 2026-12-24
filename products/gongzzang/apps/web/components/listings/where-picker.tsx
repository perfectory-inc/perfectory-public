"use client";

import { Button, Checkbox, Field, Input, NativeSelect } from "@gongzzang/ui";
import { ChevronDown, X } from "lucide-react";
import { useTranslations } from "next-intl";
import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { NumberInput } from "@/components/listings/asset-options";
import { Question } from "@/components/listings/question";
import { Facts } from "@/components/panels/facts";
import { useBuildingWords } from "@/components/panels/parcel/building-words";
import type { BuildingUnit } from "@/lib/api/building-units";
import type { BuildingsResponse } from "@/lib/api/buildings";
import type { Asset } from "@/lib/listings/asset-fields";
import {
  type CreateListingFormValues,
  isBuilding,
  isUnit,
  partUnsaid,
} from "@/lib/listings/schema";
import { type OfferedFloor, useUnitWords } from "@/lib/listings/units";
import {
  assetsFor,
  type BuildingLine,
  buildingState,
  type FloorLine,
  floorState,
  linesOf,
  type Picked,
  pickedOf,
  pressBuilding,
  pressFloor,
  pressUnits,
  type Said,
  type State,
  unitGroups,
  unitsIn,
  withFloors,
} from "@/lib/listings/where";

/** The units a number typed finds, drawn at once. */
const SHOWN = 30;

const NOTHING: BuildingsResponse = { buildings: [], unlinked_units: [] };

/**
 * Where in the address the part offered is: its buildings, floors and units as the register names them, in one list of
 * which any line can be picked. Once a unit is, the list folds behind what was picked. Only of a building it does not
 * divide into units are an area and a number written.
 */
export function WherePicker({
  pnu,
  deal,
  register = NOTHING,
  assets,
  missing,
  was,
  onChange,
}: {
  pnu: string;
  deal: CreateListingFormValues["deal_type"];
  register: BuildingsResponse | undefined;
  assets: readonly Asset[];
  /** The form was refused: what is not said yet is told here. */
  missing: boolean;
  was: (pnu: string) => Asset[];
  onChange: (assets: Asset[]) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.where");
  const tError = useTranslations("listingForm.errors");
  const { floorText } = useUnitWords();
  const lines = linesOf(register, floorText);
  const picked = pickedOf(lines, assets);
  const [only] = assets.length === 1 ? assets : [];
  const said = only?.part ?? {};
  const [folded, setFolded] = useState(true);
  // The floors picked of a building not divided are said by the list alone.
  const folds = ({ units, floors }: Picked) => units.size > 0 && floors.size === 0;
  const more = useRef<HTMLButtonElement>(null);
  const [justFolded, setJustFolded] = useState(false);
  useEffect(() => {
    if (!justFolded) return;
    setJustFolded(false);
    // The line pressed is gone, and with it, on a long list, the place on the page: Safari does not keep it.
    more.current?.focus({ preventScroll: true });
    more.current?.scrollIntoView({ block: "center" });
  }, [justFolded]);
  const say = (to: Picked, written: Said = said) => {
    if (!folds(picked) && folds(to)) {
      setFolded(true);
      setJustFolded(true);
    }
    onChange(assetsFor(lines, to, written, pnu, [...assets, ...was(pnu)]));
  };
  const [line] = lines;
  const unsaid = missing ? unsaidOf(assets) : undefined;
  const single = lines.length === 1 && line ? line : undefined;
  return (
    <Question
      legend={t(deal)}
      hint={single && !single.divided ? t("either") : undefined}
      error={unsaid && tError(unsaid)}
    >
      <PickedUnits lines={lines} picked={picked} assets={assets} onChange={say} />
      {folds(picked) && (
        <Button
          ref={more}
          type="button"
          variant="secondary"
          size="sm"
          className="self-start"
          aria-expanded={!folded}
          onClick={() => setFolded(!folded)}
        >
          {t(folded ? "more" : "fold")}
        </Button>
      )}
      {!(folded && folds(picked)) && <Everything lines={lines} picked={picked} onChange={say} />}
      {only && isBuilding(only) && !single?.divided && (
        <PartFields
          said={said}
          hint={single ? undefined : t("some")}
          onChange={(to) => say(picked, { ...said, ...to })}
        />
      )}
    </Question>
  );
}

/** All that can be picked, or of many units those a number typed finds. */
function Everything({
  lines,
  picked,
  onChange,
}: {
  lines: readonly BuildingLine[];
  picked: Picked;
  onChange: (picked: Picked) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.where");
  const [typed, setTyped] = useState("");
  const units = lines.flatMap(unitsIn);
  const [line] = lines;
  return (
    <>
      {units.length > SHOWN && (
        <Input
          type="search"
          aria-label={t("find")}
          placeholder={t("find")}
          value={typed}
          onChange={(event) => setTyped(event.target.value)}
          // Enter here would send the whole form.
          onKeyDown={(event) => event.key === "Enter" && event.preventDefault()}
        />
      )}
      {typed.trim() ? (
        <Found
          units={units}
          typed={typed}
          picked={picked}
          onPress={(unit) => onChange(pressUnits(picked, [unit]))}
        />
      ) : lines.length === 1 && line ? (
        <Floors line={line} picked={picked} onChange={onChange} />
      ) : (
        <ul className="divide-y divide-hairline">
          {lines.map((building) => (
            <BuildingRow
              key={building.building?.register_pk ?? ""}
              line={building}
              picked={picked}
              onChange={onChange}
            />
          ))}
        </ul>
      )}
    </>
  );
}

/** What is still to be said of a part: where it is, or of the only building which floor, area or number. */
function unsaidOf(assets: readonly Asset[]): "whereUnsaid" | "partUnsaid" | undefined {
  if (assets.length === 0) return "whereUnsaid";
  return assets.some(partUnsaid) ? "partUnsaid" : undefined;
}

/** A line of the list: picked by itself, and opened to what is under it. */
function Row({
  state,
  onPress,
  opens,
  under,
  children,
}: {
  state: State;
  onPress: () => void;
  /** What the button that opens it says and is called; none for a line with nothing under it. */
  opens?: { text: string; name: string };
  under?: () => ReactNode;
  children: ReactNode;
}): React.ReactElement {
  // One picked in part shows which part.
  const [open, setOpen] = useState(state === "some");
  return (
    <li className="py-1.5">
      <div className="flex items-center justify-between gap-3">
        <Checkbox
          className="min-w-0 grow"
          checked={state === "all"}
          onChange={onPress}
          ref={(box) => {
            if (box) box.indeterminate = state === "some";
          }}
        >
          {children}
        </Checkbox>
        {opens && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="shrink-0 text-muted"
            aria-expanded={open}
            aria-label={opens.name}
            onClick={() => setOpen(!open)}
          >
            {opens.text}
            <ChevronDown
              className={`size-4 transition-transform ${open ? "rotate-180" : ""}`}
              aria-hidden="true"
            />
          </Button>
        )}
      </div>
      {open && under?.()}
    </li>
  );
}

function BuildingRow({
  line,
  picked,
  onChange,
}: {
  line: BuildingLine;
  picked: Picked;
  onChange: (picked: Picked) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.where");
  const words = useBuildingWords();
  const { building, floors, divided } = line;
  const said = building ? words(building) : { name: t("noBuilding"), facts: [] };
  // The units say what their building is called; the building's own record does not.
  const dong = divided && building ? (building.units[0]?.dong_name.trim() ?? "") : "";
  const name = dong || said.name;
  return (
    <Row
      state={buildingState(picked, line)}
      onPress={() => onChange(pressBuilding(picked, line))}
      opens={
        divided || floors.length > 1
          ? { text: t("floors"), name: t("openFloors", { name }) }
          : undefined
      }
      under={() => (
        <div className="pl-8">
          <Floors line={line} picked={picked} onChange={onChange} />
        </div>
      )}
    >
      <span className="min-w-0">
        <span className="block font-medium">{name}</span>
        {said.facts.length > 0 && (
          <span className="block text-muted">
            <Facts of={dong ? [said.name, ...said.facts] : said.facts} />
          </span>
        )}
      </span>
    </Row>
  );
}

/** A building's floors, each opened to its units; where the register names no floor, one is written. */
function Floors({
  line,
  picked,
  onChange,
}: {
  line: BuildingLine;
  picked: Picked;
  onChange: (picked: Picked) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.where");
  const chosen = picked.floors.get(line.building?.register_pk ?? "") ?? [];
  if (line.floors.length === 0) {
    return (
      <WrittenFloor
        floor={chosen[0]}
        onChange={(floor) => onChange(withFloors(picked, line, floor ? [floor] : []))}
      />
    );
  }
  return (
    <ul className="divide-y divide-hairline">
      {line.floors.map((floor) => {
        const { text, floor: whole, units } = floor;
        const name = text ?? t("noFloor");
        return (
          <Row
            key={name}
            state={floorState(picked, line, floor)}
            onPress={() =>
              onChange(whole ? pressFloor(picked, line, whole) : pressUnits(picked, units))
            }
            opens={
              whole
                ? undefined
                : {
                    text: t("units", { count: units.length }),
                    name: t("openUnits", { name, count: units.length }),
                  }
            }
            under={() => (
              <Units
                floor={floor}
                picked={picked}
                onPress={(unit) => onChange(pressUnits(picked, [unit]))}
              />
            )}
          >
            <span className="font-medium">{name}</span>
          </Row>
        );
      })}
    </ul>
  );
}

function Units({
  floor,
  picked,
  onPress,
}: {
  floor: FloorLine;
  picked: Picked;
  onPress: (unit: BuildingUnit) => void;
}): React.ReactElement {
  const words = useUnitWords();
  return (
    <ul className="pl-8">
      {floor.units.map((unit) => {
        const { ho, area } = words.unit(unit);
        return (
          <li key={unit.id} className="py-1.5">
            <UnitBox name={ho} facts={area ? [area] : []} on={picked.units.has(unit.id)}>
              {() => onPress(unit)}
            </UnitBox>
          </li>
        );
      })}
    </ul>
  );
}

function UnitBox({
  name,
  facts,
  on,
  children: onPress,
}: {
  name: string;
  facts: readonly string[];
  on: boolean;
  children: () => void;
}): React.ReactElement {
  return (
    <Checkbox className="justify-between" checked={on} onChange={onPress}>
      <span className="font-medium">{name}</span>
      <span className="ml-auto text-right text-muted">
        <Facts of={facts} />
      </span>
    </Checkbox>
  );
}

/** The units whose name holds the number typed, over every building and floor. */
function Found({
  units,
  typed,
  picked,
  onPress,
}: {
  units: readonly BuildingUnit[];
  typed: string;
  picked: Picked;
  onPress: (unit: BuildingUnit) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.where");
  const words = useUnitWords();
  const wanted = typed.replace(/\s/g, "");
  const found = units
    .map((unit) => ({ unit, ...words.unit(unit) }))
    .filter(({ name }) => name.replace(/\s/g, "").includes(wanted));
  return (
    <>
      <ul aria-label={t("found")} className="divide-y divide-hairline">
        {found.slice(0, SHOWN).map(({ unit, name, facts }) => (
          <li key={unit.id} className="py-1.5">
            <UnitBox name={name} facts={facts} on={picked.units.has(unit.id)}>
              {() => onPress(unit)}
            </UnitBox>
          </li>
        ))}
      </ul>
      {(found.length === 0 || found.length > SHOWN) && (
        <p role="status" className="text-body-sm text-muted">
          {found.length === 0 ? t("none") : t("rest", { count: found.length - SHOWN })}
        </p>
      )}
    </>
  );
}

/** The units picked, a whole floor as one, each to be taken off again. */
function PickedUnits({
  lines,
  picked,
  assets,
  onChange,
}: {
  lines: readonly BuildingLine[];
  picked: Picked;
  assets: readonly Asset[];
  onChange: (picked: Picked) => void;
}): React.ReactElement | null {
  const t = useTranslations("listingForm.where");
  const words = useUnitWords();
  const groups = unitGroups(lines, picked.units).map(({ whole, units }) => {
    const { name, facts } = words.group({ whole, units });
    return { ids: units.map(({ id }) => id), name, facts };
  });
  const named = new Set(groups.flatMap(({ ids }) => ids));
  // One the register no longer names.
  const gone = assets
    .filter(isUnit)
    .flatMap(({ unit_id }) => (unit_id && !named.has(unit_id) ? [unit_id] : []))
    .map((id, at) => ({ ids: [id], name: t("unnamed", { n: at + 1 }), facts: [] }));
  if (groups.length + gone.length === 0) return null;
  return (
    <ul aria-label={t("chosen")} className="divide-y divide-hairline">
      {[...groups, ...gone].map(({ ids, name, facts }) => (
        <li key={ids[0]} className="flex items-center justify-between gap-3 py-1 text-body-sm">
          <span className="min-w-0">
            <Facts of={[name, ...facts]} />
          </span>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            aria-label={t("remove", { name })}
            onClick={() =>
              onChange({
                ...picked,
                units: new Set([...picked.units].filter((id) => !ids.includes(id))),
              })
            }
          >
            <X className="size-4" aria-hidden="true" />
          </Button>
        </li>
      ))}
    </ul>
  );
}

/** The area and the number of what is offered of a building the register does not divide. */
function PartFields({
  said: { area_m2, unit_name },
  hint,
  onChange,
}: {
  said: Said;
  hint: string | undefined;
  onChange: (said: Said) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.where");
  const id = useId();
  return (
    <div className="flex flex-col gap-3">
      {hint && <p className="text-body-sm text-muted">{hint}</p>}
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <Field id={`${id}-area`} label={t("area")}>
          {(control) => (
            <NumberInput
              control={control}
              whole={false}
              value={area_m2}
              onChange={(to) => onChange({ area_m2: to || undefined })}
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
              onChange={(event) => onChange({ unit_name: event.target.value })}
            />
          )}
        </Field>
      </div>
    </div>
  );
}

/** The floor of a building the register names none of. */
function WrittenFloor({
  floor,
  onChange,
}: {
  floor: OfferedFloor | undefined;
  onChange: (floor: OfferedFloor | undefined) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.where");
  const [kind, setKind] = useState(floor?.floor_kind ?? "above_ground");
  return (
    <fieldset>
      <legend className="mb-2 font-medium text-ink text-sm">{t("floor")}</legend>
      <div className="grid grid-cols-2 gap-2">
        <NativeSelect
          aria-label={t("floorKind")}
          value={kind}
          onChange={({ target: { value } }) => {
            const to = value === "basement" ? "basement" : "above_ground";
            setKind(to);
            if (floor) onChange({ ...floor, floor_kind: to });
          }}
        >
          <option value="above_ground">{t("aboveGround")}</option>
          <option value="basement">{t("basement")}</option>
        </NativeSelect>
        <NumberInput
          control={{ "aria-label": t("floorNumber"), placeholder: t("floorNumber") }}
          whole
          value={floor?.floor_number}
          onChange={(to) => onChange(to ? { floor_kind: kind, floor_number: to } : undefined)}
        />
      </div>
    </fieldset>
  );
}

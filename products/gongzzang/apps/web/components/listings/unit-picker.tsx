"use client";

import { Button, Checkbox, Input } from "@gongzzang/ui";
import { X } from "lucide-react";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { Question } from "@/components/listings/question";
import { Facts } from "@/components/panels/facts";
import type { BuildingUnit } from "@/lib/api/building-units";
import type { Asset } from "@/lib/listings/asset-fields";
import { isUnit, newAsset } from "@/lib/listings/schema";
import { useUnitWords } from "@/lib/listings/units";

/** The units drawn at once; a building can have thousands, and a number typed finds the rest. */
const SHOWN = 30;

/** Which of the building's units the listing offers: found by number, several at once. */
export function UnitPicker({
  pnu,
  units,
  assets,
  missing,
  onChange,
}: {
  pnu: string;
  units: readonly BuildingUnit[];
  assets: readonly Asset[];
  /** The form was refused: with no unit chosen, that is said here. */
  missing: boolean;
  onChange: (assets: Asset[]) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.units");
  const words = useUnitWords();
  const [typed, setTyped] = useState("");
  const tError = useTranslations("listingForm.errors");
  const chosen = assets.filter(isUnit);
  const named = units.map((unit) => ({ unit, ...words.unit(unit) }));
  const wanted = typed.replace(/\s/g, "");
  const found = named.filter(({ name }) => name.replace(/\s/g, "").includes(wanted));
  const nameOf = (asset: Asset, at: number) =>
    named.find(({ unit }) => unit.id === asset.unit_id)?.name ?? t("unnamed", { n: at + 1 });
  const without = (asset: Asset) => chosen.filter((other) => other !== asset);
  return (
    <Question
      legend={t("which")}
      error={missing && chosen.length === 0 ? tError("unitUnsaid") : undefined}
    >
      {chosen.length > 0 && (
        <ul aria-label={t("chosen")} className="flex flex-wrap gap-2">
          {chosen.map((asset, at) => (
            <li key={asset.unit_id ?? at}>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                aria-label={t("remove", { name: nameOf(asset, at) })}
                onClick={() => onChange(without(asset))}
              >
                {nameOf(asset, at)}
                <X className="size-4" aria-hidden="true" />
              </Button>
            </li>
          ))}
        </ul>
      )}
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
      <ul aria-label={t("list")} className="divide-y divide-hairline">
        {found.slice(0, SHOWN).map(({ unit, name, facts }) => {
          const asset = chosen.find(({ unit_id }) => unit_id === unit.id);
          return (
            <li key={unit.id} className="py-1.5">
              <Checkbox
                className="justify-between"
                checked={asset !== undefined}
                onChange={() =>
                  onChange(
                    asset
                      ? without(asset)
                      : [...chosen, newAsset("unit", pnu, { unit_id: unit.id })],
                  )
                }
              >
                <span className="font-medium">{name}</span>
                <span className="ml-auto text-right text-muted">
                  <Facts of={facts} />
                </span>
              </Checkbox>
            </li>
          );
        })}
      </ul>
      {units.length > 0 && (found.length === 0 || found.length > SHOWN) && (
        <p role="status" className="text-body-sm text-muted">
          {found.length === 0 ? t("none") : t("rest", { count: found.length - SHOWN })}
        </p>
      )}
    </Question>
  );
}

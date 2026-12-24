"use client";

import { Button, Checkbox, Field, Input, NativeSelect } from "@gongzzang/ui";
import { X } from "lucide-react";
import { useTranslations } from "next-intl";
import { useId } from "react";
import {
  type Asset,
  FIELDS,
  FIRST_FIELDS,
  type FieldKind,
  optionsOf,
  withOption,
  withOptions,
} from "@/lib/listings/asset-fields";

type Crane = { lifting_type?: string; capacity_ton?: number };

/** What an asset has (its floor height, power, cranes…): none of it asked for, folded until opened. */
export function AssetOptions({
  asset,
  onChange,
}: {
  asset: Asset;
  onChange: (asset: Asset) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.options");
  const options = optionsOf(asset);
  const asked = Object.entries(FIELDS[asset.asset_type]).filter(
    ([name, kind]) => kind !== "kept" && (kind !== "held" || options[name] === true),
  );
  const fields = (some: typeof asked) => (
    <div className="grid grid-cols-1 gap-4 pt-3 sm:grid-cols-2">
      {some.map(([name, kind]) => (
        <OptionField
          key={name}
          name={name}
          kind={kind}
          value={options[name]}
          onChange={(value) => onChange(withOptions(asset, withOption(options, name, value)))}
        />
      ))}
    </div>
  );
  const written = Object.keys(options).length;
  return (
    <details>
      <summary className="flex cursor-pointer items-center text-body-sm text-ink underline underline-offset-2 pointer-coarse:min-h-11">
        {written > 0 ? t("written", { count: written }) : t("open")}
      </summary>
      {fields(asked.slice(0, FIRST_FIELDS))}
      {asked.length > FIRST_FIELDS && (
        <details className="mt-3">
          <summary className="flex cursor-pointer items-center text-body-sm text-ink underline underline-offset-2 pointer-coarse:min-h-11">
            {t("more")}
          </summary>
          {fields(asked.slice(FIRST_FIELDS))}
        </details>
      )}
    </details>
  );
}

function OptionField({
  name,
  kind,
  value,
  onChange,
}: {
  name: string;
  kind: FieldKind;
  value: unknown;
  onChange: (value: unknown) => void;
}): React.ReactElement {
  const t = useTranslations("listings");
  const tForm = useTranslations("listingForm");
  const id = useId();
  const label = t(`fields.${name}` as Parameters<typeof t>[0]);
  if (kind === "yes" || kind === "held") {
    return (
      <Checkbox checked={value === true} onChange={(event) => onChange(event.target.checked)}>
        {label}
      </Checkbox>
    );
  }
  if (kind === "number" || kind === "count") {
    return (
      <Field id={id} label={label}>
        {(control) => (
          <NumberInput
            control={control}
            whole={kind === "count"}
            value={value}
            onChange={onChange}
          />
        )}
      </Field>
    );
  }
  if (kind === "cranes") {
    return <Cranes legend={label} cranes={(value ?? []) as Crane[]} onChange={onChange} />;
  }
  const words = Object.entries(
    t.raw(`values.${name}` as Parameters<typeof t.raw>[0]) as Record<string, string>,
  );
  if (kind === "one") {
    return (
      <Field id={id} label={label}>
        {(control) => (
          <NativeSelect
            {...control}
            value={(value as string | undefined) ?? ""}
            onChange={(event) => onChange(event.target.value || null)}
          >
            <option value="">{tForm("labels.selectPlaceholder")}</option>
            {words.map(([key, word]) => (
              <option key={key} value={key}>
                {word}
              </option>
            ))}
          </NativeSelect>
        )}
      </Field>
    );
  }
  const chosen = (value ?? []) as readonly string[];
  return (
    <fieldset className="sm:col-span-2">
      <legend className="mb-2 text-sm font-medium text-ink">{label}</legend>
      <div className="flex flex-wrap gap-x-5 gap-y-2">
        {words.map(([key, word]) => (
          <Checkbox
            key={key}
            checked={chosen.includes(key)}
            onChange={(event) =>
              onChange(
                event.target.checked ? [...chosen, key] : chosen.filter((other) => other !== key),
              )
            }
          >
            {word}
          </Checkbox>
        ))}
      </div>
    </fieldset>
  );
}

function NumberInput({
  control,
  whole,
  value,
  onChange,
}: {
  control: React.ComponentProps<typeof Input>;
  whole: boolean;
  value: unknown;
  onChange: (value: number | null) => void;
}): React.ReactElement {
  return (
    <Input
      {...control}
      type="number"
      min={0}
      step={whole ? 1 : "any"}
      inputMode={whole ? "numeric" : "decimal"}
      value={typeof value === "number" ? value : ""}
      onChange={({ target: { valueAsNumber: typed } }) => {
        if (Number.isNaN(typed)) onChange(null);
        else onChange(Math.abs(whole ? Math.trunc(typed) : typed));
      }}
    />
  );
}

/** Its kind, what it lifts, and the button that takes it off; the head has the first two. */
const CRANE_ROW = "grid grid-cols-[1fr_1fr_2.75rem] items-center gap-2";

/** Each hoist or crane: which it is and, when known, what it lifts. */
function Cranes({
  legend,
  cranes,
  onChange,
}: {
  legend: string;
  cranes: readonly Crane[];
  onChange: (cranes: readonly Crane[]) => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.options.cranes");
  const tKind = useTranslations("listings.values.lifting_type");
  const change = (at: number, crane: Crane) =>
    onChange(cranes.map((other, index) => (index === at ? crane : other)));
  return (
    <fieldset className="flex flex-col gap-2 sm:col-span-2">
      <legend className="mb-2 text-sm font-medium text-ink">{legend}</legend>
      {cranes.length > 0 && (
        <div aria-hidden="true" className={`${CRANE_ROW} text-caption text-muted`}>
          <span>{t("kind")}</span>
          <span>{t("capacity")}</span>
        </div>
      )}
      {cranes.map((crane, at) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: a crane has no id of its own.
        <div key={at} className={CRANE_ROW}>
          <NativeSelect
            aria-label={t("nth", { n: at + 1, what: t("kind") })}
            value={crane.lifting_type ?? ""}
            onChange={(event) => change(at, { ...crane, lifting_type: event.target.value })}
          >
            <option value="hoist">{tKind("hoist")}</option>
            <option value="crane">{tKind("crane")}</option>
          </NativeSelect>
          <NumberInput
            control={{ "aria-label": t("nth", { n: at + 1, what: t("capacity") }) }}
            whole={false}
            value={crane.capacity_ton}
            onChange={(tons) => {
              const { capacity_ton: _before, ...rest } = crane;
              change(at, tons === null ? rest : { ...rest, capacity_ton: tons });
            }}
          />
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="shrink-0"
            aria-label={t("remove", { n: at + 1 })}
            onClick={() => onChange(cranes.filter((_, index) => index !== at))}
          >
            <X className="size-4" aria-hidden="true" />
          </Button>
        </div>
      ))}
      <Button
        type="button"
        variant="secondary"
        size="sm"
        className="self-start"
        onClick={() => onChange([...cranes, { lifting_type: "hoist" }])}
      >
        {t("add")}
      </Button>
    </fieldset>
  );
}

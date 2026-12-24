"use client";

import { Button, Field } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import { X } from "lucide-react";
import { useTranslations } from "next-intl";
import { type Ref, useRef, useState } from "react";
import { SearchBox } from "@/components/listings/search-box";
import { Facts } from "@/components/panels/facts";
import { parcelAddress, parcelQuery } from "@/lib/api/parcels";
import { formatArea } from "@/lib/listings/format";
import { newPlace, type Place } from "@/lib/listings/schema";

/** Where the property is: each address found and shown back with its area. The first is the listing's own. */
export function PlacesField({
  value,
  onChange,
  land,
  error,
  inputRef,
}: {
  value: readonly Place[];
  onChange: (places: Place[]) => void;
  /** The listing is of land: its addresses are offered as they are. */
  land: boolean;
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
                  label={labels[place.pnu]}
                  main={at === 0 && value.length > 1}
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
                onChange([...value, newPlace(pnu, land)]);
              }
            }}
          />
        </>
      )}
    </Field>
  );
}

function ChosenPlace({
  pnu,
  label,
  main,
  onMain,
  onRemove,
}: {
  pnu: string;
  label: string | undefined;
  main: boolean;
  onMain: (() => void) | undefined;
  onRemove: () => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.parcels");
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const parcel = useQuery(parcelQuery(pnu));
  const dong = parcel.data?.legal_dong;
  const address = dong ? parcelAddress(pnu, dong.name, mountain) : label;
  const state = parcel.isPending ? "loading" : parcel.isError ? "unread" : "missing";
  const ledger = parcel.data?.characteristics;
  const facts = [ledger?.area_m2 ? formatArea(ledger.area_m2) : null, ledger?.land_category].filter(
    (fact) => typeof fact === "string",
  );
  return (
    <li className="flex items-start justify-between gap-3 rounded-md border border-hairline bg-surface-soft p-3.5">
      <div className="min-w-0 text-body-sm">
        <p className="font-medium text-ink">{address ?? t(state)}</p>
        {address && (
          <p className="text-muted">
            {facts.length > 0 ? <Facts of={facts} /> : t(`${state}Facts`)}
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
        aria-label={t("remove", { address: address ?? t(state) })}
        onClick={onRemove}
      >
        <X className="size-4" aria-hidden="true" />
      </Button>
    </li>
  );
}

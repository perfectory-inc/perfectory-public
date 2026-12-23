"use client";

import { Button, Field } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import { X } from "lucide-react";
import { useTranslations } from "next-intl";
import { type Ref, useRef, useState } from "react";
import { SearchBox } from "@/components/listings/search-box";
import { parcelAddress, parcelQuery } from "@/lib/api/parcels";
import { formatAreaM2, formatAreaPyeong } from "@/lib/listings/format";

/** Where a listing is: its parcels, each found by address and shown back with its address and area to check. */
export function ParcelsField({
  value,
  onChange,
  error,
  inputRef,
}: {
  value: readonly string[];
  onChange: (pnus: string[]) => void;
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
    <Field id="parcels" label={t("label")} hint={t("hint")} error={error}>
      {(control) => (
        <>
          {value.length > 0 && (
            <ul aria-label={t("chosen")} className="flex flex-col gap-2">
              {value.map((pnu) => (
                <ChosenParcel
                  key={pnu}
                  pnu={pnu}
                  label={labels[pnu]}
                  onRemove={() => {
                    onChange(value.filter((other) => other !== pnu));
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
              if (!value.includes(pnu)) onChange([...value, pnu]);
            }}
          />
        </>
      )}
    </Field>
  );
}

function ChosenParcel({
  pnu,
  label,
  onRemove,
}: {
  pnu: string;
  label: string | undefined;
  onRemove: () => void;
}): React.ReactElement {
  const t = useTranslations("listingForm.parcels");
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const parcel = useQuery(parcelQuery(pnu));
  const dong = parcel.data?.legal_dong;
  const address = dong ? parcelAddress(pnu, dong.name, mountain) : label;
  const land = parcel.data?.characteristics;
  const facts = [
    land?.area_m2 ? `${formatAreaM2(land.area_m2)} (${formatAreaPyeong(land.area_m2)})` : null,
    land?.land_category,
  ].filter(Boolean);
  return (
    <li className="flex items-center justify-between gap-3 rounded-md border border-hairline bg-surface-soft py-2 pr-2 pl-3.5">
      <div className="min-w-0 text-body-sm">
        <p className="font-medium text-ink">
          {address ?? t(parcel.isPending ? "loading" : "unread")}
        </p>
        {address && (
          <p className="text-muted">
            {facts.join(" · ") || t(parcel.isPending ? "loadingFacts" : "noFacts")}
          </p>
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
    </li>
  );
}

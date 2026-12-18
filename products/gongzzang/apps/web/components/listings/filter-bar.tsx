"use client";
import {
  MultiSelect,
  RangeSlider,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import {
  type FilterControl,
  filterControls,
  positionsFromRange,
  rangeFromPositions,
  sliderValue,
} from "@/lib/listings/filter-panel";
import type { ListingFilters, ListingFiltersPatch, RangeValue } from "@/lib/listings/filters";
import { formatAreaM2, formatPriceKrw } from "@/lib/listings/format";
import { useListingsStore } from "@/stores/listings";

const CONTROLS = filterControls();
const ANY = "__any__";

/** How a slider unit the contract names reads on screen. */
const UNIT_FORMATS: Record<string, (value: number) => string> = {
  krw: formatPriceKrw,
  m2: formatAreaM2,
  krw_per_m2: (value) => `${formatPriceKrw(value)}/㎡`,
};

/**
 * 상단 필터 막대. 필터는 매물 계약(platforms/foundation-platform/config/listing.contract.json 의 x-listing.filter)이 그린다:
 * 필터를 하나 더하면 계약 속성 하나뿐이고 이 파일은 바뀌지 않는다. 목록은 id 가 새것부터다(정렬 없음).
 */
export function FilterBar() {
  const t = useTranslations("listings");
  const filters = useListingsStore((s) => s.filters);
  const patch = useListingsStore((s) => s.patchFilters);

  const labelClass =
    "text-[length:var(--text-caption-uppercase)] font-medium tracking-[var(--tracking-uppercase)] uppercase text-[var(--color-muted)] whitespace-nowrap";
  const label = (key: string, fallback?: string) =>
    t.has(`filter.${key}`) ? t(`filter.${key}` as never) : (fallback ?? key);
  const valueLabel = (schema: string, value: string) =>
    t.has(`values.${schema}.${value}`) ? t(`values.${schema}.${value}` as never) : value;

  const field = (key: string, text: string, control: ReactNode) => (
    <div key={key} className="flex items-center gap-3">
      <span className={labelClass}>{text}</span>
      {control}
    </div>
  );

  return (
    <div className="flex flex-wrap items-center gap-x-6 gap-y-3 bg-[var(--color-canvas)] px-6 py-3.5">
      {CONTROLS.map((control) =>
        renderControl(control, filters, patch, { label, valueLabel, field, t }),
      )}
    </div>
  );
}

type Render = {
  label: (key: string, fallback?: string) => string;
  valueLabel: (schema: string, value: string) => string;
  field: (key: string, text: string, control: ReactNode) => ReactNode;
  t: ReturnType<typeof useTranslations<"listings">>;
};

function renderControl(
  control: FilterControl,
  filters: ListingFilters,
  patch: (next: ListingFiltersPatch) => void,
  { label, valueLabel, field, t }: Render,
): ReactNode {
  const current = filters as Record<string, unknown>;
  const set = (name: string, value: ListingFiltersPatch[string]) => patch({ [name]: value });
  switch (control.kind) {
    case "in":
      return field(
        control.name,
        label(control.name, control.description),
        <MultiSelect
          options={control.values.map((v) => ({
            value: String(v),
            label: control.labels?.[String(v)] ?? valueLabel(control.valueSchema, String(v)),
          }))}
          value={(current[control.name] as string[] | undefined) ?? []}
          onValueChange={(v) => set(control.name, v)}
        />,
      );
    case "eq": {
      const text = label(control.name, control.description);
      const value = current[control.name];
      return field(
        control.name,
        text,
        <Select
          value={value === undefined ? ANY : String(value)}
          onValueChange={(v) =>
            set(control.name, v === ANY ? undefined : control.values.find((c) => String(c) === v))
          }
        >
          <SelectTrigger className="h-9 w-36" aria-label={text}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={ANY}>{t("filter.any")}</SelectItem>
            {control.values.map((v) => (
              <SelectItem key={String(v)} value={String(v)}>
                {control.labels?.[String(v)] ?? valueLabel(control.valueSchema, String(v))}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>,
      );
    }
    case "range": {
      const { slider, integer } = control;
      const format =
        (slider.unit && UNIT_FORMATS[slider.unit]) || ((v: number) => v.toLocaleString("ko-KR"));
      const [low, high] = (current[control.name] as RangeValue | undefined) ?? [
        undefined,
        undefined,
      ];
      return field(
        control.name,
        label(control.name, control.description),
        <div className="w-44">
          <RangeSlider
            min={0}
            max={slider.steps}
            step={1}
            value={positionsFromRange(slider, [low, high])}
            onValueChange={(positions) =>
              set(control.name, rangeFromPositions(slider, positions, integer))
            }
            minAriaLabel={t("filter.minValueAria")}
            maxAriaLabel={t("filter.maxValueAria")}
            formatValue={(position) =>
              position <= 0
                ? format(0)
                : `${format(sliderValue(slider, position, integer))}${position >= slider.steps ? "+" : ""}`
            }
          />
        </div>,
      );
    }
  }
}

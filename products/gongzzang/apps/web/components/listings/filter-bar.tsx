"use client";
import {
  Button,
  MultiSelect,
  RangeSlider,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@gongzzang/ui";
import { ChevronDown } from "lucide-react";
import { useTranslations } from "next-intl";
import { type ReactNode, useId, useState } from "react";
import {
  type FilterControl,
  filterControls,
  positionsFromRange,
  rangeFromPositions,
  sliderEnd,
  sliderValue,
} from "@/lib/listings/filter-panel";
import {
  DEFAULT_LISTING_FILTERS,
  type ListingFilters,
  type ListingFiltersPatch,
  type RangeValue,
} from "@/lib/listings/filters";
import { formatAreaM2, formatPriceKrw } from "@/lib/listings/format";
import { useListingsStore } from "@/stores/listings";

const CONTROLS = filterControls();
/** The filters most visitors use, always shown; every other one is behind "더 보기". */
const AREAS = ["floor_area_m2", "area_m2"];
const FIRST = ["category", "deal_type", "sale_price_krw", ...AREAS];
/** Of someone looking for a lease alone: its amounts in the sale price's place. */
const FIRST_OF_LEASE = ["category", "deal_type", "deposit_krw", "monthly_rent_krw", ...AREAS];
/** What only a building has: not asked of someone looking for land alone. */
const OF_BUILDINGS = ["form", "floor_area_m2"];
const ANY = "__any__";

/** How a slider unit the contract names reads on screen. */
const UNIT_FORMATS: Record<string, (value: number) => string> = {
  krw: formatPriceKrw,
  m2: formatAreaM2,
  krw_per_m2: (value) => `${formatPriceKrw(value)}/㎡`,
};

/**
 * 상단 필터 막대. 필터는 매물 계약(platforms/foundation-platform/config/listing.contract.json 의 x-listing.filter)이 그린다:
 * 필터를 하나 더하면 계약 속성 하나뿐이고 이 파일은 바뀌지 않는다("더 보기" 안에 놓인다). 목록은 id 가 새것부터다(정렬 없음).
 */
export function FilterBar({ onShow }: { onShow: () => void }) {
  const t = useTranslations("listings");
  const filters = useListingsStore((s) => s.filters);
  const patch = useListingsStore((s) => s.patchFilters);
  const setFilters = useListingsStore((s) => s.setFilters);
  const [open, setOpen] = useState(false);
  const restId = useId();

  const names = String(filters.deal_type) === "lease" ? FIRST_OF_LEASE : FIRST;
  // One that is set stays in sight: it is what keeps the list short.
  const controls = CONTROLS.filter(
    ({ name }) =>
      String(filters.category) !== "land" || !OF_BUILDINGS.includes(name) || name in filters,
  );
  const first = controls.filter(({ name }) => names.includes(name));
  const rest = controls.filter(({ name }) => !names.includes(name));
  const restOn = rest.filter(({ name }) => name in filters).length;

  const labelClass = "text-overline font-medium uppercase text-muted whitespace-nowrap";
  const label = (key: string, fallback?: string) =>
    t.has(`filter.${key}`) ? t(`filter.${key}` as never) : (fallback ?? key);
  const valueLabel = (schema: string, value: string) =>
    t.has(`values.${schema}.${value}`) ? t(`values.${schema}.${value}` as never) : value;

  const field = (key: string, text: string, control: ReactNode) => (
    <div key={key} className="flex flex-col gap-2 max-md:w-full">
      <span className={labelClass}>{text}</span>
      {control}
    </div>
  );

  const draw = (control: FilterControl) =>
    renderControl(control, filters, patch, { label, valueLabel, field, t });

  return (
    <div className="flex flex-wrap items-start gap-x-8 gap-y-3 bg-canvas px-6 pt-3 max-md:gap-y-5 max-md:px-4 md:pb-3">
      {first.map(draw)}
      <Button
        variant="secondary"
        size="sm"
        className="gap-1.5 md:self-center"
        aria-expanded={open}
        aria-controls={restId}
        onClick={() => setOpen(!open)}
      >
        {t(open ? "filter.less" : "filter.more")}
        {!open && restOn > 0 && (
          <span className="font-semibold text-primary-active">
            {t("filter.on", { count: restOn })}
          </span>
        )}
        <ChevronDown className={`size-4 ${open ? "rotate-180" : ""}`} aria-hidden="true" />
      </Button>
      <div
        id={restId}
        hidden={!open}
        className="order-1 flex w-full flex-wrap items-start gap-x-8 gap-y-4 not-[[hidden]]:border-t not-[[hidden]]:border-hairline not-[[hidden]]:pt-3 max-md:order-none max-md:gap-y-5"
      >
        {rest.map(draw)}
      </div>
      <div className="flex items-center gap-3 bg-canvas md:ml-auto md:self-center max-md:sticky max-md:bottom-0 max-md:-mx-4 max-md:w-[calc(100%+2rem)] max-md:border-t max-md:border-hairline max-md:px-4 max-md:py-3">
        <Button
          variant="secondary"
          size="sm"
          className="max-md:h-11"
          disabled={Object.keys(filters).length === 0}
          onClick={() => setFilters(DEFAULT_LISTING_FILTERS)}
        >
          {t("filter.clear")}
        </Button>
        <Button className="h-11 flex-1 md:hidden" onClick={onShow}>
          {t("filter.show")}
        </Button>
      </div>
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
          <SelectTrigger className="h-9 w-36 max-md:w-full" aria-label={text}>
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
        <div className="w-52 max-md:w-full max-md:px-2">
          <RangeSlider
            min={0}
            max={sliderEnd(slider)}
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
                : `${format(sliderValue(slider, position, integer))}${position >= sliderEnd(slider) ? "+" : ""}`
            }
          />
        </div>,
      );
    }
  }
}

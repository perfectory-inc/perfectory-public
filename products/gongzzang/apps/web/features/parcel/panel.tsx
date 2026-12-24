"use client";

import { type Read, ReadsFailed } from "@gongzzang/ui";
import { useQueries, useQuery } from "@tanstack/react-query";
import { ChevronRight } from "lucide-react";
import { useTranslations } from "next-intl";
import { useCallback, useEffect, useRef, useState } from "react";
import { parcelPlaceQuery } from "@/components/panels/parcel/queries";
import { jibunOf, type ParcelDocument } from "@/lib/api/parcels";
import { formatAreaM2, formatAreaPyeong } from "@/lib/listings/format";
import type { PanelStackEntry } from "@/lib/panel/types";
import type { Section } from "./fact";
import { FACTS } from "./facts";

/** A category of the bottom bar: 필지정보, which holds every fact without a page of its own, or one fact's page. */
type Page = { id: string; label: string; count: number | null; sections: Section[] };

/**
 * The parcel panel (owner decision 2026-10-19): a bottom bar of categories (필지정보 always, the others
 * when the parcel has any) and, inside a category, one scrolling page whose sections a row of anchor tabs
 * follows and jumps to. What it says of the parcel is `facts/`, each its own folder.
 */
export function ParcelPanel({
  entry: { id: pnu },
  data,
}: {
  entry: Extract<PanelStackEntry, { kind: "parcel" }>;
  data: ParcelDocument;
}) {
  const t = useTranslations("panels.parcel.summary");
  const [picked, setPicked] = useState("parcel");
  const place = useQuery(parcelPlaceQuery(pnu)).data;
  const reads = useQueries({ queries: FACTS.map((fact) => fact.query(pnu)) });
  const parcel = { pnu, data, place };
  const land: Page = {
    id: "parcel",
    label: t("categories.parcel"),
    count: null,
    sections: FACTS.flatMap((fact, at) =>
      fact.count ? [] : fact.sections(reads[at]?.data, parcel),
    ),
  };
  const pages = [land];
  FACTS.forEach((fact, at) => {
    const answer = reads[at]?.data;
    const count = answer == null ? null : fact.count?.(answer);
    if (count == null) return;
    pages.push({
      id: fact.id,
      label: fact.text.name,
      count,
      sections: fact.sections(answer, parcel),
    });
  });
  const page = pages.find(({ id }) => id === picked) ?? land;

  const scrollRef = useRef<HTMLDivElement>(null);
  const active = useScrollSpy(scrollRef, page.sections.map((s) => s.id).join(","));
  const jump = useCallback((id: string) => {
    const scroller = scrollRef.current;
    const target = scroller?.querySelector<HTMLElement>(`[data-section="${id}"]`);
    if (scroller && target) scroller.scrollTo({ top: target.offsetTop });
  }, []);

  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="parcel-panel">
      <ParcelHeader pnu={pnu} data={data} />
      <FactsFailed reads={reads} />
      {page.sections.length > 1 && (
        <SectionTabs
          label={t("anchorsLabel")}
          sections={page.sections}
          active={active}
          onPick={jump}
        />
      )}
      <div ref={scrollRef} className="relative min-h-0 flex-1 overflow-y-auto">
        {page.sections.map((section) => (
          <section
            key={section.id}
            data-section={section.id}
            aria-label={section.label}
            className="border-b-8 border-surface-soft"
          >
            {section.content}
          </section>
        ))}
        {page === land && <ParcelFooter pnu={pnu} />}
      </div>
      {pages.length > 1 && (
        <nav
          aria-label={t("categoriesLabel")}
          className="grid border-t border-hairline bg-canvas"
          style={{ gridTemplateColumns: `repeat(${pages.length}, minmax(0, 1fr))` }}
        >
          {pages.map(({ id, label, count }) => (
            <button
              key={id}
              type="button"
              aria-pressed={page.id === id}
              onClick={() => {
                setPicked(id);
                scrollRef.current?.scrollTo({ top: 0 });
              }}
              className={`min-h-11 border-t-2 text-caption ${
                page.id === id
                  ? "border-ink font-semibold text-ink"
                  : "border-transparent text-muted"
              }`}
            >
              {label}
              {count != null && ` ${count.toLocaleString("ko-KR")}`}
            </button>
          ))}
        </nav>
      )}
    </div>
  );
}

/** The sections' tabs in one row that slides: the one being read comes to the middle, and an arrow says there are more. */
function SectionTabs({
  label,
  sections,
  active,
  onPick,
}: {
  label: string;
  sections: readonly Section[];
  active: string | null;
  onPick: (id: string) => void;
}) {
  const row = useRef<HTMLDivElement>(null);
  const [more, setMore] = useState(false);
  const look = () => {
    const el = row.current;
    if (el) setMore(el.scrollLeft + el.clientWidth < el.scrollWidth - 2);
  };
  // biome-ignore lint/correctness/useExhaustiveDependencies: `active` and the tabs are what move the row; the effect reads them from the DOM.
  useEffect(() => {
    look();
    const tab = row.current?.querySelector<HTMLElement>("[aria-current]");
    if (!row.current || !tab) return;
    row.current.scrollTo({
      left: tab.offsetLeft - (row.current.clientWidth - tab.offsetWidth) / 2,
    });
  }, [active, sections.length]);
  return (
    <nav aria-label={label} className="relative shrink-0 border-b border-hairline">
      <div
        ref={row}
        onScroll={look}
        className="relative flex gap-1 overflow-x-auto px-3 [scrollbar-width:none]"
      >
        {sections.map((section) => (
          <button
            key={section.id}
            type="button"
            aria-current={active === section.id ? "true" : undefined}
            onClick={() => onPick(section.id)}
            className={`min-h-11 whitespace-nowrap border-b-2 px-3 text-body-sm ${
              active === section.id
                ? "border-ink font-semibold text-ink"
                : "border-transparent text-muted"
            }`}
          >
            {section.label}
          </button>
        ))}
      </div>
      {more && (
        <span
          aria-hidden="true"
          className="pointer-events-none absolute inset-y-0 right-0 flex w-14 items-center justify-end bg-linear-to-r from-transparent to-60% to-canvas pr-2 text-muted"
        >
          <ChevronRight className="h-5 w-5" />
        </span>
      )}
    </nav>
  );
}

/** The section the reader is in: the last one whose top has passed the scroller's top. */
function useScrollSpy(ref: React.RefObject<HTMLDivElement | null>, ids: string): string | null {
  const [active, setActive] = useState<string | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `ids` re-arms the spy when a category's sections change; the effect reads them from the DOM.
  useEffect(() => {
    const scroller = ref.current;
    if (!scroller) return;
    const update = () => {
      const nodes = [...scroller.querySelectorAll<HTMLElement>("[data-section]")];
      if (nodes.length === 0) return setActive(null);
      const top = scroller.scrollTop + 8;
      let current = nodes[0];
      // The scroller is the sections' offset parent (`relative`): offsetTop is measured from its top.
      for (const node of nodes) if (node.offsetTop <= top) current = node;
      const scrolls = scroller.scrollHeight > scroller.clientHeight;
      if (scrolls && scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 2) {
        current = nodes.at(-1);
      }
      setActive(current?.dataset.section ?? null);
    };
    update();
    scroller.addEventListener("scroll", update, { passive: true });
    return () => scroller.removeEventListener("scroll", update);
  }, [ref, ids]);
  return active;
}

function ParcelHeader({ pnu, data }: { pnu: string; data: ParcelDocument }) {
  const t = useTranslations("panels.parcel.summary");
  const jibun = jibunOf(pnu, t("mountain"));
  const dong = data.legal_dong;
  const area = data.characteristics?.area_m2;
  const zone = data.zonings?.find((z) => z.inclusion_code !== "2") ?? data.zonings?.[0];
  const chips = [
    zone?.zone_name,
    data.characteristics?.land_category,
    area != null ? `${formatAreaM2(area)} · ${formatAreaPyeong(area)}` : null,
    data.characteristics?.land_use_situation,
  ].filter((chip): chip is string => Boolean(chip));
  return (
    <header className="flex flex-col gap-1.5 border-b border-hairline px-5 pt-5 pb-3">
      {dong && <div className="text-caption text-muted">{dong.name}</div>}
      <h2 className="text-title-lg font-semibold text-ink">
        {dong?.lowest_name ? `${dong.lowest_name} ${jibun}` : jibun}
      </h2>
      {chips.length > 0 && (
        <ul className="flex flex-wrap gap-1.5">
          {chips.map((chip, i) => (
            <li
              key={chip}
              className={`rounded-full border px-2.5 py-0.5 text-caption ${
                i === 0 && zone?.zone_name === chip
                  ? "border-primary text-primary-active"
                  : "border-hairline text-body"
              }`}
            >
              {chip}
            </li>
          ))}
        </ul>
      )}
      {data.price && (
        <div className="text-caption text-muted">
          {t("priceLine", {
            value: data.price.price_per_m2.toLocaleString("ko-KR"),
            year: data.price.base_year,
            month: data.price.base_month,
          })}
        </div>
      )}
    </header>
  );
}

/** The facts whose read failed, by name: left out, each would read as if the parcel had none. */
function FactsFailed({ reads }: { reads: readonly Read[] }) {
  const t = useTranslations("panels.parcel.summary");
  const names = FACTS.filter((_, at) => reads[at]?.isLoadingError).map((fact) => fact.text.name);
  return (
    <div className="px-5 pb-3 empty:hidden">
      <ReadsFailed what={t("partsFailed", { parts: names.join(" · ") })} reads={reads} />
    </div>
  );
}

function ParcelFooter({ pnu }: { pnu: string }) {
  const t = useTranslations("panels.parcel.summary");
  const [copied, setCopied] = useState(false);
  return (
    <footer className="flex flex-col gap-1 bg-surface-soft px-5 py-4 text-caption text-muted">
      <div className="flex items-center gap-2">
        <span>{t("parcelNumber", { pnu })}</span>
        <button
          type="button"
          onClick={() => {
            navigator.clipboard
              ?.writeText(pnu)
              .then(() => setCopied(true))
              .catch(() => undefined);
          }}
          className="rounded border border-hairline px-1.5 pointer-coarse:min-h-11 pointer-coarse:px-3 hover:bg-surface-cream-strong"
        >
          {copied ? t("copied") : t("copy")}
        </button>
      </div>
      <div>{t("notice")}</div>
    </footer>
  );
}

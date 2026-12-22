// apps/web/components/panels/complex/document-facts.tsx
"use client";
import { Badge } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import type { ComplexDocumentFacts } from "@/lib/api/complexes";
import { parcelMediaStore } from "@/lib/api/public-auction";
import { mediaFileSrc } from "@/lib/media/photo-src";

type Kind = NonNullable<ComplexDocumentFacts["kinds"]["land_use_area"]>;
type Source = Kind["source"];

/**
 * Where the value was read: the notice and the page, opening the document at that page.
 *
 * Not a data-source credit (those stay off the screens): it is the value's own
 * evidence, the way an appraisal report opens from the auction panel. Only a PDF opens at the page;
 * an HWP file opens whole, and its page number is that of its printed PDF.
 */
function SourceLine({ source, pages }: { source: Source; pages: number[] }) {
  const t = useTranslations("panels.complex.summary.documentFacts");
  const first = pages[0];
  const pageText =
    first === undefined
      ? undefined
      : pages.length === 1 || first === pages[pages.length - 1]
        ? t("page", { page: first })
        : t("pages", { first, last: pages[pages.length - 1] as number });
  const label = [source.notice_number, source.notice_date, pageText]
    .filter((part) => part != null && part !== "")
    .join(" · ");
  return (
    <p className="text-[length:var(--text-caption)] text-[var(--color-muted)]">
      <a
        className="underline"
        href={`${mediaFileSrc(parcelMediaStore(), source)}${source.media_format === "pdf" && first !== undefined ? `#page=${first}` : ""}`}
        target="_blank"
        rel="noopener noreferrer"
      >
        {t("original", { label })}
      </a>
    </p>
  );
}

function pagesOf(kind: { facts: ReadonlyArray<{ page_number: number }> }): number[] {
  return [...new Set(kind.facts.map((fact) => fact.page_number))].sort((a, b) => a - b);
}

function Heading({ label }: { label: string }) {
  const t = useTranslations("panels.complex.summary.documentFacts");
  return (
    <h3 className="flex items-center gap-2 text-[length:var(--text-caption)] text-[var(--color-muted)]">
      {label}
      <Badge>{t("extracted")}</Badge>
    </h3>
  );
}

/**
 * A notice dated after the official register changes the plan the register still holds: whose plan
 * this is, and both total areas by name and date. It goes away by itself once the register follows.
 */
function AheadOfRegister({ kind }: { kind: Kind }) {
  const t = useTranslations("panels.complex.summary.documentFacts");
  if (kind.standing !== "newer_than_official" || !kind.register || kind.total_m2 == null) {
    return null;
  }
  const notice = kind.source.notice_number ?? t("notice");
  const date = kind.source.notice_date ?? "";
  const area = (value: number) => t("areaM2", { value: value.toLocaleString("ko-KR") });
  return (
    <div className="flex flex-col gap-1 text-[length:var(--text-body-sm)] text-[var(--color-ink)]">
      <p>{t("aheadOfRegister", { notice, date })}</p>
      <dl className="grid grid-cols-[1fr_auto] gap-x-2 tabular-nums">
        <dt>{t("noticeTotal", { date })}</dt>
        <dd>{area(kind.total_m2)}</dd>
        <dt>{t("registerTotal", { date: kind.register.as_of })}</dt>
        <dd>{area(kind.register.area_m2)}</dd>
      </dl>
    </div>
  );
}

/**
 * What the complex's notice attachments state, admitted by foundation only for the fact kinds whose
 * hand-checked precision passed its gate.
 * Each kind is one notice — the newest that states it — so two plans never show side by side; a
 * notice whose table could not be read says so and opens the original.
 * Labelled "자동 추출" because no person typed these values: a reader should know to check the page.
 */
export function ComplexDocumentFactsSection({
  facts,
}: {
  facts: ComplexDocumentFacts | null | undefined;
}) {
  const t = useTranslations("panels.complex.summary.documentFacts");
  const landUse = facts?.kinds.land_use_area;
  const industries = facts?.kinds.invited_industry;
  if (!landUse && !industries?.facts.length) return null;
  return (
    <>
      {landUse && landUse.facts.length === 0 && (
        <section className="flex flex-col gap-2">
          <h3 className="text-[length:var(--text-caption)] text-[var(--color-muted)]">
            {t("landUse")}
          </h3>
          <p className="text-[length:var(--text-body-sm)] text-[var(--color-ink)]">{t("unread")}</p>
          <SourceLine source={landUse.source} pages={[]} />
        </section>
      )}
      {landUse && landUse.facts.length > 0 && (
        <section className="flex flex-col gap-2">
          <Heading label={t("landUse")} />
          <AheadOfRegister kind={landUse} />
          <table className="w-full text-[length:var(--text-body-sm)] text-[var(--color-ink)]">
            <thead className="text-[var(--color-muted)]">
              <tr>
                <th className="text-left font-normal">{t("landUseLabel")}</th>
                <th className="text-right font-normal">{t("landUseArea")}</th>
                <th className="text-right font-normal">{t("landUseRatio")}</th>
              </tr>
            </thead>
            <tbody>
              {landUse.facts.map((fact, index) => (
                // biome-ignore lint/suspicious/noArrayIndexKey: the facts are the document's rows in order
                <tr key={index}>
                  <td>
                    {fact.value.parent
                      ? `${fact.value.parent} · ${fact.value.label}`
                      : fact.value.label}
                  </td>
                  <td className="text-right tabular-nums">
                    {t("areaM2", { value: fact.value.area_m2.toLocaleString("ko-KR") })}
                  </td>
                  <td className="text-right tabular-nums">
                    {fact.value.ratio_pct == null
                      ? ""
                      : t("ratio", { value: fact.value.ratio_pct })}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <SourceLine source={landUse.source} pages={pagesOf(landUse)} />
        </section>
      )}
      {industries && industries.facts.length > 0 && (
        <section className="flex flex-col gap-2">
          <Heading label={t("invitedIndustries")} />
          <ul className="flex flex-col gap-1 text-[length:var(--text-body-sm)] text-[var(--color-ink)]">
            {industries.facts.map((fact) => (
              <li key={fact.value.ksic_division}>
                {t("industry", { name: fact.value.ksic_name, code: fact.value.ksic_division })}
              </li>
            ))}
          </ul>
          <SourceLine source={industries.source} pages={pagesOf(industries)} />
        </section>
      )}
    </>
  );
}

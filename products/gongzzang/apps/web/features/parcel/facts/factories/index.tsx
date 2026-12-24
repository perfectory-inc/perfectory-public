"use client";

import { useTranslations } from "next-intl";
import { Group, type ParcelFact, UNSAID } from "../../fact";
import { type Factories, fetchFactories } from "./factories";
import text from "./ko.json";

export const factories: ParcelFact<Factories | null> = {
  id: "factories",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "factories", pnu],
    queryFn: ({ signal }) => fetchFactories(pnu, signal),
    // The 등록공장 file is a yearly edition.
    staleTime: 60 * 60_000,
  }),
  sections(answer) {
    if (!(answer && answer.records.length > 0)) return [];
    return [
      {
        id: "factories",
        label: text.name,
        content: <FactoriesSection factories={answer} />,
      },
    ];
  },
};

/**
 * 등록공장 from the registered-factory lane: the factories whose 공장주소 is this parcel,
 * each in the provider's words (회사명, 단지명, 생산품). A value the source leaves out is not shown.
 */
function FactoriesSection({ factories }: { factories: Factories }) {
  const t = useTranslations("parcel.factories");
  return (
    <Group title={t("title", { count: factories.total })}>
      <ul className="flex flex-col gap-2">
        {factories.records.map((record) => (
          <li
            key={[record.company_name, record.complex_name, record.products].join("|")}
            className="rounded-md border border-hairline px-3 py-2 text-body-sm"
          >
            <div className="font-semibold text-ink">{record.company_name ?? UNSAID}</div>
            <div className="text-muted">
              {[
                record.complex_name ? t("complex", { name: record.complex_name }) : null,
                record.products ? t("products", { products: record.products }) : null,
              ]
                .filter(Boolean)
                .join(" · ")}
            </div>
          </li>
        ))}
      </ul>
      {factories.total > factories.records.length && (
        <p className="text-caption text-muted">
          {t("more", { shown: factories.records.length, total: factories.total })}
        </p>
      )}
    </Group>
  );
}

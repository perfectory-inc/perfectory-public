/** @jsxImportSource @perfectory/ui */
"use client";

import { translationsFrom } from "@/lib/i18n/translations";
import { type ParcelFact, Records, UNSAID } from "../../fact";
import { type Factories, fetchFactories } from "./factories";
import text from "./ko.json";

const useTranslations = translationsFrom({ parcel: { factories: text } });

export const factories: ParcelFact<Factories | null, "factories"> = {
  id: "factories",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "factories", pnu],
    queryFn: ({ signal }) => fetchFactories(pnu, signal),
    // The 등록공장 file is a yearly edition.
    staleTime: 60 * 60_000,
  }),
  fold: {
    under: "factories",
    say(answer, _parcel, t) {
      if (!(answer && answer.records.length > 0)) return null;
      return {
        summary: t("count", { count: answer.total }),
        content: <FactoriesSection factories={answer} />,
      };
    },
  },
};

/**
 * 등록공장 from the registered-factory lane: the factories whose 공장주소 is this parcel,
 * each in the provider's words (회사명, 단지명, 생산품). A value the source leaves out is not shown.
 */
function FactoriesSection({ factories }: { factories: Factories }) {
  const t = useTranslations("parcel.factories");
  const { records, total } = factories;
  return (
    <Records
      of={records.map((record) => ({
        title: record.company_name ?? UNSAID,
        notes: [
          record.complex_name && t("complex", { name: record.complex_name }),
          record.products && t("products", { products: record.products }),
        ],
      }))}
      more={total > records.length && t("more", { shown: records.length, total })}
    />
  );
}

/** @jsxImportSource @perfectory/ui */
"use client";

import { useTranslations } from "next-intl";
import { type SectionOf, saidOf } from "@/lib/parcels/parcel";
import { type ParcelFact, Records, UNSAID } from "../../fact";
import text from "./ko.json";

export const factories: ParcelFact<"factories"> = {
  id: "factories",
  text,
  fold: {
    under: "factories",
    say(parcel, t) {
      const said = saidOf(parcel, "factories");
      if (!said?.records.length) return null;
      return {
        summary: t("count", { count: said.total }),
        content: <FactoriesSection factories={said} />,
      };
    },
  },
};

/**
 * 등록공장: the factories whose 공장주소 is this parcel,
 * each in the provider's words (회사명, 단지명, 생산품). A value the source leaves out is not shown.
 */
function FactoriesSection({ factories }: { factories: SectionOf<"factories"> }) {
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

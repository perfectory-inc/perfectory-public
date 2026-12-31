/** @jsxImportSource @perfectory/ui */
"use client";

import { List, ListRow, Stack, TextButton } from "@perfectory/ui";
import { useState } from "react";
import type { ParcelDocument, Regulation } from "@/lib/api/parcels";
import { translationsFrom } from "@/lib/i18n/translations";
import { regulationsInOrder } from "@/lib/parcels/regulations";
import { Group, type ParcelFact, Quiet, useSource } from "../../fact";
import text from "./ko.json";

const useTranslations = translationsFrom({ parcel: { rules: text } });

export const rules: ParcelFact<null, "rules"> = {
  id: "rules",
  text,
  // Everything it shows is in the parcel's own document.
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "rules", pnu],
    queryFn: async () => null,
    staleTime: Number.POSITIVE_INFINITY,
  }),
  fold: {
    under: "rules",
    say(_answer, { data }, t) {
      const others = data.regulations;
      if ((data.zonings?.length ?? 0) === 0 && others === undefined) return null;
      return {
        summary:
          others === undefined
            ? t("beingPrepared")
            : others === null
              ? t("notReceived")
              : t("count", { count: others.length }),
        content: <RulesSection data={data} />,
      };
    },
  },
};

function RulesSection({ data }: { data: ParcelDocument }) {
  const t = useTranslations("parcel.rules");
  const source = useSource(data.through)("land_use_plan", t("source"));
  const zonings = data.zonings ?? [];
  return (
    <Stack gap="24">
      {zonings.length > 0 && (
        <Group title={t("zoning")} note={source}>
          <List>
            {zonings.map((zone) => (
              <ListRow
                key={zone.zone_code}
                title={zone.zone_name || t("unnamed", { code: zone.zone_code })}
                {...(zone.inclusion_code === "1" && { side: t("included") })}
                {...(zone.inclusion_code === "2" && { side: t("conflicting") })}
              />
            ))}
          </List>
        </Group>
      )}
      <Group title={t("others")} note={zonings.length > 0 ? undefined : source}>
        <Regulations regulations={data.regulations} />
      </Group>
    </Stack>
  );
}

/** 토지이용계획 of the parcel beyond its 용도지역, in the source's names: not carried yet, not received, none, or every line of it. */
function Regulations({ regulations }: { regulations: Regulation[] | null | undefined }) {
  const t = useTranslations("parcel.rules");
  const [open, setOpen] = useState(false);
  // A document baked before it carried them: no word on the parcel, only that they are still to come.
  if (regulations === undefined) return <Quiet>{t("beingPrepared")}</Quiet>;
  if (regulations === null) return <Quiet>{t("notReceived")}</Quiet>;
  if (regulations.length === 0) return <Quiet>{t("onlyZoning")}</Quiet>;
  const { first, more } = regulationsInOrder(regulations);
  return (
    <Stack gap="8">
      <List>
        {(open ? [...first, ...more] : first).map((one) => (
          <ListRow
            key={`${one.zone_code} ${one.inclusion_code} ${one.remark}`}
            title={one.zone_name || t("unnamed", { code: one.zone_code })}
            {...(one.remark && { note: one.remark })}
            {...(one.inclusion_code === "2" && { side: t("conflicting") })}
            {...(one.inclusion_code === "3" && { side: t("adjoining") })}
          />
        ))}
      </List>
      {!open && more.length > 0 && (
        <TextButton size="body-small" onPress={() => setOpen(true)}>
          {t("more", { count: more.length })}
        </TextButton>
      )}
    </Stack>
  );
}

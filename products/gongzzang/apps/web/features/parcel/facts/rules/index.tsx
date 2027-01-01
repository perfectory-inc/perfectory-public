/** @jsxImportSource @perfectory/ui */
"use client";

import { List, ListRow, Stack, TextButton } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { type Parcel, saidOf } from "@/lib/parcels/parcel";
import { type Regulation, regulationsInOrder, touchOf } from "@/lib/parcels/regulations";
import { Group, type ParcelFact, Quiet, useSource } from "../../fact";
import text from "./ko.json";

export const rules: ParcelFact<"rules"> = {
  id: "rules",
  text,
  fold: {
    under: "rules",
    say(parcel, t) {
      const plan = saidOf(parcel, "land_use_plan");
      if (!plan) {
        const quiet = parcel.sections.land_use_plan?.state === "withheld";
        return quiet
          ? null
          : { summary: t("notReceived"), content: <Quiet>{t("notReceived")}</Quiet> };
      }
      return {
        summary: t("count", { count: plan.regulations.length }),
        content: <RulesSection parcel={parcel} />,
      };
    },
  },
};

function RulesSection({ parcel }: { parcel: Parcel }) {
  const t = useTranslations("parcel.rules");
  const source = useSource(parcel)("land_use_plan", t("source"));
  const { zones = [], regulations = [] } = saidOf(parcel, "land_use_plan") ?? {};
  return (
    <Stack gap="24">
      {zones.length > 0 && (
        <Group title={t("zoning")} note={source}>
          <List>
            {zones.map(({ zone_code, zone_name, inclusion }) => (
              <ListRow
                key={zone_code}
                title={zone_name || t("unnamed", { code: zone_code })}
                side={inclusion}
              />
            ))}
          </List>
        </Group>
      )}
      <Group title={t("others")} note={zones.length > 0 ? undefined : source}>
        {regulations.length > 0 ? (
          <Regulations regulations={regulations} />
        ) : (
          <Quiet>{t("onlyZoning")}</Quiet>
        )}
      </Group>
    </Stack>
  );
}

/** Every line of the 토지이용계획 beyond the 용도지역, in the source's words; that the parcel lies inside one goes unsaid. */
function Regulations({ regulations }: { regulations: readonly Regulation[] }) {
  const t = useTranslations("parcel.rules");
  const [open, setOpen] = useState(false);
  const { first, more } = regulationsInOrder(regulations);
  return (
    <Stack gap="8">
      <List>
        {(open ? [...first, ...more] : first).map((one) => (
          <ListRow
            key={`${one.zone_code} ${one.inclusion} ${one.remark}`}
            title={one.zone_name || t("unnamed", { code: one.zone_code })}
            {...(one.remark && { note: one.remark })}
            side={touchOf(one)}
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

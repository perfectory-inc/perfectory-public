/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPriceKrw, koreaToday } from "@perfectory/korean";
import { AmountField, Checkbox, DatePicker, Select, Stack } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { withOption } from "@/lib/listings/facilities";
import { type Terms, termsAsked } from "@/lib/listings/terms";
import { NumberField } from "./number-field";
import type { Asked } from "./steps";

const USERS = ["owner_occupied", "tenant_occupied", "partly_occupied", "vacant"] as const;
const MOVES = ["immediate", "date_specified"] as const;

/** 조건 하나를 적거나, 비우면 뺀다. */
const useSay = ({ answers, change }: Asked) => ({
  terms: answers.terms,
  say: (name: keyof Terms, value: unknown) =>
    change((now) => ({ ...now, terms: withOption(now.terms, name, value ?? null) as Terms })),
});

/** 지금 누가 쓰는지, 언제 들어갈 수 있는지, 값에 무엇이 들었는지. 물음 하나가 한 덩이예요. */
export function MoreTerms(asked: Asked): React.ReactElement {
  const t = useTranslations("sell.terms");
  const words = useTranslations("listings.values.MoveInType");
  const { terms, say } = useSay(asked);
  const asks = termsAsked(asked.answers);
  return (
    <>
      <User {...asked} />
      {asks.leaseback && <Leaseback {...asked} />}
      {asks.moveIn && (
        <Stack gap="12">
          <Select
            above
            label={t("moveIn")}
            size="m"
            none={t("unsaid")}
            options={MOVES.map((value) => ({ value, label: words(value) }))}
            value={terms.move_in_type}
            onChange={(to) => {
              say("move_in_type", to);
              if (to !== "date_specified") say("available_from", null);
            }}
          />
          {terms.move_in_type === "date_specified" && (
            <DatePicker
              above
              size="m"
              label={t("availableFrom")}
              min={koreaToday()}
              value={terms.available_from}
              onChange={(to) => say("available_from", to)}
            />
          )}
          <Checkbox
            label={t("moveInAsk")}
            checked={terms.move_in_negotiable === true}
            onChange={(on) => say("move_in_negotiable", on)}
          />
        </Stack>
      )}
      {asks.equipment && (
        <Checkbox
          label={t("equipment")}
          checked={terms.equipment_included === true}
          onChange={(on) => say("equipment_included", on)}
        />
      )}
    </>
  );
}

function User(asked: Asked) {
  const t = useTranslations("sell.terms");
  const uses = useTranslations("listings.values.OccupancyKind");
  const { terms, say } = useSay(asked);
  const { occupancy } = terms;
  const kind = occupancy?.kind;
  const rented = occupancy && (kind === "tenant_occupied" || kind === "partly_occupied");
  return (
    <Stack gap="12">
      <Select
        above
        label={t("user")}
        size="m"
        none={t("unsaid")}
        options={USERS.map((value) => ({ value, label: uses(value) }))}
        value={kind}
        onChange={(to) =>
          say(
            "occupancy",
            to && {
              // 세입자의 것은 세입자가 있을 때만 있어요.
              ...((to === "tenant_occupied" || to === "partly_occupied") && occupancy),
              kind: to,
            },
          )
        }
      />
      {rented && (
        <>
          <Rent whose="tenant" of={occupancy} onChange={(to) => say("occupancy", to)} />
          <DatePicker
            above
            size="m"
            label={t("endsOn")}
            value={occupancy.ends_on}
            onChange={(to) => say("occupancy", withOption(occupancy, "ends_on", to ?? null))}
          />
        </>
      )}
    </Stack>
  );
}

/** 팔고 나서 월세로 더 쓸지, 쓴다면 얼마 동안 얼마에. */
function Leaseback(asked: Asked) {
  const t = useTranslations("sell.terms");
  const { terms, say } = useSay(asked);
  const { leaseback } = terms;
  return (
    <Stack gap="12">
      <Checkbox
        label={t("leaseback")}
        checked={leaseback !== undefined}
        onChange={(on) => say("leaseback", on ? {} : null)}
      />
      {leaseback && (
        <>
          <NumberField
            whole
            label={t("months")}
            unit={t("monthsUnit")}
            value={leaseback.months}
            onChange={(to) => say("leaseback", withOption(leaseback, "months", to || null))}
          />
          <Rent whose="stay" of={leaseback} onChange={(to) => say("leaseback", to)} />
        </>
      )}
    </Stack>
  );
}

/** 보증금과 월세. 하나만 적어도 돼요. */
function Rent({
  whose,
  of,
  onChange,
}: {
  readonly whose: "tenant" | "stay";
  readonly of: { readonly deposit_krw?: number; readonly monthly_rent_krw?: number };
  readonly onChange: (to: object) => void;
}) {
  const t = useTranslations("sell.terms");
  return (["deposit_krw", "monthly_rent_krw"] as const).map((field) => (
    <AmountField
      key={field}
      size="m"
      label={t(`${whose}.${field}`)}
      value={of[field]}
      say={formatPriceKrw}
      onChange={(to) => onChange(withOption(of, field, to ?? null))}
    />
  ));
}

/** @jsxImportSource @perfectory/ui */
"use client";

import type { Membership } from "@perfectory/platform/member";
import { Button, Panel, PanelSection } from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useState } from "react";
import sellWords from "@/lib/i18n/messages/sell.ko.json";
import sellStepsWords from "@/lib/i18n/messages/sell-steps.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { heldFor } from "@/lib/listings/report";
import { ROUTES } from "@/lib/routes";
import { Inquiry } from "../inquiry";
import { useSellOut } from "../me/way-out";
import { useDay } from "../notifications/when";
import { Ready, ToAgent } from "./home";

const useTranslations = translationsFrom(sellWords, sellStepsWords);

type Why = "none" | "assistant" | "paused" | "closed" | "restricted";

function whyOf(memberships: readonly Membership[]): Why {
  if (memberships.length === 0) return "none";
  const own = memberships.filter(({ role }) => role !== "assistant");
  if (own.length === 0) return "assistant";
  return own.some(({ organization }) => organization.standing === "paused") ? "paused" : "closed";
}

/** 아직 올릴 수 없는 이유와, 그러면 할 일. */
export function CannotYet({
  memberships,
  held,
}: {
  readonly memberships: readonly Membership[];
  readonly held:
    | {
        readonly until: string;
        readonly reasons: readonly string[];
        readonly told: readonly string[];
      }
    | undefined;
}): React.ReactElement {
  const t = useTranslations("sell");
  const why = held ? "restricted" : whyOf(memberships);
  const dayText = useDay();
  const [now] = useState(Date.now);
  const router = useRouter();
  const way = useSellOut();
  const reasons = held ? heldFor(held.reasons, held.told) : "";
  return (
    <Panel title={t("title")} {...way}>
      <PanelSection
        look="question"
        title={t(`why.${why}`, { day: held ? dayText(held.until, now) : "" })}
        description={reasons ? t("why.restrictedFor", { reasons }) : t(`why.${why}What`)}
      >
        {(why === "none" || why === "closed") && (
          <Button block size="l" onPress={() => router.push(ROUTES.me.business as Route)}>
            {t("why.verify")}
          </Button>
        )}
        {why !== "none" && <Inquiry />}
        {why === "none" && (
          <>
            <ToAgent />
            <Ready />
          </>
        )}
      </PanelSection>
    </Panel>
  );
}

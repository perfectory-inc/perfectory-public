// apps/web/components/panels/parcel/summary.tsx
"use client";
import { useTranslations } from "next-intl";
import { Group, type Parcel, type ParcelFact } from "@/features/parcel/fact";
import type { Building, BuildingsResponse } from "@/lib/api/buildings";
import { type CourtAuction, courtAuctionTotal } from "@/lib/api/court-auction";
import type { PublicAuctionRound } from "@/lib/api/public-auction";
import type { RealTransaction } from "@/lib/api/real-transaction";
import ko from "@/lib/i18n/ko.json";
import type { ListingPage } from "@/lib/listings/platform";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Facts } from "../facts";
import { useBuildingWords } from "./building-words";
import { ParcelCourtAuctionCard } from "./court-auction";
import { ParcelListingsCard } from "./listings";
import { ParcelPublicAuctionCard } from "./public-auction";
import {
  parcelBuildingsQuery,
  parcelCourtAuctionQuery,
  parcelListingsQuery,
  parcelPublicAuctionQuery,
  parcelRealTransactionQuery,
} from "./queries";
import { ParcelComparablesCard, ParcelRealTransactionsCard } from "./real-transaction";

const words = ko.panels.parcel.summary;

/** Answered with none, not still asked for or failed, under the number the parcel has now: a retired one has none. */
function hasNoBuilding({ pnu, place }: Parcel, answer: BuildingsResponse | undefined): boolean {
  if (!answer || place?.current_code !== pnu) return false;
  return answer.buildings.length + answer.unlinked_units.length === 0;
}

const buildings: ParcelFact<BuildingsResponse> = {
  id: "buildings",
  text: { name: words.sections.buildings },
  query: parcelBuildingsQuery,
  sections(answer, parcel) {
    const listed = answer?.buildings ?? [];
    const landRights = parcel.data.land_right_total ?? 0;
    const none = hasNoBuilding(parcel, answer);
    if (listed.length === 0 && landRights === 0 && !none) return [];
    const content = (
      <BuildingsSection pnu={parcel.pnu} buildings={listed} none={none} landRights={landRights} />
    );
    return [{ id: "buildings", label: words.sections.buildings, content }];
  },
};

const listings: ParcelFact<ListingPage> = {
  id: "listings",
  text: { name: words.categories.listings },
  query: parcelListingsQuery,
  count: (answer) => answer.number_matched || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "listings",
            label: words.categories.listings,
            content: <ParcelListingsCard data={answer} />,
          },
        ]
      : [],
};

const publicAuction: ParcelFact<PublicAuctionRound[]> = {
  id: "publicAuction",
  text: { name: words.categories.publicAuction },
  query: parcelPublicAuctionQuery,
  count: (answer) => answer.length || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "publicAuction",
            label: words.categories.publicAuction,
            content: <ParcelPublicAuctionCard rounds={answer} />,
          },
        ]
      : [],
};

const courtAuction: ParcelFact<CourtAuction | null> = {
  id: "courtAuction",
  text: { name: words.categories.courtAuction },
  query: parcelCourtAuctionQuery,
  count: (answer) => (answer && courtAuctionTotal(answer)) || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "courtAuction",
            label: words.categories.courtAuction,
            content: <ParcelCourtAuctionCard data={answer} />,
          },
        ]
      : [],
};

/** The parcel's own deals, then its 법정동's 공장·창고 deals when the document carries them. */
const realTransaction: ParcelFact<RealTransaction | null> = {
  id: "realTransaction",
  text: { name: words.categories.realTransaction },
  query: parcelRealTransactionQuery,
  count: (answer) => answer?.transactionTotal ?? null,
  sections(answer) {
    if (!answer) return [];
    const { ownSection, comparablesSection } = ko.panels.parcel.realTransaction;
    const own = {
      id: "realTransactionOwn",
      label: ownSection,
      content: <ParcelRealTransactionsCard data={answer} />,
    };
    if (answer.comparables.length === 0) return [own];
    const content = <ParcelComparablesCard data={answer} />;
    return [own, { id: "realTransactionComparables", label: comparablesSection, content }];
  },
};

/** The facts still here; each moves to a folder of its own under `features/parcel/facts`. */
export const OLD_FACTS = {
  buildings,
  listings,
  publicAuction,
  courtAuction,
  realTransaction,
};

function BuildingsSection({
  pnu,
  buildings,
  none,
  landRights,
}: {
  pnu: string;
  buildings: Building[];
  /** The register names no building here. */
  none: boolean;
  landRights: number;
}) {
  const t = useTranslations("panels.parcel.summary");
  const noneWords = useTranslations("panels.parcel.buildings");
  const words = useBuildingWords();
  const { push } = usePanelStack();
  return (
    <div>
      {none && (
        <Group title={t("sections.buildings")}>
          <p className="text-body-sm text-muted">{noneWords("none")}</p>
        </Group>
      )}
      {buildings.length > 0 && (
        <Group
          title={t("buildings.title", { count: buildings.length })}
          note={t("buildings.source")}
        >
          <ul className="flex flex-col gap-2">
            {buildings.map((b) => {
              const { name, facts } = words(b);
              return (
                <li key={b.id} className="rounded-md border border-hairline px-3 py-2 text-body-sm">
                  <div className="font-semibold text-ink">{name}</div>
                  <div className="text-muted">
                    <Facts of={facts} />
                  </div>
                </li>
              );
            })}
          </ul>
          <div className="flex gap-2">
            <button
              type="button"
              onClick={() => push({ kind: "parcel", id: pnu, view: "buildings" })}
              className="rounded-md border border-hairline px-3 py-1.5 text-caption hover:bg-surface-cream-strong"
            >
              {t("buildings.units")} ›
            </button>
            <button
              type="button"
              onClick={() => push({ kind: "parcel", id: pnu, view: "floors" })}
              className="rounded-md border border-hairline px-3 py-1.5 text-caption hover:bg-surface-cream-strong"
            >
              {t("buildings.floors")} ›
            </button>
          </div>
        </Group>
      )}
      {landRights > 0 && (
        <Group title={t("buildings.landRights")} note={t("buildings.landRightsSource")}>
          <p className="text-body-sm text-ink">
            {t("buildings.landRightCount", { count: landRights })}
          </p>
        </Group>
      )}
    </div>
  );
}

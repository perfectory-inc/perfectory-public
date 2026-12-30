import { koreaToday } from "@perfectory/korean";
import { groupBy } from "es-toolkit";
import {
  type CourtAuction,
  type CourtAuctionRound,
  itemOf,
} from "./facts/court-auction/court-auction";
import type { PublicAuctionRound, PublicAuctions } from "./facts/public-auction/public-auction";

/** How long until the next thing happens: the court's sale day, or the day bidding begins or ends. */
export type Wait = { until: "sale" | "begins" | "ends"; days: number };

interface Sold {
  /** The panel's address: the parcel, whose sale it is, and its number there. */
  id: string;
  /** The number the site finds it by. */
  number: string | null;
  minimum: number | null;
  appraisal: number | null;
  /** How many times nobody bid. */
  failed: number | null;
  /** The day `wait` counts to, `YYYY-MM-DD`. */
  day: string;
  /** Null when the day passed and nobody has said how it went. */
  wait: Wait | null;
}
export type CourtSale = Sold & {
  way: "court";
  rounds: [CourtAuctionRound, ...CourtAuctionRound[]];
};
/** `rounds` in the order their bidding ends; `at` is the one bid on now, or next. */
export type OnbidSale = Sold & {
  way: "onbid";
  rounds: PublicAuctionRound[];
  at: PublicAuctionRound;
};
export type Sale = CourtSale | OnbidSale;

const DAY_MS = 86_400_000;
const daysTo = (day: string, now: Date) =>
  Math.round((Date.parse(day) - Date.parse(koreaToday(now))) / DAY_MS);

/** Each item the court sells on the parcel, the nearest sale day first; its several 목록 here are one. */
export function courtSales(
  pnu: string,
  auction: CourtAuction | null,
  now = new Date(),
): CourtSale[] {
  const items = Object.values(groupBy(auction?.rounds ?? [], itemOf));
  return items
    .flatMap((rounds): CourtSale[] => {
      const [first, ...others] = rounds;
      if (!first) return [];
      const days = daysTo(first.sale_date, now);
      return [
        {
          way: "court",
          id: `${pnu}-court-${itemOf(first)}`,
          number: first.user_case_no ?? first.case_no,
          minimum: first.minimum_bid_price_krw ?? null,
          appraisal: first.appraisal_amount_krw ?? null,
          failed: first.failed_bid_count ?? null,
          day: first.sale_date,
          wait: days < 0 ? null : { until: "sale", days },
          rounds: [first, ...others],
        },
      ];
    })
    .sort(nearestFirst);
}

/** Each item Onbid sells on the parcel, one for all of its rounds. */
export function onbidSales(
  pnu: string,
  auctions: PublicAuctions | undefined,
  now = new Date(),
): OnbidSale[] {
  const items = Object.entries(groupBy(auctions?.rounds ?? [], ({ cltr_mng_no }) => cltr_mng_no));
  return items
    .flatMap(([number, all]): OnbidSale[] => {
      const rounds = all.toSorted((a, b) => Date.parse(a.bid_ends_at) - Date.parse(b.bid_ends_at));
      const at =
        rounds.find((round) => Date.parse(round.bid_ends_at) > now.getTime()) ?? rounds.at(-1);
      if (!at) return [];
      const waits = waitOf(at, now);
      return [
        {
          way: "onbid",
          id: `${pnu}-onbid-${number}`,
          number,
          minimum: at.lowest_bid_price_krw ?? null,
          appraisal: at.appraisal_amount_krw ?? null,
          failed: at.usbd_nft ?? null,
          ...waits,
          rounds,
          at,
        },
      ];
    })
    .sort(nearestFirst);
}

/** What a round of Onbid's bidding is waiting for. */
export function waitOf(
  { bid_begins_at, bid_ends_at }: PublicAuctionRound,
  now = new Date(),
): { day: string; wait: Wait | null } {
  const ends = koreaToday(new Date(bid_ends_at));
  if (Date.parse(bid_ends_at) <= now.getTime()) return { day: ends, wait: null };
  if (bid_begins_at && Date.parse(bid_begins_at) > now.getTime()) {
    const begins = koreaToday(new Date(bid_begins_at));
    return { day: begins, wait: { until: "begins", days: daysTo(begins, now) } };
  }
  return { day: ends, wait: { until: "ends", days: daysTo(ends, now) } };
}

/** What still can be bid on before what nobody has told the result of. */
const nearestFirst = (a: Sold, b: Sold) =>
  Number(a.wait === null) - Number(b.wait === null) || a.day.localeCompare(b.day);

/** The least bid as a share of the appraisal, in whole percent. */
export const ofAppraisal = ({ minimum, appraisal }: Sold): number | null =>
  minimum && appraisal ? Math.round((minimum / appraisal) * 100) : null;

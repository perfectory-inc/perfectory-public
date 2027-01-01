import { koreaToday } from "@perfectory/korean";
import { groupBy } from "es-toolkit";
import { type Parcel, type SectionOf, saidOf } from "@/lib/parcels/parcel";

type CourtAuction = SectionOf<"court_auction">;
export type CourtCase = CourtAuction["cases"][number];
export type CourtItem = CourtCase["items"][number];
export type CourtRound = CourtItem["rounds"][number];
export type CourtResult = CourtAuction["sale_results"][number];
export type OnbidAnnouncement = SectionOf<"public_auction">["announcements"][number];
export type OnbidItem = OnbidAnnouncement["items"][number];
export type OnbidRound = OnbidItem["rounds"][number];

/** How long until the next thing happens: the court's sale day, or the day bidding begins or ends. */
export type Wait = { until: "sale" | "begins" | "ends"; days: number };

interface Sold {
  /** What follows the parcel's name in the panel's address: whose sale it is, and its number there. */
  of: string;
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
  /** The case it is sold in. */
  about: CourtCase;
  item: CourtItem;
  /** Its 목록 on this parcel. */
  rounds: [CourtRound, ...CourtRound[]];
};
/** `rounds` in the order their bidding ends; `at` is the one bid on now, or next, and `item` and `announcement` are its. */
export type OnbidSale = Sold & {
  way: "onbid";
  rounds: OnbidRound[];
  at: OnbidRound;
  item: OnbidItem;
  announcement: OnbidAnnouncement;
};
export type Sale = CourtSale | OnbidSale;

const DAY_MS = 86_400_000;
const daysTo = (day: string, now: Date) =>
  Math.round((Date.parse(day) - Date.parse(koreaToday(now))) / DAY_MS);

/**
 * What its result has come of is over, though the source still lists it. What passed without one stays: nobody knows how
 * it went.
 */
const unsettled = ({ settled }: { settled: boolean }) => !settled;

/** Each item the court sells on the parcel, the nearest sale day first; its several 목록 here are one. */
export function courtSales(parcel: Parcel, now = new Date()): CourtSale[] {
  const cases = saidOf(parcel, "court_auction")?.cases ?? [];
  return cases
    .flatMap((about) => about.items.map((item) => ({ about, item })))
    .flatMap(({ about, item }): CourtSale[] => {
      const [first, ...others] = item.rounds.filter(unsettled);
      if (!first) return [];
      const days = daysTo(first.sale_date, now);
      return [
        {
          way: "court",
          of: `court-${about.case_no}-${item.property_seq}`,
          number: about.user_case_no ?? about.case_no,
          minimum: first.minimum_bid_price_krw,
          appraisal: first.appraisal_amount_krw,
          failed: first.failed_bid_count,
          day: first.sale_date,
          wait: days < 0 ? null : { until: "sale", days },
          about,
          item,
          rounds: [first, ...others],
        },
      ];
    })
    .sort(nearestFirst);
}

/** Each item Onbid sells on the parcel, one for all of its rounds: a later announcement may sell it again. */
export function onbidSales(parcel: Parcel, now = new Date()): OnbidSale[] {
  const announced = saidOf(parcel, "public_auction")?.announcements ?? [];
  const every = announced.flatMap((announcement) =>
    announcement.items.flatMap((item) =>
      item.rounds.filter(unsettled).map((at) => ({ at, item, announcement })),
    ),
  );
  return Object.entries(groupBy(every, ({ item }) => item.cltr_mng_no))
    .flatMap(([number, all]): OnbidSale[] => {
      const inOrder = all.toSorted((a, b) => endOf(a.at) - endOf(b.at));
      const one = inOrder.find(({ at }) => endOf(at) > now.getTime()) ?? inOrder.at(-1);
      if (!one) return [];
      const { at } = one;
      return [
        {
          way: "onbid",
          of: `onbid-${number}`,
          number,
          minimum: at.lowest_bid_price_krw,
          appraisal: at.appraisal_amount_krw,
          failed: at.usbd_nft,
          ...waitOf(at, now),
          rounds: inOrder.map((each) => each.at),
          ...one,
        },
      ];
    })
    .sort(nearestFirst);
}

const endOf = ({ bid_ends_at }: OnbidRound) => Date.parse(bid_ends_at);

/** What a round of Onbid's bidding is waiting for. */
export function waitOf(
  { bid_begins_at, bid_ends_at }: OnbidRound,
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

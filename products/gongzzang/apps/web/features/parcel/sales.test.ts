import { expect, it } from "vitest";
import { parcel } from "@/tests/parcels";
import { courtSales, ofAppraisal, onbidSales } from "./sales";

// 08:00 on the 5th in Korea.
const NOW = new Date("2099-01-04T23:00:00Z");

/** Items of one case, each of its rounds here. */
const court = (...items: object[][]) =>
  courtSales(
    parcel({
      court_auction: {
        cases: [
          {
            court_office_code: "B999999",
            case_no: "20990130000001",
            items: items.map((rounds, at) => ({ property_seq: at + 1, rounds })),
          },
        ],
        sale_result_total: 0,
      },
    }),
    NOW,
  );
const on = (sale_date: string, extra: object = {}) => ({ item_seq: 1, sale_date, ...extra });
const waits = (...items: object[][]) => court(...items).map(({ day, wait }) => [day, wait]);

it("takes an item's several 목록 as one, and counts to its day by the Korean calendar", () => {
  expect(waits([on("2099-01-07"), on("2099-01-07", { item_seq: 2 })])).toEqual([
    ["2099-01-07", { until: "sale", days: 2 }],
  ]);
  expect(waits([on("2099-01-05")])).toEqual([["2099-01-05", { until: "sale", days: 0 }]]);
});

it("puts the nearest first, and what passed without a result after all still ahead", () => {
  expect(waits([on("2099-01-04")], [on("2099-02-01")], [on("2099-01-06")])).toEqual([
    ["2099-01-06", { until: "sale", days: 1 }],
    ["2099-02-01", { until: "sale", days: 27 }],
    ["2099-01-04", null],
  ]);
});

it("leaves out what its result has settled", () => {
  expect(waits([on("2099-01-07", { settled: true })], [on("2099-01-08")])).toEqual([
    ["2099-01-08", { until: "sale", days: 3 }],
  ]);
});

it("shows the round of an Onbid item bid on now, else the next, else the last", () => {
  const round = (bid_begins_at: string, bid_ends_at: string) => ({ bid_begins_at, bid_ends_at });
  const past = round("2098-12-28T01:00:00Z", "2098-12-30T08:00:00Z");
  const current = round("2099-01-04T01:00:00Z", "2099-01-06T08:00:00Z");
  const next = round("2099-01-11T01:00:00Z", "2099-01-13T08:00:00Z");
  const at = (...rounds: object[]) => {
    const announcements = rounds.map((one) => ({ items: [{ cltr_mng_no: "X-1", rounds: [one] }] }));
    const [sale] = onbidSales(parcel({ public_auction: { announcements } }), NOW);
    return [sale?.day, sale?.wait];
  };
  expect(at(next, current, past)).toEqual(["2099-01-06", { until: "ends", days: 1 }]);
  expect(at(next, past)).toEqual(["2099-01-11", { until: "begins", days: 6 }]);
  expect(at(past)).toEqual(["2098-12-30", null]);
});

it("says no share of an appraisal or a price it does not have", () => {
  const share = (extra: object) => {
    const [sale] = court([on("2099-01-07", extra)]);
    return sale && ofAppraisal(sale);
  };
  expect(share({ minimum_bid_price_krw: 64_000_000, appraisal_amount_krw: 100_000_000 })).toBe(64);
  expect(share({ minimum_bid_price_krw: 64_000_000 })).toBeNull();
  expect(share({ appraisal_amount_krw: 100_000_000 })).toBeNull();
});

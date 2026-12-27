import { screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { PNU, parcel, renderFound } from "@/tests/parcel-panel";

const DONG = PNU.slice(0, 10);
const [LOT_BEFORE, DONG_BEFORE, BOTH_BEFORE] = [
  `${DONG}100070000`,
  `9999900001${PNU.slice(10)}`,
  "9999900001100070001",
];
const data = parcel({ legal_dong: { name: "가가시 나나구 다다동", lowest_name: "다다동" } });

/** Opens the panel by `asked`, which the place API says is `place`; the region of the old 동 is called `dong` today. */
function open(
  asked: string,
  place: object | number,
  {
    panel = "parcel",
    dong = "가가시 나나구 다다동",
  }: { panel?: "parcel" | "trades"; dong?: string } = {},
): void {
  const fetcher = async (url: string) => {
    if (url.includes("/v1/places:lookup"))
      return typeof place === "number"
        ? new Response(null, { status: place })
        : Response.json({ place_id: "p1", unit: "parcel", history: [], ...place });
    if (url.includes("/v1/regions:lookup"))
      return Response.json({ found: [{ asked, region: { full_name: dong } }] });
    return new Response(null, { status: 404 });
  };
  renderFound(panel, asked, {}, { data, fetcher });
}
const now = { status: "current", current_code: PNU };
const gone = { status: "historic", current_code: null };
const CHANGED = /지번이 바뀌었어요/;

it("opens a renumbered parcel by its number now, and says the one it had", async () => {
  open(LOT_BEFORE, now);
  expect(await screen.findByText("지번이 바뀌었어요. 옛 지번 다다동 7")).toBeVisible();
  expect(screen.getByRole("heading", { name: "다다동 12-3" })).toBeVisible();
  expect(screen.getByRole("button", { name: new RegExp(PNU) })).toBeVisible();
});

it("names the old 동 when the parcel had another", async () => {
  open(BOTH_BEFORE, now, { dong: "가가시 나나구 라라동" });
  expect(await screen.findByText("지번이 바뀌었어요. 옛 지번 라라동 7-1")).toBeVisible();
});

it("says nothing when only the 동's code moved, or when the number is today's", async () => {
  open(DONG_BEFORE, now);
  expect(await screen.findByRole("heading", { name: "다다동 12-3" })).toBeVisible();
  await expect.poll(() => screen.queryByText(CHANGED)).toBeNull();
});

it.each(["parcel", "trades"] as const)(
  "says a parcel that ended is no more, and no guess of why: %s",
  async (panel) => {
    open(LOT_BEFORE, gone, { panel });
    expect(await screen.findByText("지금은 없는 지번이에요")).toBeVisible();
    expect(screen.queryByText(/나뉘|합쳐|아직 없어요|실거래가 없어요/)).toBeNull();
  },
);

it("does not say a parcel is no more when its place was not read", async () => {
  open(LOT_BEFORE, 503);
  expect(await screen.findByText("이 땅의 자료가 아직 없어요")).toBeVisible();
  expect(screen.queryByText("지금은 없는 지번이에요")).toBeNull();
});

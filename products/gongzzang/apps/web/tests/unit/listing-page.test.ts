// @vitest-environment node

import type { DehydratedState } from "@tanstack/react-query";
import type { ResolvedMetadata } from "next";
import { createTranslator } from "next-intl";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { env } from "@/lib/env";
import { listingPanelKey } from "@/lib/listings/platform";
import { heldBy, signedInAs } from "../web-session";

const jar = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock("next/headers", () => ({ cookies: async () => jar }));
vi.mock("@perfectory/web-session", async (original) =>
  (await import("../web-session")).mocked(original),
);
vi.mock("next/navigation", () => ({
  redirect: (to: string) => {
    throw new Error(`to ${to}`);
  },
}));
vi.mock("next-intl/server", async () => {
  const { words } = await import("@/lib/i18n/words");
  return {
    getTranslations: async (namespace: "listings") =>
      createTranslator({ locale: "ko", messages: words, namespace }),
  };
});

const { default: ListingPage, generateMetadata } = await import(
  "@/app/(browse)/listings/[id]/page"
);

const ID = "00000000-0000-7000-8000-000000000001";
const VIEW = {
  listing: {
    listing_id: ID,
    category: "factory",
    deal_type: "sale",
    sale_price_krw: 1_234_567_000,
    spaces: [],
  },
  address: "가상도 가상시 다다동 12-3",
  area: { land_m2: 1652.4, floor_m2: 330.5, main: "floor" },
  building: { name: null, built_year: 2001, floor: null },
};
const at = (id: string) => ({ params: Promise.resolve({ id }) });
/** What the site says of itself, which a page adds to. */
const site = Promise.resolve({
  openGraph: { siteName: "공짱", images: [{ url: "http://localhost:3000/opengraph-image.png" }] },
} as unknown as ResolvedMetadata);

const service = vi.fn<typeof fetch>();
beforeEach(() => {
  service.mockReset().mockImplementation(async () => Response.json(VIEW));
  vi.stubGlobal("fetch", service);
  jar.get.mockReturnValue(undefined);
});

describe("a listing's own page", () => {
  const unlisted = { robots: { index: false } };

  it("is named by what it is, for how much and where, under the site's picture, and is not for a search engine", async () => {
    const said = {
      title: "공장 매매 12억 3,456만 7,000원, 가상시 다다동 — 공짱",
      description: "토지 1,652㎡ · 건물 331㎡ · 2001년",
    };
    expect(await generateMetadata(at(ID), site)).toEqual({
      ...unlisted,
      ...said,
      alternates: { canonical: `/listings/${ID}` },
      openGraph: { ...(await site).openGraph, ...said, url: `/listings/${ID}` },
    });
  });

  it.each([404, 500])(
    "says nothing of a listing its reader may not see or it could not read: %i",
    async (status) => {
      service.mockImplementation(async () =>
        Response.json({ status, detail: "합성 이유" }, { status }),
      );
      expect(await generateMetadata(at(ID), site)).toEqual(unlisted);
    },
  );

  it("carries the answer its panel reads, 'not found' too", async () => {
    const carried = async () => {
      const { state } = (await ListingPage(at(ID))).props as { state: DehydratedState };
      const [query, ...more] = state.queries;
      expect([query?.queryKey, more]).toEqual([listingPanelKey(ID), []]);
      return query?.promise;
    };
    expect(await carried()).toEqual(VIEW);
    service.mockImplementation(async () => Response.json({ status: 404 }, { status: 404 }));
    expect(await carried()).toBeNull();
  });

  it("is read as the person who asked for it, and as nobody when none is signed in", async () => {
    const asked = async () => {
      service.mockClear();
      await generateMetadata(at(ID), site);
      const [address, init] = service.mock.calls[0] ?? [];
      expect(String(address)).toBe(`${env.FOUNDATION_PLATFORM_LISTING_API_URL}/v1/listings/${ID}`);
      return new Headers(init?.headers).get("authorization");
    };
    expect(await asked()).toBeNull();
    signedInAs(heldBy("user_1", "theirs"));
    jar.get.mockReturnValue({ value: "cookie_1" });
    expect(await asked()).toBe("Bearer theirs");
  });

  it("leads to the map from what is no listing's id, and asks nobody", async () => {
    await expect(ListingPage(at("abc"))).rejects.toThrow("to /listings");
    await expect(generateMetadata(at("abc"), site)).rejects.toThrow("to /listings");
    expect(service).not.toHaveBeenCalled();
  });
});

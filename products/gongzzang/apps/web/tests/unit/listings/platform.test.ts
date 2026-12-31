// @vitest-environment node
import { afterEach, describe, expect, it, vi } from "vitest";
import { applyFiltersPatch, DEFAULT_LISTING_FILTERS, toCql2 } from "@/lib/listings/filters";
import { descriptionText, listingTilesUrl } from "@/lib/listings/platform";
import { storedPhoto } from "@/lib/media/photo-src";

const FILTERED = applyFiltersPatch(DEFAULT_LISTING_FILTERS, { deal_type: ["sale"] });
const signedIn = vi.hoisted(() => vi.fn(() => false));
vi.mock("@/lib/session/signed-in", () => ({ isSignedIn: signedIn }));

describe("listingTilesUrl", () => {
  afterEach(() => {
    signedIn.mockReturnValue(false);
    vi.unstubAllGlobals();
  });

  it("asks the platform for anyone, and this site's relay for a member", () => {
    expect(listingTilesUrl(DEFAULT_LISTING_FILTERS)).toMatch(
      /^https?:.*\/v1\/listings\/tiles\/\{z\}\/\{x\}\/\{y\}$/,
    );
    signedIn.mockReturnValue(true);
    vi.stubGlobal("window", { location: { origin: "https://site.example.test" } });
    expect(listingTilesUrl(DEFAULT_LISTING_FILTERS)).toBe(
      "https://site.example.test/api/platform/v1/listings/tiles/{z}/{x}/{y}",
    );
  });

  it("carries the list's filter, with no brace the map would read as a part of the address", () => {
    const [path, query] = listingTilesUrl(FILTERED).split("?");
    expect(path?.endsWith("/tiles/{z}/{x}/{y}")).toBe(true);
    expect(query).not.toMatch(/[{}]/);
    expect(new URLSearchParams(query).get("filter")).toBe(toCql2(FILTERED));
  });
});

describe("descriptionText", () => {
  it("joins a ProseMirror document's text, block by block", () => {
    const doc = {
      type: "doc",
      content: [
        {
          type: "paragraph",
          content: [
            { type: "text", text: "넓은 마당" },
            { type: "text", text: "과 창고" },
          ],
        },
        { type: "paragraph" },
        { type: "paragraph", content: [{ type: "text", text: "즉시 입주" }] },
      ],
    };
    expect(descriptionText(doc)).toBe("넓은 마당과 창고 즉시 입주");
  });

  it("is empty for no document", () => {
    expect(descriptionText(null)).toBe("");
    expect(descriptionText({})).toBe("");
  });
});

describe("storedPhoto", () => {
  it("reads a listing photo's key or a shared media key as the stored file it names, and nothing else", () => {
    const sha = "a".repeat(64);
    expect(storedPhoto(`media/listing-photo/sha256/${sha}.webp`)).toEqual({
      folder: "listing-photo",
      sha256: sha,
      media_format: "webp",
    });
    expect(storedPhoto(`media/display/sha256/${sha}.jpg`)).toEqual({
      folder: "display",
      sha256: sha,
      media_format: "jpg",
    });
    // A pass opens a listing photo alone: the shared folder is open to everyone.
    expect(storedPhoto(`media/listing-photo/sha256/${sha}.webp`, "1.p")?.pass).toBe("1.p");
    expect(storedPhoto(`media/display/sha256/${sha}.jpg`, "1.p")).not.toHaveProperty("pass");
    expect(storedPhoto(`media/listing-photo/pending/${sha}`)).toBeNull();
    expect(storedPhoto("sale-properties/photos/x.jpg")).toBeNull();
    expect(storedPhoto("")).toBeNull();
  });
});

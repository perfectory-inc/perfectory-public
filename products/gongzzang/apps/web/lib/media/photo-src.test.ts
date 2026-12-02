import { describe, expect, it } from "vitest";
import { displayWidths, mediaFileSrc, photoSrc, photoSrcSet } from "./photo-src";

const sha = "a".repeat(64);
const jpg = { sha256: sha, media_format: "jpg" };

describe("a media store names a file and its display sizes one way (root ADR-0634)", () => {
  it("joins the base and the prefix whatever their slashes", () => {
    for (const store of [
      { base: "https://edge.example", prefix: "media" },
      { base: "https://edge.example/", prefix: "/media/" },
    ]) {
      expect(mediaFileSrc(store, jpg)).toBe(`https://edge.example/media/display/sha256/${sha}.jpg`);
      expect(photoSrc(store, jpg)).toBe(
        `https://edge.example/cdn-cgi/image/width=400,fit=scale-down,format=webp/media/display/sha256/${sha}.jpg`,
      );
    }
  });

  it("lists each format's widths, smallest first, AVIF only within its limit", () => {
    const store = { base: "https://media.example", prefix: "media" };
    expect(displayWidths("avif")).toEqual([400, 960]);
    expect(displayWidths("webp")).toEqual([400, 960, 1920]);
    expect(photoSrcSet(store, jpg, "avif")).toBe(
      [400, 960]
        .map(
          (w) =>
            `https://media.example/cdn-cgi/image/width=${w},fit=scale-down,format=avif/media/display/sha256/${sha}.jpg ${w}w`,
        )
        .join(", "),
    );
    expect(photoSrcSet(store, jpg, "webp")?.split(", ")).toHaveLength(3);
  });

  it("makes no size of a format the edge does not read, and shows the stored file", () => {
    const store = { base: "https://media.example", prefix: "media" };
    const avif = { sha256: sha, media_format: "avif" };
    expect(photoSrcSet(store, avif, "webp")).toBeNull();
    expect(photoSrc(store, avif)).toBe(`https://media.example/media/display/sha256/${sha}.avif`);
  });
});

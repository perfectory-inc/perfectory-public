import { describe, expect, it } from "vitest";
import { displayWidths, mediaFileSrc, photoSrc, photoSrcSet } from "./photo-src";

const sha = "a".repeat(64);
const jpg = { sha256: sha, media_format: "jpg" };

describe("a media store names a file and its display sizes one way", () => {
  it("puts the prefix on the base", () => {
    const store = { base: "https://edge.example", prefix: "media" };
    expect(mediaFileSrc(store, jpg)).toBe(`https://edge.example/media/display/sha256/${sha}.jpg`);
    expect(photoSrc(store, jpg)).toBe(
      `https://edge.example/cdn-cgi/image/width=400,fit=scale-down,format=webp,metadata=none/media/display/sha256/${sha}.jpg`,
    );
  });

  it("opens a PDF from the folder of the papers that may be shown", () => {
    const store = { base: "https://edge.example", prefix: "media" };
    expect(mediaFileSrc(store, { sha256: sha, media_format: "pdf" })).toBe(
      `https://edge.example/media/document/sha256/${sha}.pdf`,
    );
  });

  it("lists each format's widths, smallest first, AVIF only within its limit", () => {
    const store = { base: "https://media.example", prefix: "media" };
    expect(displayWidths("avif")).toEqual([400, 960]);
    expect(displayWidths("webp")).toEqual([400, 960, 1920]);
    expect(photoSrcSet(store, jpg, "avif")).toBe(
      [400, 960]
        .map(
          (w) =>
            `https://media.example/cdn-cgi/image/width=${w},fit=scale-down,format=avif,metadata=none/media/display/sha256/${sha}.jpg ${w}w`,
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

  it("shows a listing photo at its display sizes alone, the largest where a file would open", () => {
    const store = { base: "https://edge.example", prefix: "media" };
    const photo = { ...jpg, folder: "listing-photo" } as const;
    const sized = (width: number) =>
      `https://edge.example/media/sized/width=${width},fit=scale-down,format=webp,metadata=none/media/listing-photo/sha256/${sha}.jpg`;
    expect(photoSrc(store, photo)).toBe(sized(400));
    expect(photoSrcSet(store, photo, "webp")).toBe(
      [400, 960, 1920].map((width) => `${sized(width)} ${width}w`).join(", "),
    );
    expect(mediaFileSrc(store, photo)).toBe(sized(1920));
    // Its owner reads the file by the store's signed address.
    expect(mediaFileSrc({ file: () => "https://signed.example/photo" }, photo)).toBe(
      "https://signed.example/photo",
    );
  });
});

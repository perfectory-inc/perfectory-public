import { describe, expect, it } from "vitest";
import { mediaFileSrc, photoSrc, photoSrcSet } from "@/lib/media/photo-src";
import { listingPhotoImageSrc, listingPhotoStore } from "./photos";

describe("listing photo urls", () => {
  it("uses the authenticated proxy path with photo_id instead of r2_key", () => {
    const src = listingPhotoImageSrc("lst_123", {
      photo_id: "lph_456",
      r2_key: "listings/lst_123/lph_456.jpg",
    });

    expect(src).toBe("/api/proxy/listings/lst_123/photos/lph_456");
    expect(src).not.toContain("listings/lst_123/lph_456.jpg");
  });

  // Root ADR-0634 §6: a private store is shown as stored, through the photo's own route.
  it("names the stored file through the photo's route and makes no display size of it", () => {
    const store = listingPhotoStore("lst_123", { photo_id: "lph_456", r2_key: "ignored" });
    const photo = { sha256: "a".repeat(64), media_format: "jpg" };
    const route = "/api/proxy/listings/lst_123/photos/lph_456";

    expect(mediaFileSrc(store, photo)).toBe(route);
    expect(photoSrc(store, photo)).toBe(route);
    expect(photoSrcSet(store, photo, "webp")).toBeNull();
  });
});

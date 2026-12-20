// @vitest-environment node
import { describe, expect, it } from "vitest";
import { descriptionText } from "@/lib/listings/platform";
import { storedPhoto } from "@/lib/media/photo-src";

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
    expect(storedPhoto(`media/listing-photo/pending/${sha}`)).toBeNull();
    expect(storedPhoto("sale-properties/photos/x.jpg")).toBeNull();
    expect(storedPhoto("")).toBeNull();
  });
});

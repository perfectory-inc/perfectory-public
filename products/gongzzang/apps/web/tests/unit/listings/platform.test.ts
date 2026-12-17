// @vitest-environment node
import { describe, expect, it } from "vitest";
import { descriptionText } from "@/lib/listings/platform";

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

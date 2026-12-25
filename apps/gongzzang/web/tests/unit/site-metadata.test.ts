// @vitest-environment node

import { describe, expect, it } from "vitest";
import robots from "@/app/robots";
import sitemap from "@/app/sitemap";

describe("site metadata files", () => {
  it("name the site's own origin", () => {
    expect(robots().sitemap).toBe("http://localhost:3000/sitemap.xml");
    expect(sitemap().map(({ url }) => url)).toEqual([
      "http://localhost:3000/listings",
      "http://localhost:3000/complexes",
    ]);
  });
});

// @vitest-environment node

import { afterEach, describe, expect, it } from "vitest";
import robots from "@/app/robots";
import sitemap from "@/app/sitemap";
import { env } from "@/lib/env";

describe("site metadata files", () => {
  const redirect = env.ZITADEL_REDIRECT_URI;
  afterEach(() => {
    env.ZITADEL_REDIRECT_URI = redirect;
  });

  it("name the site's own origin", () => {
    expect(robots().sitemap).toBe("http://localhost:3000/sitemap.xml");
    expect(sitemap().map(({ url }) => url)).toEqual(["http://localhost:3000/listings"]);
  });

  it("let a search engine read everything where nothing may be listed, so that it reads the noindex", () => {
    env.ZITADEL_REDIRECT_URI = "https://next.gongzzang.app/api/auth/callback";
    expect(robots()).toEqual({ rules: { userAgent: "*", allow: "/" } });
  });
});

// @vitest-environment node
import { NextRequest } from "next/server";
import { expect, it } from "vitest";
import { proxy } from "@/proxy";

it("opens the map at the site's own address, which the browser remembers for a day", async () => {
  const answer = await proxy(new NextRequest("http://localhost:3000/?from=card"));
  expect(answer.status).toBe(307);
  expect(answer.headers.get("location")).toBe("http://localhost:3000/listings?from=card");
  expect(answer.headers.get("cache-control")).toBe("public, max-age=86400");
});

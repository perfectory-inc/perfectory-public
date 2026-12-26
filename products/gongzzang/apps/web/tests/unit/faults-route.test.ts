// @vitest-environment node

import { NextRequest } from "next/server";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { POST } from "@/app/api/faults/route";
import { siteOrigin } from "@/lib/site-origin";

const LINE = {
  kind: "page_broken",
  screen: "/me/listings/_",
  number: "48213077",
  release: "0123456789ab",
  name: "TypeError",
  at: "chunks/0abc~x.js:1:2345",
};

const said = vi.spyOn(console, "info");
beforeEach(() => void said.mockReset());
afterEach(() => vi.unstubAllEnvs());

function send(line: unknown, headers: Record<string, string> = {}) {
  const body = typeof line === "string" ? line : JSON.stringify(line);
  return POST(
    new NextRequest(`${siteOrigin()}/api/faults`, {
      method: "POST",
      body,
      headers: {
        origin: siteOrigin(),
        "content-length": String(new TextEncoder().encode(body).length),
        ...headers,
      },
    }),
  );
}

it("keeps one line, which the alarm on the server's own faults does not take for one of those", async () => {
  expect((await send(LINE)).status).toBe(204);
  expect(said).toHaveBeenCalledExactlyOnceWith(JSON.stringify({ event: "screen_fault", ...LINE }));
  expect(said.mock.calls[0]?.[0]).not.toMatch(/ERROR|Error:/);
});

it("takes a fault that has no error of ours", async () => {
  const { release, name, at, ...least } = LINE;
  expect((await send({ ...least, kind: "map_layers_missing" })).status).toBe(204);
});

it.each([
  ["a field that is not one of ours", { ...LINE, message: "010-0000-0000" }],
  ["an address with its value", { ...LINE, screen: "/me/listings/019e" }],
  ["a kind nobody counts", { ...LINE, kind: "slow" }],
  ["words in a field of a fixed form", { ...LINE, name: "He wrote this" }],
  ["a file that is not ours", { ...LINE, at: "https://elsewhere.example/a.js:1:2" }],
  ["a line that would ring the server's alarm", { ...LINE, name: "ERROR" }],
  ["what is no JSON", "kind=page_broken"],
])("refuses %s, and keeps nothing", async (_, line) => {
  expect((await send(line)).status).toBe(400);
  expect(said).not.toHaveBeenCalled();
});

it("refuses another site, a body of no said length and one past 2 KB", async () => {
  expect((await send(LINE, { origin: "https://elsewhere.example" })).status).toBe(403);
  expect((await send(LINE, { "content-length": "" })).status).toBe(411);
  expect((await send(" ".repeat(2049))).status).toBe(413);
  expect(said).not.toHaveBeenCalled();
});

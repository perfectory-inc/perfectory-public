import { readdirSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import GlobalError from "@/app/global-error";
import { SCREENS, screenOf } from "@/lib/fault-line";
import { reportFault, reportUncaught } from "@/lib/faults";

const send = vi.fn<(to: string, body: string) => boolean>(() => true);
const lines = () => send.mock.calls.map(([, body]) => JSON.parse(body));

function thrown(name: string, at = "chunks/0abc.js?dpl=1:3:45", digest?: string): Error {
  const error = Object.assign(new Error("what the person wrote"), digest && { digest });
  error.name = name;
  error.stack = `${name}: what the person wrote\n    at x (https://a.example/_next/static/${at})`;
  return error;
}

beforeEach(() => {
  send.mockClear();
  vi.stubGlobal("navigator", { sendBeacon: send });
  window.history.replaceState(null, "", "/me/listings/019e?edit=price");
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("the screens a fault names", () => {
  const APP = join(process.cwd(), "app");
  const pages = readdirSync(APP, { recursive: true, encoding: "utf8" })
    .filter((path) => path.endsWith("page.tsx"))
    .map((path) => relative(APP, join(APP, path, "..")).split(sep))
    .map((parts) => `/${parts.filter((part) => part && !part.startsWith("(")).join("/")}`);

  it.each(pages)("has the page %s, by its shape", (page) => {
    expect(screenOf(page.replace(/\[\w+\]/g, "019e"))).toBe(page.replace(/\[\w+\]/g, "_"));
  });

  it("holds no value and no question", () => {
    expect(SCREENS.filter((each) => /[?=]/.test(each))).toEqual([]);
    expect(screenOf("/wp-admin/kim")).toBe("other");
  });
});

it("sends where in our files it broke and on which screen, never its words or the address", () => {
  const number = reportFault("page_broken", thrown("TypeError"));

  expect(number).toMatch(/^\d{8}$/);
  expect(send.mock.calls[0]?.[0]).toBe("/api/faults");
  expect(lines()).toEqual([
    {
      kind: "page_broken",
      screen: "/me/listings/_",
      number,
      name: "TypeError",
      at: "chunks/0abc.js:3:45",
    },
  ]);
});

it("sends the same fault of a screen once, and gives its number again", () => {
  const first = reportFault("map_layers_missing");
  expect(reportFault("map_layers_missing")).toBe(first);
  window.history.replaceState(null, "", "/listings");
  expect(reportFault("map_layers_missing")).not.toBe(first);
  expect(send).toHaveBeenCalledTimes(2);
});

it("leaves the screen alone whatever was thrown and whether or not it can be sent", () => {
  send.mockImplementationOnce(() => {
    throw new TypeError("no beacon");
  });
  expect(() => reportFault("map_raster_fallback")).not.toThrow();
  for (const each of [null, "a word", { name: 3, stack: {} }]) reportFault("page_broken", each);
  expect(lines().slice(1)).toEqual([
    { kind: "page_broken", screen: "/me/listings/_", number: expect.any(String) },
  ]);
});

it("hears of an uncaught error only when it is our own code's", () => {
  reportUncaught(undefined);
  reportUncaught(new Error("Script error."));
  const injected = thrown("RangeError");
  injected.stack += "\n    at y (chrome-extension://abc/inject.js:1:1)";
  reportUncaught(injected);
  expect(send).not.toHaveBeenCalled();

  reportUncaught(thrown("RangeError"));
  expect(lines()).toMatchObject([{ kind: "uncaught", name: "RangeError" }]);
});

it("shows the number to say when asking, the server's own when it threw", async () => {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  render(<GlobalError error={thrown("Error", "chunks/1.js:1:1", "3141592653")} retry={() => {}} />);

  expect(await screen.findByText("오류 번호 3141592653")).toBeTruthy();
  expect(lines()).toMatchObject([{ kind: "page_broken", number: "3141592653" }]);
});

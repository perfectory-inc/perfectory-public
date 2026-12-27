import { renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { openPaper, usePhotoAccept, withoutHeic } from "./photo";

const heicTo = vi.hoisted(() => vi.fn());
vi.mock("heic-to/csp", () => ({ heicTo }));

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it.each(["heic", "heix", "hevc", "mif1"])(
  "a photo of the %s kind goes up as a JPEG, whatever it is called",
  async (brand) => {
    heicTo.mockResolvedValue(new Blob(["jpeg"], { type: "image/jpeg" }));
    const said = await withoutHeic(new File([`\0\0\0\x18ftyp${brand}rest`], "IMG_1.HEIC"));
    expect([said.name, said.type, await said.text()]).toEqual(["IMG_1.jpg", "image/jpeg", "jpeg"]);
  },
);

it("any other file goes up as it is, without the converter", async () => {
  heicTo.mockReset();
  const pdf = new File(["%PDF-1.7 and more"], "deed.pdf", { type: "application/pdf" });
  expect(await withoutHeic(pdf)).toBe(pdf);
  expect(heicTo).not.toHaveBeenCalled();
});

it.each([
  ["Google Inc.", "image/jpeg,image/heic,image/heif,.heic,.heif"],
  ["Apple Computer, Inc.", "image/jpeg"],
])("a browser by %s is offered %s", (vendor, accept) => {
  vi.spyOn(navigator, "vendor", "get").mockReturnValue(vendor);
  expect(renderHook(() => usePhotoAccept("image/jpeg")).result.current).toBe(accept);
});

/** The test browser opens no picture: only bytes that begin with "photo" are one, whatever the name says. */
const openPhotos = () =>
  vi.stubGlobal("createImageBitmap", async (file: Blob) => {
    if (!(await file.text()).startsWith("photo")) throw new Error("not a picture");
    return { width: 4, height: 3, close: () => {} };
  });

it.each([
  ["a page named .jpg", ["<html>403 Forbidden</html>"], "deed.jpg", "image/jpeg"],
  ["a page named .pdf", ["<html>403 Forbidden</html>"], "deed.pdf", "application/pdf"],
  ["an empty file", [], "deed.pdf", "application/pdf"],
])("a paper that does not open is told at once: %s", async (_, bytes, name, type) => {
  openPhotos();
  await expect(openPaper(new File(bytes, name, { type }))).rejects.toThrow();
});

it("a PDF opens by its first bytes, whatever it is called", async () => {
  openPhotos();
  const pdf = new File(["%PDF-1.7 and more"], "deed.jpg", { type: "image/jpeg" });
  expect(await openPaper(pdf)).toBe(pdf);
});

it("a HEIC paper opens as a JPEG and keeps the name it was picked by", async () => {
  openPhotos();
  heicTo.mockResolvedValue(new Blob(["photo"], { type: "image/jpeg" }));
  const opened = await openPaper(new File(["\0\0\0\x18ftypheicrest"], "IMG_1.HEIC"));
  expect([opened.name, opened.type, await opened.text()]).toEqual([
    "IMG_1.HEIC",
    "image/jpeg",
    "photo",
  ]);
});

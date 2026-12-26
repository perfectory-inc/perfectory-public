import { renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { usePhotoAccept, withoutHeic } from "./photo";

const heicTo = vi.hoisted(() => vi.fn());
vi.mock("heic-to/csp", () => ({ heicTo }));

afterEach(() => vi.restoreAllMocks());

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

// @vitest-environment happy-dom
import { screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";

import { type Asked, id, serves, shows } from "../testing/serves";
import { ComplexesPage } from "./ComplexesPage";

const complexes = Array.from({ length: 51 }, (_, at) => ({
  complex_id: id(at),
  official_complex_code: String(999000 + at),
  name: `합성단지 ${String(at).padStart(2, "0")}`,
  kind: "national",
  status: "operating",
  sido_code: "99",
  sido_name: "합성시",
  development_stage: "preparing",
  official_area_sqm: "3305.50",
  profile_object_key: `serving/industrial_complex/profile/${id(at)}.json`,
  content_sha256: "0",
}));

const show = (complexId: string | null) => {
  const index = vi.fn(() => ({ complexes }));
  const profile = vi.fn((_document: string) => ({ attributes: { ...complexes[7], kind_raw: "국가산업단지", published_at_utc: "2099-01-01T00:00:00Z" } }));
  serves({ industrialComplexDocument: ({ path }: Asked) => (path?.document === "index/current.json" ? index() : profile(path?.document ?? "")) });
  shows(<ComplexesPage complexId={complexId} />);
  return { index, profile };
};

it("shows more of a list it read once", async () => {
  const { index, profile } = show(null);
  expect(await screen.findByRole("link", { name: "합성단지 00" })).toBeTruthy();
  expect(screen.getByText(/51개 가운데 50개/)).toBeTruthy();
  screen.getByRole("button", { name: "더 보기" }).click();
  expect(await screen.findByRole("link", { name: "합성단지 50" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "더 보기" })).toBeNull();
  expect(index).toHaveBeenCalledTimes(1);
  expect(profile).not.toHaveBeenCalled();
});

it("opens one by the document its line names", async () => {
  const { profile } = show(id(7));
  expect(await screen.findByText("국가산업단지")).toBeTruthy();
  expect(profile).toHaveBeenCalledExactlyOnceWith(`profile/${id(7)}.json`);
});

it("says so when no complex has the address's id", async () => {
  const { profile } = show("nowhere");
  expect(await screen.findByText("없는 산업단지입니다")).toBeTruthy();
  expect(profile).not.toHaveBeenCalled();
});

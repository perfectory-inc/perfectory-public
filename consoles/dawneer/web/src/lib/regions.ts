// The names of the regions a screen holds only the codes of.
import { regionLookup } from "@perfectory/platform/data";
import { useNames } from "./names";

/** The 10-digit legal-dong code of a region's code, or of the parcel whose number starts with it. */
const whole = (code: string) => code.slice(0, 10).padEnd(10, "0");

export type NameOf = (code: string) => string | undefined;

/**
 * Names the regions `codes` stand for today, by the 시군구, 법정동 or parcel code given; one is not named until its answer is
 * here. A code that no region has reads as itself, or as `unknown` says where the screen shows the code already.
 */
export function useRegionNames(
  codes: readonly string[],
  unknown: NameOf = (code) => `지역 코드 ${code}`,
): NameOf {
  const { names, waits } = useNames("regions", codes.map(whole), 200, async (asked) =>
    (await regionLookup({ query: { codes: asked.join(",") } })).data.found.map(({ asked: code, region }) => [code, region?.full_name]),
  );
  return (code) => names.get(whole(code)) ?? (waits && !names.has(whole(code)) ? undefined : unknown(code));
}

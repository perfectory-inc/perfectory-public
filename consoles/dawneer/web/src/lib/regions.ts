// The names of the regions a screen holds only the codes of.
import { useQuery } from "@tanstack/react-query";

import type { DawneerClient } from "../api/client";

const AT_ONCE = 200;

/** The 10-digit legal-dong code of a region's code, or of the parcel whose number starts with it. */
const whole = (code: string) => code.slice(0, 10).padEnd(10, "0");

export type NameOf = (code: string) => string | undefined;

/**
 * Names the regions `codes` stand for today, by the 시군구, 법정동 or parcel code given; nothing is named until the answer is
 * here. A code that no region has reads as itself, or as `unknown` says where the screen shows the code already.
 */
export function useRegionNames(
  client: DawneerClient,
  codes: readonly string[],
  unknown: NameOf = (code) => `지역 코드 ${code}`,
): NameOf {
  const asked = [...new Set(codes.map(whole))].sort();
  const found = useQuery({
    queryKey: ["regions", asked],
    queryFn: async () => {
      const parts = Array.from({ length: Math.ceil(asked.length / AT_ONCE) }, (_, at) =>
        client.regions(asked.slice(at * AT_ONCE, (at + 1) * AT_ONCE)),
      );
      return new Map((await Promise.all(parts)).flat().map(({ asked: code, region }) => [code, region?.full_name]));
    },
    enabled: asked.length > 0,
    staleTime: Number.POSITIVE_INFINITY,
  });
  return (code) => (found.data || found.isError ? (found.data?.get(whole(code)) ?? unknown(code)) : undefined);
}

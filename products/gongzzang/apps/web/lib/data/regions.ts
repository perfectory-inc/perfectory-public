import { queryOptions } from "@tanstack/react-query";
import { edgeDocument } from "@/lib/api/edge-document";
import type { components } from "@/lib/api/foundation-data.generated";
import { env } from "@/lib/public-env";

type Region = components["schemas"]["Region"];
/** 고를 수 있는 지역 하나: 시·군·구(5자리)나 시·도(2자리). */
export type Area = Pick<Region, "code" | "name" | "full_name" | "level">;

const regionsAt = (path: string, signal: AbortSignal) =>
  edgeDocument("region", `${env.NEXT_PUBLIC_PLATFORM_API_BASE_URL}/v1/regions${path}`, signal);

async function under(parent: string | null, signal: AbortSignal): Promise<readonly Area[]> {
  const body = (await regionsAt(parent ? `?parent=${parent}` : "", signal)) as
    | components["schemas"]["RegionsResponse"]
    | undefined;
  return body?.regions ?? [];
}

/** 구로 나뉜 시는 구를 골라요: 매물의 주소가 구까지라, 시의 번호로는 맞는 매물이 없어요. */
export const undivided = (areas: readonly Area[]): readonly Area[] =>
  areas.filter(
    ({ full_name }) => !areas.some((other) => other.full_name.startsWith(`${full_name} `)),
  );

/** 전국의 시·도와 시·군·구. */
export const areasQuery = queryOptions({
  queryKey: ["region", "areas"],
  queryFn: async ({ signal }) => {
    const wide = await under(null, signal);
    const inside = await Promise.all(wide.map(({ code }) => under(code, signal)));
    return { wide, narrow: inside.flatMap(undivided) };
  },
  staleTime: 60 * 60_000,
});

/** 지역 서비스가 한 번에 받는 번호의 수. */
const ASKED = 200;

/** 지역들의 지금 이름, 물은 번호로. 없어진 번호는 빠져요. 물을 번호가 없으면 물음도 없어요. */
export const areaNamesQuery = (codes: readonly string[]) => {
  const asked = [...new Set(codes)].toSorted();
  if (asked.length === 0) return null;
  return queryOptions({
    queryKey: ["region", "names", ...asked],
    queryFn: async ({ signal }) => {
      const names = new Map<string, Area>();
      for (let at = 0; at < asked.length; at += ASKED) {
        const some = asked.slice(at, at + ASKED).map((code) => code.padEnd(10, "0"));
        const body = (await regionsAt(`:lookup?codes=${some.join(",")}`, signal)) as
          | components["schemas"]["RegionLookupResponse"]
          | undefined;
        for (const [index, { region }] of (body?.found ?? []).entries()) {
          const code = asked[at + index];
          if (region && code) names.set(code, region);
        }
      }
      return names;
    },
    staleTime: 60 * 60_000,
  });
};

/** 짧은 이름: 「안산시 상록구」, 「부산 중구」. 도는 빼고, 광역시는 줄여요. */
export function shortArea({ full_name }: Pick<Area, "full_name">): string {
  const [first = "", ...rest] = full_name.split(" ");
  if (rest.length === 0) return first;
  const city = first.replace(/(특별자치시|통합특별시|특별시|광역시)$/, "");
  return city === first ? rest.join(" ") : [city, ...rest].join(" ");
}

/** 「부산 중구」로도, 「경기도 안산시」로도, 「상록구」로도 찾아요. */
export const isNamed = (area: Area, text: string): boolean =>
  area.full_name.includes(text) || shortArea(area).includes(text);

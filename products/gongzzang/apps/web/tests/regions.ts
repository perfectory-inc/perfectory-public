/** 지역 서비스가 답하는 지어낸 지역들. */
const REGIONS = [
  { code: "9900000000", name: "가람도", full_name: "가람도", level: "sido" },
  { code: "9999900000", name: "가람시", full_name: "가람도 가람시", level: "sigungu" },
  { code: "9988800000", name: "나루군", full_name: "가람도 나루군", level: "sigungu" },
];
const short = (region: (typeof REGIONS)[number]) => ({
  ...region,
  code: region.code.slice(0, region.level === "sido" ? 2 : 5),
});

/** 지역을 묻는 주소의 답. 다른 것을 물으면 없어요. */
export function regionsAt(url: string): unknown {
  const { pathname, searchParams } = new URL(url, "http://x");
  if (!/^(\/v1)?\/regions(:lookup)?$/.test(pathname)) return undefined;
  if (pathname.endsWith(":lookup")) {
    const codes = searchParams.get("codes")?.split(",") ?? [];
    return {
      found: codes.map((code) => ({ region: REGIONS.find((each) => each.code === code) ?? null })),
    };
  }
  const level = searchParams.has("parent") ? "sigungu" : "sido";
  return { regions: REGIONS.filter((each) => each.level === level).map(short) };
}

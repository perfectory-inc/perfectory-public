import { infiniteQueryOptions, keepPreviousData, queryOptions } from "@tanstack/react-query";
import type { Find } from "@/lib/listings/address";
import { toCql2 } from "@/lib/listings/filters";
import { type By, fetchListingCount, fetchListingPage } from "@/lib/listings/platform";

/**
 * 처음 온 사람의 목록이 보는 네모(`서,남,동,북`)예요: 서울·인천·경기를 감싸요. 지도에 보이는 네모는 화면의 크기마다 달라, 서버와
 * 어느 화면이나 같은 것을 묻게 정해 뒀어요.
 */
export const CAPITAL = "124.5,36.8,127.9,38.4"; // public-repository-safety: reviewed-runtime-coordinate
/** 그 셋의 행정구역 코드. 네모에는 다른 시도도 걸려요. */
const CAPITAL_CODES = ["11", "28", "41"];

/** 주소가 어디를 볼지 말하지 않아요. */
export const saysNoPlace = ({ spot, filters }: Find): boolean =>
  spot === null && !("admin_code" in filters);

/** 한 번에 받는 매물. 첫 쪽은 문서에 실려 오니, 눈에 닿는 것의 서너 배면 돼요. */
const PAGE = 20;

type Asked = Pick<Find, "filters"> & { readonly box: string | null };
/** 숨겨진 매물의 수는 조건이 아니라 네모에서 세니, 수도권도 네모를 함께 보내요. */
const wanted = ({ filters, box }: Asked) => ({
  filters: box === CAPITAL ? { ...filters, admin_code: CAPITAL_CODES } : filters,
  ...(box && { box }),
});
const keyOf = ({ filters, box }: Asked) => [box ?? "", toCql2(filters) ?? ""];

/** 그곳의 매물. 서버도 브라우저도 이대로 물어요. */
export const listingsQuery = (asked: Asked & Pick<Find, "sort">, as?: By) =>
  infiniteQueryOptions({
    queryKey: ["listings", asked.sort, ...keyOf(asked)],
    queryFn: ({ pageParam, signal }) =>
      fetchListingPage(
        wanted(asked),
        { sort: asked.sort, page_size: PAGE, ...(pageParam && { page_token: pageParam }) },
        signal,
        as,
      ),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_page_token ?? undefined,
    placeholderData: keepPreviousData,
  });

/** 그곳의 매물이 몇 개인지. */
export const listingCountQuery = (asked: Asked, as?: By) =>
  queryOptions({
    queryKey: ["listing-count", ...keyOf(asked)],
    queryFn: ({ signal }) => fetchListingCount(wanted(asked), signal, as),
    placeholderData: keepPreviousData,
  });

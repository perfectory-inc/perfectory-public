import { useQueries } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { dongQuery, parcelAddress } from "@/lib/api/parcels";

/** 필지들의 지번 주소. 읽지 못한 동네 이름은 빠져요. */
export function useAddresses(pnus: readonly string[]): string[] {
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const read = useQueries({ queries: pnus.map(dongQuery) });
  return pnus.map((pnu, at) => parcelAddress(pnu, read[at]?.data ?? undefined, mountain));
}

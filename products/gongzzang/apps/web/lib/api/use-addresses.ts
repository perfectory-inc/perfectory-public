import { useReads } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { useAsides } from "@/lib/aside";
import { dongQuery, parcelAddress } from "@/lib/parcels/address";

/** 필지의 PNU, 또는 고를 때의 이름(`label`)이 있는 필지. */
type Lot = string | { readonly pnu: string; readonly label?: string | undefined };

/** 필지들의 지번 주소. 동네 이름을 읽기 전에는 고를 때의 이름이고, 그것도 없으면 지번만이에요. */
export function useAddresses(lots: readonly Lot[]): string[] {
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const asked = lots.map((lot) => (typeof lot === "string" ? { pnu: lot, label: undefined } : lot));
  const towns = useAsides(useReads(asked.map(({ pnu }) => dongQuery(pnu))), "town");
  return asked.map(({ pnu, label }, at) => {
    const dong = towns[at]?.full_name;
    return (!dong && label) || parcelAddress(pnu, dong, mountain);
  });
}

/** @jsxImportSource @perfectory/ui */
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { parcelPlaceQuery } from "@/features/parcel";
import { dongQuery, parcelAddress } from "@/lib/api/parcels";
import { jibunOf } from "@/lib/identity/jibun";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import type { Place } from "@/lib/search/data-api";
import { WaitingPanel } from "../frame/waiting-panel";

/** 주소가 부른 번호의 땅이 지금은 어느 번호인지. 장소를 읽지 못하면 부른 번호 그대로예요. */
export function useOfToday(asked: string): {
  readonly pnu: string;
  readonly place: Place | undefined;
  /** 지금은 없는 땅: 나뉘었는지 합쳐졌는지, 어디로 이어지는지는 장소가 말하지 않아요. */
  readonly gone: boolean;
  readonly reading: boolean;
} {
  const { data: place, isPending } = useQuery(parcelPlaceQuery(asked));
  return {
    pnu: place?.current_code ?? asked,
    place,
    gone: place?.status === "historic",
    reading: isPending,
  };
}

/** 지금은 없는 땅의 판. */
export function Gone({ title }: { readonly title: string }): React.ReactElement {
  const t = useTranslations("find.parcel");
  const read = { loading: false, failed: false, again: () => {} };
  return <WaitingPanel title={title} way={usePanelWay()} read={read} none={{ title: t("gone") }} />;
}

/** 부른 옛 번호의 지번. 동의 번호만 바뀌어 지번이 그대로면 `null` 이에요. */
export function useOldJibun(asked: string, pnu: string, dong: string | undefined): string | null {
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const moved = asked.slice(0, 10) !== pnu.slice(0, 10);
  const { data: was, isPending } = useQuery({ ...dongQuery(asked), enabled: moved });
  if (asked === pnu || (moved && isPending)) return null;
  const old = parcelAddress(asked, moved ? was?.split(" ").at(-1) : dong, mountain);
  return old === parcelAddress(pnu, dong, mountain) || old === jibunOf(pnu, mountain) ? null : old;
}

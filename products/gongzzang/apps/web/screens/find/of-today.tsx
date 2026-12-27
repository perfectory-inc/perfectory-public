/** @jsxImportSource @perfectory/ui */
import {
  Button,
  Panel,
  PanelName,
  PanelSection,
  Result,
  Skeleton,
  Stack,
  Text,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { parcelPlaceQuery } from "@/features/parcel";
import { dongQuery, parcelAddress, regionQuery } from "@/lib/api/parcels";
import { jibunOf } from "@/lib/identity/jibun";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import type { Place } from "@/lib/search/data-api";
import { focusMap } from "@/stores/map";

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

/** 땅의 이름: 동까지의 지역을 작게, 동과 지번을 크게. */
export function LandName({
  region,
  name,
  children,
}: {
  readonly region: string | null | undefined;
  readonly name: string;
  readonly children?: React.ReactNode;
}): React.ReactElement {
  return (
    <Stack gap="4" align="start">
      {region && (
        <Text typography="body-small" color="secondary">
          {region}
        </Text>
      )}
      <PanelName>{name}</PanelName>
      {children}
    </Stack>
  );
}

/** 지금은 없는 땅의 판. 땅의 자리는 아무도 말하지 않아서, 그 동으로만 지도를 보내요. */
export function Gone({
  title,
  pnu,
}: {
  readonly title: string;
  readonly pnu: string;
}): React.ReactElement {
  const t = useTranslations("find.parcel");
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const { truncate } = usePanelStack();
  const way = usePanelWay();
  const { data: region, isPending } = useQuery(regionQuery(pnu));
  const names = region?.full_name.split(" ") ?? [];
  const dong = names.pop();
  const { lat, lon } = region ?? {};
  const see = () => {
    if (lat == null || lon == null) return;
    focusMap({ lat, lon });
    truncate(0);
  };
  return (
    <Panel title={title} {...way}>
      <PanelSection>
        {isPending ? (
          <Skeleton size="block" />
        ) : (
          <LandName region={names.join(" ")} name={parcelAddress(pnu, dong, mountain)} />
        )}
      </PanelSection>
      <PanelSection>
        <Result
          title={t("gone")}
          description={t("goneWhat")}
          action={
            dong &&
            lat != null &&
            lon != null && (
              <Button size="s" variant="weak" onPress={see}>
                {t("seeDong", { dong })}
              </Button>
            )
          }
        />
      </PanelSection>
    </Panel>
  );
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

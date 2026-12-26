"use client";
import { create } from "zustand";
import type { Spot } from "@/lib/listings/address";
import type { ListingDot } from "@/lib/map/listing-points";

/** 「관심」이나 「내 매물」을 보는 동안 지도에 보일 것: 매물의 자리와 산업단지의 번호. */
export interface OnlyOnMap {
  readonly listings: readonly ListingDot[];
  readonly complexes: readonly string[];
  /** 다 읽었어요. 지도는 이때 한 번 모두 보이게 맞추고, 그 뒤에는 그대로 둬요. */
  readonly settled: boolean;
  /** 목록 옆에 열린 매물. */
  readonly on?: string | undefined;
  readonly onListing?: ((id: string) => void) | undefined;
}

interface MapState {
  /** 찾기가 지도를 보낸 자리. 바뀔 때마다 지도가 그리로 가요. */
  readonly focus: { readonly lat: number; readonly lon: number } | null;
  /** 지도가 마지막에 선 자리: 다른 화면에 다녀와도 여기서 이어 봐요. */
  readonly spot: Spot | null;
  /** 「내 위치」로 간 자리. 지도가 여기 서 있는 동안은 주소에 적지 않아요: 주소는 남에게 보내기도 해요. */
  readonly me: { readonly lat: number; readonly lon: number } | null;
  /** 지금 보이는 네모(`서,남,동,북`). 지도를 기다리는 동안은 없고, 지도를 못 그리면 `null`: 전국이에요. */
  readonly box: string | null | undefined;
  /** 지금 보이는 산업단지의 번호. 지도가 아직 모르면 없고, 지도에 못 그리면 `null`: 전국이에요. */
  readonly complexes: readonly string[] | null | undefined;
  /** 휴대폰의 지도에서 고른 매물. 한 번 더 누르면 자세히 봐요. */
  readonly picked: string | null;
  /** 목록에서 마우스를 올린 매물: 지도의 이름표가 도드라져요. */
  readonly pointed: ListingDot | null;
  /** 이것만 보여요. `null` 이면 모두 보여요. */
  readonly kept: OnlyOnMap | null;
  /** 매물을 올리며 주소를 고르는 중: 고른 땅을 모두 보이고, 누른 땅은 판을 열지 않고 더 골라요. */
  readonly picking: {
    readonly pnus: readonly string[];
    readonly onPick: (pnu: string) => void;
  } | null;
  /** 면적을 평으로 볼까. */
  readonly pyeong: boolean;
}

export const useMapStore = create<MapState>(() => ({
  focus: null,
  spot: null,
  me: null,
  box: undefined,
  complexes: undefined,
  picked: null,
  pointed: null,
  kept: null,
  picking: null,
  pyeong: false,
}));

/** 찾은 곳을 보일 때 지도가 다가가는 만큼. */
export const FOCUS_ZOOM = 15;

/** 지도를 그리로 보내요. 지도가 없는 화면에서는 다음에 열리는 지도가 거기서 시작해요. */
export const focusMap = ({ lat, lon }: { lat: number; lon: number }): void =>
  useMapStore.setState({ focus: { lat, lon }, spot: { lat, lon, zoom: FOCUS_ZOOM } });

"use client";
import { create } from "zustand";
import { persist } from "zustand/middleware";

/** 최근 본 매물 하나. 메뉴의 두 줄은 볼 때 적어 두어, 메뉴를 그리려고 매물을 다시 읽지 않아요. */
export interface RecentListing {
  readonly id: string;
  /** 무엇·어디. */
  readonly label: string;
  /** 값. */
  readonly note: string;
}

const MOST = 20;

/** 이 브라우저에서 최근에 본 매물, 새로 본 것부터. 로그인하지 않아도 남아요. */
export const useRecentListings = create(
  persist<{ readonly listings: readonly RecentListing[] }>(() => ({ listings: [] }), {
    name: "recent-listings",
  }),
);

export const sawListing = (seen: RecentListing): void => {
  useRecentListings.setState(({ listings }) => ({
    listings: [seen, ...listings.filter(({ id }) => id !== seen.id)].slice(0, MOST),
  }));
};

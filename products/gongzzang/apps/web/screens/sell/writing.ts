"use client";

import { isWaiting, Read, useReads } from "@perfectory/ui/read";
import { useCallback } from "react";
import { parcelBuildingsQuery } from "@/features/parcel";
import type { BuildingsResponse } from "@/lib/api/buildings";
import { isUnread, type Step } from "@/lib/listings/answers";
import { type Draft, useDraft } from "@/lib/listings/draft";
import { type Answers, offeredAt, type Place, withSpaces } from "@/lib/listings/schema";
import { unitsOf } from "@/lib/listings/units";

export type Change = (to: Partial<Answers> | ((now: Answers) => Answers)) => void;

/** 매물 하나의 답을 적는 일. 새로 올릴 때와 고칠 때가 같아요. */
export interface Writing {
  readonly draft: Draft;
  /** 적은 답. 고른 주소에 무엇이 서 있는지는 건축물대장이 채워요. */
  readonly answers: Answers;
  readonly change: Change;
  readonly go: (step: Step, fixing?: boolean) => void;
  readonly register: {
    readonly loading: boolean;
    readonly failed: boolean;
    readonly again: () => void;
    /** 못 읽은 대장 없이 이어 적어요: 건물은 이름 없이 하나로 적혀요. */
    readonly without: () => void;
  };
  readonly uploading: (count: (now: number) => number) => void;
  readonly remember: (sent: Draft["sent"]) => void;
  readonly forget: () => void;
  readonly renew: () => void;
}

export const NO_REGISTER: BuildingsResponse = { buildings: [], unlinked_units: [] };

/** 대장의 건물 가운데 `scope` 로 내놓는 것을 채운 주소. */
function filled(place: Place, scope: Answers["scope"], register: BuildingsResponse): Place {
  const { pnu, spaces, before } = place;
  if (spaces !== null || scope === null) return place;
  const keys = register.buildings.map(({ register_pk }) => register_pk);
  const divided = unitsOf(register).length > 0;
  return { ...place, spaces: offeredAt(pnu, scope, { keys, divided }, before) };
}

const nothing = () => {};

export function useWriting(name: string, start: () => Draft, lasts = false): Writing {
  const { draft, setDraft, forget, renew } = useDraft(name, start, lasts);
  const { places, scope } = draft.answers;
  const blank = isUnread(draft.answers) ? places.filter(({ spaces }) => spaces === null) : [];
  const registers = useReads(blank.map(({ pnu }) => parcelBuildingsQuery(pnu)));
  const written = (place: Place) =>
    registers[blank.indexOf(place)]?.match({
      waiting: () => place,
      lost: () => place,
      read: (register) => filled(place, scope, register),
    }) ?? place;
  const answers = { ...draft.answers, places: places.map(written) };
  const busy = registers.some(isWaiting);
  const change: Change = useCallback(
    (to) =>
      setDraft((now) => ({
        ...now,
        renewed: false,
        answers: typeof to === "function" ? to(now.answers) : { ...now.answers, ...to },
      })),
    [setDraft],
  );
  return {
    draft,
    answers,
    change,
    go: (step, fixing = false) => setDraft((now) => ({ ...now, step, fixing })),
    register: {
      ...Read.all(registers).match<Pick<Writing["register"], "loading" | "failed" | "again">>({
        waiting: () => ({ loading: true, failed: false, again: nothing }),
        lost: ({ again }) => ({ loading: busy, failed: !busy, again }),
        read: () => ({ loading: false, failed: false, again: nothing }),
      }),
      without: () =>
        change((now) => ({
          ...now,
          places: answers.places.map((place) => filled(place, scope, NO_REGISTER)),
        })),
    },
    uploading: (count) => setDraft((now) => ({ ...now, uploading: count(now.uploading ?? 0) })),
    remember: (sent) => setDraft((now) => ({ ...now, sent })),
    forget,
    renew,
  };
}

/** `answers` 의 한 주소를 `to` 로. 거기 적었던 것은 옆에 남아요. */
export const placeWith = (answers: Answers, pnu: string, to: Place["spaces"]): Answers => ({
  ...answers,
  places: answers.places.map((place) => (place.pnu === pnu ? withSpaces(place, to) : place)),
});

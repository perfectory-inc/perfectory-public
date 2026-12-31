"use client";

import { type Dispatch, type SetStateAction, useEffect, useRef, useState } from "react";

/** 창을 닫은 뒤에 적던 것이 이 브라우저에 남는 동안. 매물에 적기 전 사진은 더 오래 남아요(매물 계약의 `unnamed_days`). */
const LEFT_MS = 7 * 24 * 60 * 60 * 1000;

/** 남은 글을 적던 것으로 읽어요. 못 읽는 것이면 null. */
type Read<T> = (text: string | null) => T | null;

/** 남은 글의 내용. JSON 이 아니면 null. */
export function jsonOf(text: string | null): unknown {
  try {
    return JSON.parse(text ?? "null");
  } catch {
    return null;
  }
}

/** 적다가 창을 닫은 것. 오래됐으면 지우고 없다고 해요. */
export function leftIn<T extends { readonly at?: number }>(name: string, read: Read<T>): T | null {
  const left = read(localStorage.getItem(name));
  if (!left || Date.now() - (left.at ?? 0) < LEFT_MS) return left;
  localStorage.removeItem(name);
  return null;
}

/** `name` 으로 남겨요. 자리가 모자라면 `lighter` 로 줄여서 남겨요. */
export function keep<T>(
  name: string,
  value: T,
  lighter: (value: T) => T,
  storage = sessionStorage,
): void {
  for (const what of [value, lighter(value)]) {
    try {
      storage.setItem(name, JSON.stringify(what));
      return;
    } catch {
      // 줄여도 모자라면 아래에서 지워요.
    }
  }
  storage.removeItem(name);
}

const same = <T>(value: T) => value;

/** 새로 고치거나 다른 화면에 다녀와도 `name` 으로 이 창에 남는 것. 처음이면 `start` 예요. */
export function useKept<T extends object>(
  name: string,
  {
    read,
    start,
    lasts = false,
    lighter = same,
    without = same,
  }: {
    readonly read: Read<T>;
    readonly start: () => T;
    /** 창을 닫아도 남아요(`leftIn`). */
    readonly lasts?: boolean;
    readonly lighter?: (value: T) => T;
    /** 브라우저에 남기지 않을 것을 뺀 것. */
    readonly without?: (value: T) => T;
  },
): {
  readonly value: T;
  readonly setValue: Dispatch<SetStateAction<T>>;
  readonly forget: () => void;
} {
  const [value, setValue] = useState(() => read(sessionStorage.getItem(name)) ?? start());
  // 보낸 뒤에 늦게 그려져도 다시 남기지 않아요: 다음에 적을 때 이것이 나와요.
  const gone = useRef(false);
  useEffect(() => {
    if (gone.current) return;
    const what = without(value);
    keep(name, what, lighter);
    if (lasts) keep(name, { ...what, at: Date.now() }, lighter, localStorage);
  }, [name, value, lasts, lighter, without]);
  return {
    value,
    setValue,
    forget: () => {
      gone.current = true;
      sessionStorage.removeItem(name);
      localStorage.removeItem(name);
    },
  };
}

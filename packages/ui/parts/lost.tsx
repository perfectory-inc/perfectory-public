"use client";

import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";
import { Text } from "./Text";
import { TextButton } from "./TextButton";

/** 못 읽은 것. */
export interface Lost {
  readonly error: unknown;
  readonly again: () => void;
}

interface Named {
  readonly name: string;
  readonly again: () => void;
}
type Tell = (from: string, one?: Named) => void;

const Telling = createContext<Tell | null>(null);
const Told = createContext<ReadonlyMap<string, Named>>(new Map());

/**
 * 판이나 옆 메뉴 하나가 놓이는 자리. 그 안에서 못 읽은 곁의 것들을 모아 두고, `Panel` 은 머리 아래에, `SideNav` 는 맨 아래에 보인다.
 * 제 자리까지 스스로 정하는 판은 이것으로 먼저 감싸고, 그 안의 자리는 바깥의 것을 같이 쓴다. `apart` 면 따로 모은다.
 */
export function LostReads({ apart = false, children }: { apart?: boolean; children: ReactNode }) {
  const inside = useContext(Telling) !== null && !apart;
  const [told, setTold] = useState<ReadonlyMap<string, Named>>(new Map());
  const tell = useCallback<Tell>((from, one) => {
    setTold((had) => {
      const now = new Map(had);
      if (one) now.set(from, one);
      else now.delete(from);
      return now;
    });
  }, []);
  if (inside) return children;
  return (
    <Telling value={tell}>
      <Told value={told}>{children}</Told>
    </Telling>
  );
}

/** 곁의 것을 못 읽었다고 그 자리에 적는다. 다시 읽거나 화면에서 없어지면 지운다. */
export function useTellLost(name: string, lost: Lost | undefined): void {
  const tell = useContext(Telling);
  if (!tell)
    throw new Error(`「${name}」을 못 읽었을 때 말할 자리가 없다. LostReads 안에서 읽는다.`);
  const from = useId();
  const now = useRef(lost);
  useEffect(() => {
    now.current = lost;
  });
  const isLost = lost !== undefined;
  useEffect(() => {
    if (!isLost) return;
    tell(from, { name, again: () => now.current?.again() });
    return () => tell(from);
  }, [tell, from, name, isLost]);
}

/** 곁에서 못 읽은 것들의 이름. 말없이 비워 두면 없는 것으로 읽힌다. */
export function LostNote() {
  const told = [...useContext(Told).values()];
  const names = new Set(told.map(({ name }) => name));
  return (
    <div role="status">
      {told.length > 0 ? (
        <div className="lost">
          <Text typography="caption" color="danger">
            불러오지 못한 것: {[...names].join(" · ")}
          </Text>
          <TextButton
            size="caption"
            color="neutral"
            underline
            onPress={() => {
              for (const { again } of told) again();
            }}
          >
            다시 불러오기
          </TextButton>
        </div>
      ) : null}
    </div>
  );
}

"use client";

import {
  type DataTag,
  hashKey,
  type QueryClient,
  type QueryKey,
  replaceEqualDeep,
  useMutation,
  useQueryClient,
} from "@tanstack/react-query";
import { useId, useRef } from "react";

/** 누른 값이 보이는 자리 하나: 읽어 둔 것과, 그것이 누른 값으로 바뀐 모습. */
export interface Shown {
  readonly key: QueryKey;
  readonly as: (read: unknown) => unknown;
}

/** `key` 로 읽어 둔 것을 `as` 가 바꾼 모습으로 보인다. 그 열쇠로 시작하는 것은 모두 바뀐다. 아직 안 읽은 것은 그대로다. */
export const shownIn = <Value, Key extends QueryKey>(
  key: Key,
  as: (read: Key extends DataTag<unknown, infer Tagged, unknown> ? Tagged : Value) => Value,
): Shown => ({ key, as: as as Shown["as"] });

/** 누름 하나의 머리. 같은 것을 단 물음은 몇 번을 보내도 서비스가 한 번만 한다. */
export type Once = Readonly<Record<"Idempotency-Key", string>>;

export interface How<Value, Answer> {
  /**
   * 서비스에 보낸다. 새로 만드는 물음(POST)에는 `once` 를 `headers` 로 단다: 답을 못 받아 같은 것을 다시 보내면 같은 `once` 가
   * 온다. 같은지는 `value` 로 가르니, 보내는 것은 모두 `value` 에 있어야 한다.
   */
  readonly send: (value: Value, once: Once) => Promise<Answer>;
  /**
   * 누른 값을 답보다 먼저 보이는 자리들. 거절되면 전의 것으로 돌아간다. 되돌릴 수 없는 일이나 읽어 둔 것을 바꾸지 않는 일은
   * `"after"`: 답이 올 때까지 누른 단추가 돌고(`busy`), 그동안 또 누른 것은 보내지 않는다.
   */
  readonly shows: "after" | ((value: Value) => readonly Shown[]);
  /** 한 뒤의 일. 기다릴 것을 주면 그것까지 `busy` 다. */
  readonly done?: (answer: Answer, value: Value) => unknown;
  readonly refused?: (error: unknown, value: Value) => unknown;
  /** 됐든 안 됐든 다시 읽을 것. `shows` 의 자리는 적지 않아도 다시 읽는다. */
  readonly reread?: () => unknown;
  /** 하고 나면 이 화면을 떠난다. 떠날 때까지 단추가 돌고 더 보내지 않는다. */
  readonly leaves?: boolean;
}

/** 이번 한 번만의 일. 그 사이 화면이 닫혔으면 하지 않는다. */
export interface Then<Answer> {
  readonly done?: (answer: Answer) => unknown;
  readonly refused?: (error: unknown) => unknown;
}

export interface Sending<Value, Answer> {
  readonly send: (value: Value, then?: Then<Answer>) => void;
  /** 보내는 동안. 단추의 `loading` 이다. */
  readonly busy: boolean;
  /** 보내고 있는 것. */
  readonly sent: Value | undefined;
  readonly answer: Answer | undefined;
  /** 마지막에 보낸 것이 안 된 까닭. 없으면 null. */
  readonly error: Error | null;
  /** 답과 까닭을 잊는다. 가던 것이 끝나도 `Then` 은 하지 않는다. */
  readonly forget: () => void;
}

/** 한 번 누른 것. */
interface Turn<Value> {
  readonly value: Value;
  readonly key: string;
  readonly shown: readonly Shown[];
}

type Before = readonly (readonly [QueryKey, unknown])[];

const isSame = (one: unknown, other: unknown) => replaceEqualDeep(one, other) === one;

/** 그 자리에 보이고 있는 것이 `turn` 말고 또 가고 있는가. 먼저 다시 읽으면 그것이 전의 모습으로 돌아가 보인다. */
const isShownToo = (client: QueryClient, { key }: Shown, turn: Turn<unknown>) =>
  client.isMutating({
    predicate: ({ state }) => {
      const other = state.variables as Partial<Turn<unknown>> | undefined;
      return other !== turn && !!other?.shown?.some((one) => hashKey(one.key) === hashKey(key));
    },
  }) > 0;

async function show(client: QueryClient, places: readonly Shown[]): Promise<Before> {
  await Promise.all(places.map(({ key }) => client.cancelQueries({ queryKey: key })));
  const before = places.flatMap(({ key }) => client.getQueriesData({ queryKey: key }));
  for (const { key, as } of places) {
    client.setQueriesData({ queryKey: key }, (now: unknown) => (now === undefined ? now : as(now)));
  }
  return before;
}

/** `change` 가 읽어 둔 것을 새로 적으면, 아직 가고 있는 `others` 를 그 위에 다시 보인다. */
function under<Done>(
  client: QueryClient,
  others: readonly Turn<unknown>[],
  change: () => Done,
): Done {
  const places = others.flatMap(({ shown }) => shown);
  const was = new Map(
    places
      .flatMap(({ key }) => client.getQueriesData({ queryKey: key }))
      .map(([key, read]) => [hashKey(key), read]),
  );
  const done = change();
  const written = new Set(
    [...was]
      .filter(([hash, read]) => client.getQueryCache().get(hash)?.state.data !== read)
      .map(([hash]) => hash),
  );
  for (const { key, as } of places) {
    const predicate = ({ queryHash }: { readonly queryHash: string }) => written.has(queryHash);
    client.setQueriesData({ queryKey: key, predicate }, (now: unknown) =>
      now === undefined ? now : as(now),
    );
  }
  return done;
}

/** 서비스에 보내는 일 하나. 누른 값을 보이고, 안 되면 되돌리고, 두 번 누른 것을 한 번으로 본다. */
export function useSend<Value = void, Answer = unknown>(
  how: How<Value, Answer>,
): Sending<Value, Answer> {
  const { shows } = how;
  const client = useQueryClient();
  const id = useId();
  // 둘째 누름은 화면이 다시 그려지기 전에 올 수 있어, 그려진 값(`isPending`)으로 가르지 않는다.
  const going = useRef<readonly Turn<Value>[]>([]);
  const lost = useRef<Turn<Value>>(undefined);
  const others = (turn: Turn<Value>) => going.current.filter((one) => one !== turn);
  const mutation = useMutation({
    // 바로 보이는 것은 누른 차례대로 하나씩 보낸다.
    scope: { id },
    // 답에는 연락처처럼 그 화면에서만 볼 것이 있어, 화면이 닫히면 남기지 않는다.
    gcTime: 0,
    mutationFn: ({ value, key }: Turn<Value>) => how.send(value, { "Idempotency-Key": key }),
    onMutate: ({ shown }) => (shown.length > 0 ? show(client, shown) : []),
    onSuccess: (answer, turn) => {
      lost.current = undefined;
      return under(client, others(turn), () => how.done?.(answer, turn.value));
    },
    onError: (error, turn, before) => {
      lost.current = turn;
      under(client, others(turn), () => {
        for (const [key, read] of before ?? []) client.setQueryData(key, read);
      });
      return how.refused?.(error, turn.value);
    },
    onSettled: (_answer, error, turn) => {
      if (error || !how.leaves) going.current = others(turn);
      const read = how.reread?.();
      if (shows === "after") return read;
      for (const one of turn.shown) {
        // 누른 것이 또 가고 있으면 그것이 끝난 뒤에 읽는다.
        if (!isShownToo(client, one, turn)) void client.invalidateQueries({ queryKey: one.key });
      }
      return undefined;
    },
  });
  return {
    send: (value, then) => {
      const last = going.current.at(-1);
      if (last && (shows === "after" || isSame(last.value, value))) return;
      const again = lost.current && isSame(lost.current.value, value) ? lost.current : undefined;
      const turn = {
        value,
        key: again?.key ?? crypto.randomUUID(),
        shown: shows === "after" ? [] : shows(value),
      };
      going.current = [...going.current, turn];
      mutation.mutate(turn, {
        onSuccess: (answer) => void then?.done?.(answer),
        onError: (error) => void then?.refused?.(error),
      });
    },
    busy: mutation.isPending || (!!how.leaves && mutation.isSuccess),
    sent: mutation.isPending ? mutation.variables.value : undefined,
    answer: mutation.data,
    error: mutation.error,
    forget: () => {
      going.current = [];
      mutation.reset();
    },
  };
}

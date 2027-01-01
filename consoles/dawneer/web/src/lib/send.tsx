/** @jsxImportSource @perfectory/ui */
import { Text } from "@perfectory/ui";
import { type How, type Once, type Sending, useSend as useSending } from "@perfectory/ui/send";
import { type ReactNode, useRef } from "react";

import { Told } from "../parts/Told";

/** What a failure means to staff. */
type Refusal = (error: Error) => string;

/** One thing sent to a service, and `line`: why it did not go through, in red under the button that sent it. */
export function useSend<Value = void, Answer = unknown>({
  refusal,
  ...how
}: How<Value, Answer> & { refusal: Refusal }): Sending<Value, Answer> & { line: ReactNode } {
  const sending = useSending(how);
  return {
    ...sending,
    line: sending.error && (
      <Text as="p" role="alert" typography="body-small" color="danger">
        <Told error={sending.error} why={refusal(sending.error)} />
      </Text>
    ),
  };
}

/** A write as a service's own document names it. */
type Call = (options: never) => Promise<{ data: unknown }>;
/** What it takes but the key: no screen writes that, and the part that sends it does. */
type Options<To extends Call> = Keyless<Parameters<To>[0]>;
type Keyless<Takes> = Omit<Takes, "headers"> & (Takes extends { headers: infer Said } ? Headed<Omit<Said, keyof Once | keyof Headers>> : unknown);
type Headed<Said> = keyof Said extends never ? unknown : { headers: Said };
/** What it answers; a refusal is thrown, never given. */
type Answer<To extends Call> = Exclude<Awaited<ReturnType<To>>["data"], undefined>;

/** All that goes to a service, so that the same thing asked again after no answer came is known and done once. */
interface Ask {
  call: (options: object) => Promise<{ data: unknown }>;
  options: { headers?: object };
}
const ask = <To extends Call>(call: To, options: Options<To>) => ({ call, options }) as unknown as Ask;
const asked = async ({ call, options }: Ask, once: Once) => (await call({ ...options, headers: { ...options.headers, ...once } })).data;

/** What follows an answer; `reread` follows a refusal too. All of it is waited for. */
interface After<Answer> {
  done?: (answer: Answer) => unknown;
  refused?: (error: Error) => unknown;
  reread?: () => unknown;
  /** Whether the answer leaves something to do: its dialog stays, and what is asked next is another write. */
  partly?: (answer: Answer) => boolean;
}

/** A write that a screen asks for, and what follows it. */
export interface Act {
  ask: Ask;
  after: After<never>;
}

/** The write `call` with what it takes, and what follows it. */
export const act = <To extends Call>(call: To, options: Options<To>, after: After<Answer<To>> = {}): Act => ({ ask: ask(call, options), after });

/** One write a screen always asks for in the same way, sent by what it takes. */
export const useAsk = <To extends Call>(call: To, refusal: Refusal, then: Pick<How<Options<To>, Answer<To>>, "done" | "refused" | "reread"> = {}) =>
  useSend<Options<To>, Answer<To>>({
    ...then,
    refusal,
    shows: "after",
    send: (options, once) => asked(ask(call, options), once) as Promise<Answer<To>>,
  });

/** Sends the acts of a screen, one at a time; `done` is the screen's own after the act's. */
export function useAct(refusal: Refusal) {
  const afters = useRef(new WeakMap<Ask, After<never>>());
  const { send, ...sending } = useSend<Ask>({
    refusal,
    shows: "after",
    send: asked,
    done: async (answer, one) => {
      const after = afters.current.get(one);
      await after?.done?.(answer as never);
      await after?.reread?.();
    },
    refused: async (error, one) => {
      const after = afters.current.get(one);
      await after?.refused?.(error as Error);
      await after?.reread?.();
    },
  });
  return {
    ...sending,
    act: (one: Act | undefined, done?: () => void) => {
      if (!one) return;
      afters.current.set(one.ask, one.after);
      send(one.ask, { done: (answer) => one.after.partly?.(answer as never) || done?.() });
    },
  };
}

"use client";

import { meOptions } from "@perfectory/platform/member/query";
import * as z from "zod/mini";
import { jsonOf, useKept } from "@/lib/kept";
import type { At } from "./flow";

/** 의뢰에 적던 것. 동의한 것은 들어 있지 않아요: 이어서 적어도 보내기 전에 다시 물어요. */
export interface DealDraft<Said, Id extends string> {
  readonly said: Said;
  readonly on: At<Id>;
  /** 할 말에 연락처가 있어 남기지 않았어요. */
  readonly dropped?: boolean;
  readonly at?: number;
}

/** 전화번호(대표번호까지)나 메일 주소. */
const CONTACT = /\S@\S|(?:^|\D)(?:(?:\+?82|0)(?:[\s.()-]*\d){8,10}|1[5-8]\d\d[\s.-]?\d{4})(?!\d)/;

/** 할 말에 연락처가 있으면 그 말은 브라우저에 남기지 않아요. */
const withoutContact = <Draft extends { readonly said: { readonly note: string } }>(
  draft: Draft,
): Draft =>
  CONTACT.test(draft.said.note)
    ? { ...draft, said: { ...draft.said, note: "" }, dropped: true }
    : draft;

/** 남은 글에서 `said` 와, 적던 물음이 어디인지를 읽어요. 물음은 `lacking` 을 넘지 않아요. */
export function readDeal<Said, Id extends string>(
  text: string | null,
  said: z.ZodMiniType<Said>,
  steps: readonly Id[],
  /** 아직 답하지 않은 첫 물음. */
  lacking: (said: Said) => Id | undefined,
): DealDraft<Said, Id> | null {
  const read = z
    .object({
      said,
      on: z.catch(z.object({ id: z.string(), fixing: z.boolean() }), { id: "", fixing: false }),
      dropped: z.catch(z.boolean(), false),
      at: z.catch(z.number(), 0),
    })
    .safeParse(jsonOf(text));
  if (!read.success) return null;
  const { on, dropped } = read.data;
  const lack = lacking(read.data.said);
  const asked = steps.find((step) => step === on.id);
  const beyond = asked === undefined || (lack && steps.indexOf(asked) > steps.indexOf(lack));
  if (lack && beyond) return { ...read.data, on: { id: lack, fixing: false } };
  if (asked) return { ...read.data, on: { id: asked, fixing: on.fixing } };
  // 남기지 않은 말은 보내기 전에 다시 물어요.
  const note = dropped ? steps.find((step) => step === "note") : undefined;
  return { ...read.data, on: { id: note ?? "check", fixing: false } };
}

/** 의뢰에 적던 것이 이 회원의 것으로 남아요. */
export function useDealDraft<Said extends { readonly note: string }, Id extends string>(
  name: string,
  how: {
    readonly read: (text: string | null) => DealDraft<Said, Id> | null;
    readonly start: () => DealDraft<Said, Id>;
    readonly lasts: boolean;
  },
) {
  const { value, setValue, forget } = useKept(name, { ...how, without: withoutContact });
  return {
    ...value,
    set: (to: (was: Said) => Partial<Said>) =>
      setValue((was) => ({ ...was, said: { ...was.said, ...to(was.said) } })),
    onAt: (on: At<Id>) => setValue((was) => ({ ...was, on, dropped: false })),
    forget,
  };
}

/** 누가 적는지. 적던 것은 회원마다 따로 남아요. */
export const memberQuery = meOptions();

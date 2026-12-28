"use client";

import type { Dispatch, SetStateAction } from "react";
import { z } from "zod";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import { jsonOf, keep, leftIn, useKept } from "@/lib/kept";
import { BLANK, firstLacking, STEPS, type Step, stepsOf } from "@/lib/listings/answers";
import {
  type Answers,
  CATEGORIES,
  DEAL_TYPES,
  type Place,
  SCOPES,
  VISIBILITIES,
} from "@/lib/listings/schema";

/** 적던 답: 새로 고치거나 다른 화면에 다녀와도 이 창에 남아요. */
export interface Draft {
  readonly answers: Answers;
  readonly step: Step;
  /** 적은 것을 고치러 온 물음인가: 고치면 다시 확인하는 자리로 가요. */
  readonly fixing: boolean;
  /** 마지막으로 보낸 것과 그 열쇠. 같은 것을 다시 보내면 매물이 둘이 되지 않아요. */
  readonly sent?: { readonly what: string; readonly key: string } | undefined;
  /** 서버가 칸을 거절해 화면을 새로 고쳤어요. */
  readonly renewed?: boolean;
  /** 올라가는 중인 사진의 수. 창이 닫히면 그 사진들은 남지 않아요. */
  readonly uploading?: number;
  /** 창을 닫아도 남는 것이면 마지막으로 적은 때. */
  readonly at?: number;
}

const spaces = z.array(z.looseObject({ pnu: z.string() }));
const amount = z.number().int().nonnegative().nullable().catch(null);
const place = z.object({
  pnu: z.string().regex(PNU_PATTERN),
  utilities: z.record(z.string(), z.unknown()).catch({}),
  spaces: spaces.nullable().catch(null),
  before: spaces.optional().catch(undefined),
  label: z.string().optional().catch(undefined),
});
const strings = z.array(z.string()).catch([]);

/** 남은 답을 칸마다 읽어요. 화면이 바뀌어 모양이 다른 칸은 버리고 맞는 칸은 살려요. */
export const keptAnswers = z
  .object({
    category: z.enum(CATEGORIES).nullable().catch(null),
    deal_type: z.enum(DEAL_TYPES).nullable().catch(null),
    places: z.array(place).catch([]),
    scope: z
      .enum([...SCOPES.sale, "unsaid"])
      .nullable()
      .catch(null),
    kept: strings,
    sale_price_krw: amount,
    deposit_krw: amount,
    monthly_rent_krw: amount,
    price_negotiable: z.boolean().catch(false),
    terms: z.record(z.string(), z.unknown()).catch({}),
    photos: z.array(z.object({ key: z.string(), src: z.string().catch("") })).catch([]),
    description: z.string().catch(""),
    visibility: z.enum(VISIBILITIES).catch(BLANK.visibility),
    advertises: z.enum(["office", "owner"]).nullable().catch(null),
  })
  .transform((answers): Answers => ({ ...answers, places: answers.places as readonly Place[] }));

const kept = z.object({
  answers: keptAnswers,
  step: z.enum(STEPS).catch("kind"),
  fixing: z.boolean().catch(false),
  sent: z.object({ what: z.string(), key: z.string() }).optional().catch(undefined),
  renewed: z.boolean().catch(false),
  uploading: z.number().catch(0),
  at: z.number().catch(0),
});

/** 남은 글을 답으로. 물음은 아직 답하지 않은 첫 물음을 넘지 않아요. */
export function readDraft(text: string | null): Draft | null {
  const read = kept.safeParse(jsonOf(text));
  if (!read.success) return null;
  const { answers } = read.data;
  const steps = stepsOf(answers);
  const lacking = firstLacking(answers);
  const at = steps.indexOf(read.data.step);
  const furthest = lacking ? steps.indexOf(lacking) : steps.length - 1;
  const step = steps[at < 0 ? furthest : Math.min(at, furthest)] ?? "kind";
  return { ...read.data, step };
}

/** 적다가 창을 닫은 답. 아무것도 답하지 않았으면 없어요. */
export const leftDraft = (name: string): Draft | null =>
  leftIn(name, (text) => {
    const draft = readDraft(text);
    return draft?.answers.category ? draft : null;
  });

/** 사진의 작은 그림이 많아 넘치면 그림 없이 남겨요: 올린 사진은 저장소에 있어요. */
const noPictures = (draft: Draft): Draft => ({
  ...draft,
  answers: { ...draft.answers, photos: draft.answers.photos.map(({ key }) => ({ key, src: "" })) },
});

/** `name` 으로 이 창에 남는 답. 처음이면 `start` 예요. `lasts` 면 창을 닫아도 남아요(`leftDraft`). */
export function useDraft(
  name: string,
  start: () => Draft,
  lasts = false,
): {
  readonly draft: Draft;
  readonly setDraft: Dispatch<SetStateAction<Draft>>;
  readonly forget: () => void;
  /** 적던 것을 두고 화면을 새로 고쳐요. */
  readonly renew: () => void;
} {
  const {
    value: draft,
    setValue: setDraft,
    forget,
  } = useKept(name, { read: readDraft, start, lasts, lighter: noPictures });
  return {
    draft,
    setDraft,
    forget,
    renew: () => {
      keep(name, { ...draft, renewed: true }, noPictures);
      window.location.reload();
    },
  };
}

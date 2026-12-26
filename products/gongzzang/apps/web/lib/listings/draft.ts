"use client";

import { type Dispatch, type SetStateAction, useEffect, useRef, useState } from "react";
import { z } from "zod";
import { PNU_PATTERN } from "@/lib/identity/patterns";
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
const kept = z.object({
  answers: z.object({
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
    photos: z.array(z.object({ key: z.string(), src: z.string().catch("") })).catch([]),
    description: z.string().catch(""),
    visibility: z.enum(VISIBILITIES).catch(BLANK.visibility),
  }),
  step: z.enum(STEPS).catch("kind"),
  fixing: z.boolean().catch(false),
  sent: z.object({ what: z.string(), key: z.string() }).optional().catch(undefined),
  renewed: z.boolean().catch(false),
  uploading: z.number().catch(0),
  at: z.number().catch(0),
});

/** 남은 글을 답으로. 물음은 아직 답하지 않은 첫 물음을 넘지 않아요. */
export function readDraft(text: string | null): Draft | null {
  let json: unknown;
  try {
    json = JSON.parse(text ?? "null");
  } catch {
    return null;
  }
  const read = kept.safeParse(json);
  if (!read.success) return null;
  const answers = {
    ...read.data.answers,
    places: read.data.answers.places as readonly Place[],
  };
  const steps = stepsOf(answers);
  const lacking = firstLacking(answers);
  const at = steps.indexOf(read.data.step);
  const furthest = lacking ? steps.indexOf(lacking) : steps.length - 1;
  const step = steps[at < 0 ? furthest : Math.min(at, furthest)] ?? "kind";
  return { ...read.data, answers, step };
}

/** 창을 닫은 뒤에 적던 답이 이 브라우저에 남는 동안. */
const LEFT_MS = 7 * 24 * 60 * 60 * 1000;

/** 적다가 창을 닫은 답. 오래됐거나 아무것도 답하지 않았으면 없어요. */
export function leftDraft(name: string): Draft | null {
  const draft = readDraft(localStorage.getItem(name));
  return draft?.answers.category && Date.now() - (draft.at ?? 0) < LEFT_MS ? draft : null;
}

function keep(name: string, draft: Draft, storage = sessionStorage): void {
  try {
    storage.setItem(name, JSON.stringify(draft));
  } catch {
    // 사진의 작은 그림이 많아 넘치면 그림 없이 남겨요: 올린 사진은 저장소에 있어요.
    const photos = draft.answers.photos.map(({ key }) => ({ key, src: "" }));
    try {
      const without = { ...draft, answers: { ...draft.answers, photos } };
      storage.setItem(name, JSON.stringify(without));
    } catch {
      storage.removeItem(name);
    }
  }
}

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
  const [draft, setDraft] = useState(() => readDraft(sessionStorage.getItem(name)) ?? start());
  // 보낸 뒤에 늦게 그려져도 다시 남기지 않아요: 다음 매물에 이 답이 나와요.
  const gone = useRef(false);
  useEffect(() => {
    if (gone.current) return;
    keep(name, draft);
    if (lasts) keep(name, { ...draft, at: Date.now() }, localStorage);
  }, [name, draft, lasts]);
  return {
    draft,
    setDraft,
    forget: () => {
      gone.current = true;
      sessionStorage.removeItem(name);
      localStorage.removeItem(name);
    },
    renew: () => {
      keep(name, { ...draft, renewed: true });
      window.location.reload();
    },
  };
}

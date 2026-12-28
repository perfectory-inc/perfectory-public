import type { ToMend } from "@perfectory/platform/listing";
import type { Step } from "@/lib/listings/answers";
import type { ListingState, MyListing } from "@/lib/listings/mutations";

/** 내 매물이 지금 어디에 있는지, 회원이 할 일의 차례로. */
export const STANDINGS = ["fix", "draft", "review", "shown", "paused", "down"] as const;
export type Standing = (typeof STANDINGS)[number];

/** 직원이 돌려보낸 뒤 아직 다시 보내지 않았는가. 고치는 동안에도 이유는 보여요. */
const isSentBack = ({ revision, rejection_reason }: ListingState) =>
  revision === "rejected" || (revision === "draft" && !!rejection_reason);

export function standingOf(state: ListingState): Standing {
  const { publication, revision, hidden } = state;
  if (isSentBack(state)) return "fix";
  if (publication === "published") return hidden ? "paused" : "shown";
  if (revision === "draft") return "draft";
  return revision === "in_review" ? "review" : "down";
}

/** 아직 내놓고 있는지 답을 기다려요. */
export const isAsked = ({ state }: Pick<MyListing, "state">): boolean =>
  state.asked_at !== null || state.hidden === "unanswered";

export const STANDING_COLORS = {
  fix: "danger",
  draft: "warning",
  review: "secondary",
  shown: "brand",
  paused: "tertiary",
  down: "tertiary",
} as const satisfies Record<Standing, string>;

/** 고친 것이 다음에 갈 곳: 중개 매물은 바로 올리고, 직거래는 직원이 확인해요. */
export const nextOf = ({ listing }: Pick<MyListing, "listing">): "publish" | "submit" =>
  listing.transaction_method === "brokerage" ? "publish" : "submit";

/** 심사하는 동안과 신고로 내린 뒤에는 고칠 수 없어요. */
export const canChange = ({ state }: Pick<MyListing, "state">): boolean =>
  state.can_edit && state.revision !== "in_review" && state.closed_reason !== "reported";

/** 지번이 없어진 땅이 있어, 지금 다시 골라야 해요. */
export const needsLand = (held: Pick<MyListing, "state" | "land_ended">): boolean =>
  !!held.land_ended && canChange(held);

/** 지금 다시 고를 수 없으면, 무엇을 기다리는지: 고칠 수 없는 사람에게는 담당자를, 심사하는 동안에는 심사를. */
export function landWaitOf({ state }: Pick<MyListing, "state">): "inCharge" | "review" | null {
  if (!state.can_edit) return "inCharge";
  return state.revision === "in_review" ? "review" : null;
}

/** 되돌리거나 내리는 일: 누르면 한 번 더 물어요. */
export type Taking = "close" | "withdraw" | "discard" | "revert";

/** 고친 것을 거두는 길: 검토를 멈추거나, 지우거나(`discard`), 보이는 내용은 두고 고친 것만 버려요(`revert`). */
export function undoOf({ publication, revision }: ListingState): Exclude<Taking, "close"> | null {
  if (revision === "none") return null;
  if (revision === "in_review") return "withdraw";
  return publication === "published" ? "revert" : "discard";
}

type Held = Pick<MyListing, "listing" | "state">;

const MENDS: Readonly<Record<Exclude<ToMend, "papers">, readonly Step[]>> = {
  address: ["address"],
  offered: ["scope", "part"],
  price: ["price"],
  photos: ["photo"],
  description: ["text"],
};

/** 직원이 고치라고 짚은 곳: 몇 곳인지, 어느 물음인지, 서류도인지. 다시 보내기 전까지 남아 있어요. */
export function mendsOf({ listing, state }: Held): {
  readonly count: number;
  readonly steps: readonly Step[];
  readonly papers: boolean;
} {
  const told = isSentBack(state) ? state.to_mend : [];
  return {
    count: told.length,
    steps: told.flatMap((each) =>
      each === "papers"
        ? []
        : // 토지는 무엇을 내놓는지 묻지 않아요. 땅의 넓이는 주소가 정해요.
          each === "offered" && listing.category === "land"
          ? MENDS.address
          : MENDS[each],
    ),
    papers: told.includes("papers"),
  };
}

/** 지금 가장 먼저 할 일. 직원이 확인하는 중이거나 신고로 내린 매물에는 없어요. */
export function mainOf(held: Held): "submitAgain" | "submit" | "publish" | "again" | "see" | null {
  const { publication, revision, closed_reason } = held.state;
  const direct = nextOf(held) === "submit";
  const at = standingOf(held.state);
  if (at === "fix") return direct ? "submitAgain" : "publish";
  if (revision === "draft") return direct ? "submit" : "publish";
  if (at === "down") return closed_reason === "reported" ? null : "again";
  return publication === "published" ? "see" : null;
}

/**
 * 되돌리거나 내리는 일: 큰 단추 옆의 것(`side`)과 아래 줄의 것들(`rows`). 보이는 매물에 고친 것이 따로 있으면 단추는
 * 고친 것의 일이고, 보이는 것의 일은 아래의 줄이에요.
 */
export function othersOf({ state }: Held): {
  readonly side: Taking | null;
  readonly rows: readonly ("see" | Taking)[];
} {
  const out = state.publication === "published";
  const undo = undoOf(state);
  if (out && state.revision === "in_review") return { side: "close", rows: ["withdraw"] };
  return { side: undo ?? (out ? "close" : null), rows: out && undo ? ["see", "close"] : [] };
}

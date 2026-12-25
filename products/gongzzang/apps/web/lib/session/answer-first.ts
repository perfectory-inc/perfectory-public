import type { Route } from "next";
import { redirect } from "next/navigation";
import { firstToAnswer, type Membership, readMembership } from "@/lib/data/membership";
import { memberClient } from "@/lib/platform/server";
import { ROUTES } from "@/lib/routes";
import { sanitizeReturnTo } from "@/lib/url";

/**
 * 먼저 답할 것을 묻는 화면(`here`)이 맞는지 봐요. 아니면 답할 화면으로, 답할 것이 없으면 하던 곳(`returnTo`, 없으면
 * 지도)으로 보내요. 로그인하지 않았으면 로그인으로 가요.
 */
export async function answerFirst(
  here: string,
  returnTo: string | undefined,
): Promise<{ readonly membership: Membership; readonly next: string }> {
  const next = returnTo ? sanitizeReturnTo(returnTo) : ROUTES.listings.index;
  const client = await memberClient();
  if (!client) redirect(ROUTES.login as Route);
  const membership = await readMembership(client);
  const first = firstToAnswer(membership);
  if (first !== here) redirect((first ? toAnswer(first, next) : next) as Route);
  return { membership, next };
}

/** 답하고 나면 `next` 로 돌아오는 주소. */
export const toAnswer = (first: string, next: string): string =>
  `${first}?${new URLSearchParams({ returnTo: next })}`;

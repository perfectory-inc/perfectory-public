import { createServerApi } from "@/lib/api";
import type { SessionData } from "@/lib/session/store";
import { type Membership, parseMembership } from "./membership";

/** 서버 화면에서 읽는 `GET /me/membership`: 회원인지, 답할 약관이 남았는지. */
export async function fetchServerMembership(session: SessionData): Promise<Membership> {
  const json = await createServerApi(`Bearer ${session.access_token}`)
    .get("me/membership")
    .json<unknown>();
  return parseMembership(json);
}

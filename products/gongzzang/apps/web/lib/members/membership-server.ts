import { createMemberApi } from "@/lib/session/member-api";
import type { Member } from "@/lib/session/members";
import { type Membership, parseMembership } from "./membership";

/** 서버 화면에서 읽는 `GET /me/membership`: 회원인지, 답할 약관이 남았는지. */
export async function fetchServerMembership(member: Member): Promise<Membership> {
  const json = await createMemberApi(member).get("me/membership").json<unknown>();
  return parseMembership(json);
}

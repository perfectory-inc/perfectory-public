import { me } from "@perfectory/platform/member";
import type { Route } from "next";
import { redirect } from "next/navigation";
import { firstToAnswer, readMembership } from "@/lib/data/membership";
import { memberClient } from "@/lib/platform/server";
import { ROUTES } from "@/lib/routes";
import { toAnswer } from "@/lib/session/answer-first";
import { Invited, InviteOut } from "@/screens/gate/invite";

/** `/invite/{code}` — 사무소 초대 링크. 로그인·가입·본인인증 뒤 그 사무소에 바로 들어가요(대표가 받는 단계 없음). */
export default async function InvitePage({
  params,
}: {
  params: Promise<{ code: string }>;
}): Promise<React.ReactElement> {
  const { code } = await params;
  const client = await memberClient();
  if (!client) return <InviteOut code={code} />;
  const [membership, { data: mine }] = await Promise.all([
    readMembership(client),
    // 아직 회원이 아니면 읽을 것이 없어요: 아래에서 가입부터 해요.
    me({ client }).catch(() => ({ data: null })),
  ]);
  const first = firstToAnswer(membership);
  if (first) redirect(toAnswer(first, ROUTES.invite(code)) as Route);
  return <Invited code={code} name={mine?.contact?.name ?? ""} />;
}

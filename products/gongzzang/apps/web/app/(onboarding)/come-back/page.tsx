import { formatDay } from "@/lib/data/business";
import { ROUTES } from "@/lib/routes";
import { answerFirst } from "@/lib/session/answer-first";
import { NotReady } from "@/screens/gate/not-ready";
import { LogOut } from "@/screens/gate/pieces";
import { ComeBack } from "@/screens/gate/verify-once";

/** `/come-back` — 탈퇴한 회원이 지난 정보를 지우기 전에 본인인증하고 돌아와요. 아니면 갈 곳으로 보내요. */
export default async function ComeBackPage({
  searchParams,
}: {
  searchParams: Promise<{ returnTo?: string }>;
}): Promise<React.ReactElement> {
  const { returnTo } = await searchParams;
  const { membership, next } = await answerFirst(ROUTES.comeBack, returnTo);
  const until = membership.may_return_until;
  if (until && !membership.terms.identity_ready) {
    return (
      <>
        <NotReady until={formatDay(until)} />
        <LogOut />
      </>
    );
  }
  return <ComeBack until={until ? formatDay(until) : null} next={next} />;
}

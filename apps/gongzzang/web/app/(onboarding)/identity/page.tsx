import { returnDaysOf } from "@/lib/data/membership";
import { ROUTES } from "@/lib/routes";
import { answerFirst } from "@/lib/session/answer-first";
import { Leave } from "@/screens/gate/leave";
import { NotReady } from "@/screens/gate/not-ready";
import { LogOut } from "@/screens/gate/pieces";
import { VerifyOnce } from "@/screens/gate/verify-once";

/** `/identity` — 본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)이 한 번 본인인증해요. 아니면 갈 곳으로 보내요. */
export default async function IdentityPage({
  searchParams,
}: {
  searchParams: Promise<{ returnTo?: string }>;
}): Promise<React.ReactElement> {
  const { returnTo } = await searchParams;
  const { membership, next } = await answerFirst(ROUTES.identity, returnTo);
  const days = returnDaysOf(membership);
  if (membership.terms.identity_ready) return <VerifyOnce days={days} next={next} />;
  return (
    <>
      <NotReady />
      <LogOut />
      <Leave days={days} />
    </>
  );
}

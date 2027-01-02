import { ROUTES } from "@/lib/routes";
import { answerFirst } from "@/lib/session/answer-first";
import { SignUp } from "@/screens/gate/sign-up";

/** `/sign-up` — 로그인했지만 아직 회원이 아니면 가입의 약관에 동의하고 가입해요. 아니면 갈 곳으로 보내요. */
export default async function SignUpPage({
  searchParams,
}: {
  searchParams: Promise<{ returnTo?: string }>;
}): Promise<React.ReactElement> {
  const { returnTo } = await searchParams;
  const { membership, next } = await answerFirst(ROUTES.signUp, returnTo);
  return <SignUp terms={membership.terms} next={next} />;
}

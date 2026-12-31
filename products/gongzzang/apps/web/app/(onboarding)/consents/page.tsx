import { returnDaysOf } from "@/lib/data/membership";
import { ROUTES } from "@/lib/routes";
import { answerFirst } from "@/lib/session/answer-first";
import { Renew } from "@/screens/gate/renew";

/** `/consents` — 가입의 필수 약관이 중대하게 바뀌었을 때 다시 물어요. 지금의 답을 보고 바꾸는 곳은 `/me/terms` 예요. */
export default async function ConsentsPage({
  searchParams,
}: {
  searchParams: Promise<{ returnTo?: string }>;
}): Promise<React.ReactElement> {
  const { returnTo } = await searchParams;
  const { membership, next } = await answerFirst(ROUTES.consents, returnTo ?? ROUTES.me.terms);
  return (
    <Renew
      terms={membership.terms}
      days={returnDaysOf(membership)}
      next={returnTo ? next : ROUTES.listings.index}
    />
  );
}

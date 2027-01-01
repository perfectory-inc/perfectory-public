import { membershipTerms } from "@/lib/session/membership-terms";
import { sanitizeReturnTo } from "@/lib/url";
import { AccountScreen } from "@/screens/gate/account";

/** 가입: 약관에 동의하고 본인인증한 뒤 로그인할 이메일과 비밀번호를 정해요. */
export default async function JoinPage({
  searchParams,
}: {
  searchParams: Promise<{ returnTo?: string }>;
}): Promise<React.ReactElement> {
  const { returnTo } = await searchParams;
  return (
    <AccountScreen joining terms={await membershipTerms()} returnTo={sanitizeReturnTo(returnTo)} />
  );
}

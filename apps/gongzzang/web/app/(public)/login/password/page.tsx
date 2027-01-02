import { membershipTerms } from "@/lib/session/membership-terms";
import { sanitizeReturnTo } from "@/lib/url";
import { AccountScreen } from "@/screens/gate/account";

/** 아이디나 비밀번호를 잊은 회원이 본인인증으로 이메일을 찾고 비밀번호를 새로 정해요. 로그인한 회원이 바꾸는 곳도 여기예요. */
export default async function PasswordPage({
  searchParams,
}: {
  searchParams: Promise<{ returnTo?: string }>;
}): Promise<React.ReactElement> {
  const { returnTo } = await searchParams;
  return (
    <AccountScreen
      joining={false}
      terms={await membershipTerms()}
      returnTo={sanitizeReturnTo(returnTo)}
    />
  );
}

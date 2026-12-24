import { AccountPage } from "@/components/members/account-page";

/** 아이디나 비밀번호를 잊은 회원이 본인인증으로 이메일을 찾고 비밀번호를 새로 정해요. 로그인한 회원이 바꾸는 곳도 여기예요. */
export default function PasswordPage(): React.ReactElement {
  return <AccountPage joining={false} />;
}

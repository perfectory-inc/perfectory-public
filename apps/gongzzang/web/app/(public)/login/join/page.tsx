import { AccountPage } from "@/components/members/account-page";

/** 가입: 약관에 동의하고 본인인증한 뒤 로그인할 이메일과 비밀번호를 정해요. */
export default function JoinPage(): React.ReactElement {
  return <AccountPage joining />;
}

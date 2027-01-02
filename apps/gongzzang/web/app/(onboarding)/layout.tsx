import { GateFrame } from "@/screens/gate/gate-frame";

export const dynamic = "force-dynamic";

/** 앱의 메뉴 없이 혼자 서는 화면: 가입, 약관, 본인인증, 초대. 로그인 확인은 화면마다 해요. */
export default function OnboardingLayout({ children }: { children: React.ReactNode }) {
  return <GateFrame>{children}</GateFrame>;
}

import { GateFrame } from "@/screens/gate/gate-frame";

/** 로그인하지 않아도 읽는 글: 약관, 처리방침, 회사 정보, 자료 출처. */
export default function LegalLayout({ children }: { children: React.ReactNode }) {
  return <GateFrame reading>{children}</GateFrame>;
}

import { GateFrame } from "@/screens/gate/gate-frame";

/** 로그인하지 않아도 열리고 메뉴 없이 혼자 서는 화면: 로그인, 막힌 곳. */
export default function PublicLayout({ children }: { children: React.ReactNode }) {
  return <GateFrame>{children}</GateFrame>;
}

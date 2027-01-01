import { Mine } from "@/screens/me/mine";

/** 내 정보와 그 옆의 판. 옆의 판은 이 아래의 주소예요. */
export default function MineLayout({ children }: { children: React.ReactNode }) {
  return <Mine>{children}</Mine>;
}

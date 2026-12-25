import { Leads } from "@/screens/leads/leads";

/** 사무소가 받은 매수 의뢰와 그 옆의 하나. */
export default function LeadsLayout({ children }: { children: React.ReactNode }) {
  return <Leads>{children}</Leads>;
}

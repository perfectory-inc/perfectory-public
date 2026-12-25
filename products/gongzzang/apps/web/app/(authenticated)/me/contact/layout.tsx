import { Contact } from "@/screens/talks/contact";

/** 연락과 그 옆의 대화 하나나 의뢰 하나. */
export default function ContactLayout({ children }: { children: React.ReactNode }) {
  return <Contact>{children}</Contact>;
}

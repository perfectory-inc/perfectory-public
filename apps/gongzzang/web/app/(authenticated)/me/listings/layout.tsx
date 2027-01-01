import { MyListings } from "@/screens/sell/my-listings";

/** 내 매물과 그 옆의 매물 하나. */
export default function MyListingsLayout({ children }: { children: React.ReactNode }) {
  return <MyListings>{children}</MyListings>;
}

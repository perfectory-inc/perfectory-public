"use client";

import { useSelectedLayoutSegments } from "next/navigation";
import { InquiriesPage } from "../../../screens/InquiryPages";

/** The list stays as it was while one of it is opened and closed, so the screen is here and its addresses are empty. */
export default function Layout() {
  const [opened = null] = useSelectedLayoutSegments();
  return <InquiriesPage inquiryId={opened} />;
}

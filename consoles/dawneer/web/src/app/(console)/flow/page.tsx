import { redirect } from "next/navigation";
import { flowHref } from "../../../lib/routes";

export default function Page() {
  redirect(flowHref("status"));
}

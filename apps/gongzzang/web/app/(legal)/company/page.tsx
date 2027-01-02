import { Company } from "@/screens/legal/company";
import { titled } from "../title";

export const generateMetadata = () => titled("company");

export default function CompanyPage() {
  return <Company />;
}

import { readTerms } from "@/lib/session/membership-terms";
import { Terms } from "@/screens/legal/terms";
import { titled } from "../title";

export const generateMetadata = () => titled("terms");

export default async function TermsPage({
  searchParams,
}: {
  searchParams: Promise<{ of?: string }>;
}) {
  const { of } = await searchParams;
  return <Terms name="terms" {...(await readTerms("terms_of_service", of))} />;
}

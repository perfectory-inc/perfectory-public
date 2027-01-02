import { readTerms } from "@/lib/session/membership-terms";
import { Terms } from "@/screens/legal/terms";
import { titled } from "../title";

export const generateMetadata = () => titled("privacy");

export default async function PrivacyPage({
  searchParams,
}: {
  searchParams: Promise<{ of?: string }>;
}) {
  const { of } = await searchParams;
  return <Terms name="privacy" {...(await readTerms("privacy_policy", of))} />;
}

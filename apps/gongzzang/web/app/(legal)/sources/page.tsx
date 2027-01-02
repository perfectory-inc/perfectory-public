import { Sources } from "@/screens/legal/sources";
import { titled } from "../title";

export const generateMetadata = () => titled("sources");

export default function SourcesPage() {
  return <Sources />;
}

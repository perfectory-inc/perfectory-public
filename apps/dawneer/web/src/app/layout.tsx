import "@perfectory/ui/styles.css";
import type { Metadata } from "next";
import type { ReactNode } from "react";
import { Providers } from "../parts/Providers";

export const metadata: Metadata = { title: "더니어", robots: { index: false } };
// Every page is made for its request: its scripts carry that request's nonce (src/proxy.ts).
export const dynamic = "force-dynamic";

export default function RootLayout({ children }: { children: ReactNode }) {
  return (
    <html lang="ko">
      <body>
        <Providers>{children}</Providers>
      </body>
    </html>
  );
}

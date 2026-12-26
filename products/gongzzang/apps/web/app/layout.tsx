import type { Metadata, Viewport } from "next";
import { connection } from "next/server";
import { NextIntlClientProvider } from "next-intl";
import { getLocale, getMessages, getTranslations } from "next-intl/server";
import "./globals.css";
import { preconnectDataOrigins } from "@/lib/browser-data-origins";
import { env } from "@/lib/env";
import { KnownWords } from "@/lib/i18n/known-words";
import { InquiryAddress } from "@/lib/inquiry";
import { QueryProvider } from "@/lib/query";
import { siteOrigin } from "@/lib/site-origin";
import { Providers } from "@/screens/frame/providers";

// Pretendard Variable v1.3.9 — OFL 1.1 (https://github.com/orioncactus/pretendard)
// dynamic-subset CSS 는 unicode-range 단위로 92개 woff2 를 분리 → 브라우저가 실제
// 렌더된 글자에 해당하는 subset 만 자동 다운로드 (한국어 페이지 보통 150-300 KB).
// 4 weight 통째 self-host (3 MB+) → variable axis 1 file × subset = 95% 절감.

export async function generateMetadata(): Promise<Metadata> {
  // Per request, as the page: the build has no real origin for the shared picture's address.
  await connection();
  const t = await getTranslations();
  const shown = { title: t("meta.title"), description: t("meta.description") };
  return {
    ...shown,
    metadataBase: new URL(siteOrigin()),
    openGraph: { ...shown, type: "website", siteName: t("common.brandName"), locale: "ko_KR" },
  };
}

// 휴대폰은 화면 밖으로 잠깐이라도 나간 것이 있으면 화면 전체를 넓혔다가 되돌려서, 메뉴를 열 때 읽던 자리가 튀어요.
export const viewport: Viewport = { width: "device-width", initialScale: 1, minimumScale: 1 };

export default async function RootLayout({ children }: { children: React.ReactNode }) {
  // Per request: the data origins are run-time settings, never ones a build bakes into a page.
  await connection();
  const locale = await getLocale();
  const messages = await getMessages();

  return (
    <html lang={locale} data-release={env.WEB_RELEASE}>
      <head>
        {/* The data is fetched with CORS and no credentials, which uses the anonymous connection
            pool: a hint without crossOrigin would open a connection the fetch cannot reuse. */}
        {preconnectDataOrigins().map((origin) => (
          <link key={origin} rel="preconnect" href={origin} crossOrigin="anonymous" />
        ))}
        <link rel="stylesheet" href="/fonts/pretendardvariable-dynamic-subset.css" />
      </head>
      <body>
        <NextIntlClientProvider messages={messages}>
          <KnownWords>
            <InquiryAddress value={env.INQUIRY_ADDRESS}>
              <QueryProvider>
                <Providers>{children}</Providers>
              </QueryProvider>
            </InquiryAddress>
          </KnownWords>
        </NextIntlClientProvider>
      </body>
    </html>
  );
}

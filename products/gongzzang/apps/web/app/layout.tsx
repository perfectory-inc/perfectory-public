import type { Metadata, Viewport } from "next";
import { connection } from "next/server";
import { NextIntlClientProvider } from "next-intl";
import { getLocale, getMessages, getTranslations } from "next-intl/server";
import "./globals.css";
import "../fonts/fonts.css";
import { preconnectDataOrigins } from "@/lib/browser-data-origins";
import { env } from "@/lib/env";
import { KnownWords } from "@/lib/i18n/known-words";
import { InquiryAddress } from "@/lib/inquiry";
import { QueryProvider } from "@/lib/query";
import { siteOrigin } from "@/lib/site-origin";
import { Providers } from "@/screens/frame/providers";

const FIRST_FONT = String(new URL("../fonts/first.woff2", import.meta.url));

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
        {/* 모든 화면이 쓰는 조각이에요. 미리 안 부르면 CSS 를 다 읽은 뒤에야 받기 시작해요. */}
        <link rel="preload" as="font" type="font/woff2" crossOrigin="anonymous" href={FIRST_FONT} />
        {/* The data is fetched with CORS and no credentials, which uses the anonymous connection
            pool: a hint without crossOrigin would open a connection the fetch cannot reuse. */}
        {preconnectDataOrigins().map((origin) => (
          <link key={origin} rel="preconnect" href={origin} crossOrigin="anonymous" />
        ))}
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

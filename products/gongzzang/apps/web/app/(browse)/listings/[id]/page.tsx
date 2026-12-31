import type { Metadata, ResolvingMetadata } from "next";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";
import { LISTING_ID_PATTERN } from "@/lib/identity/patterns";
import { lineOf, sizesOf } from "@/lib/listings/said";
import { listingOf } from "@/lib/panel/first-read";
import { ROUTES } from "@/lib/routes";

interface PageProps {
  params: Promise<{ id: string }>;
}

/** 매물 번호가 아닌 주소는 지도로 가요. 없는 화면이라고 하면 이 묶음의 지도와 함께 그려져요. */
async function idOf(params: PageProps["params"]): Promise<string> {
  const { id } = await params;
  return LISTING_ID_PATTERN.test(id) ? id : redirect(ROUTES.listings.index);
}

/** 매물은 검색에 올리지 않아요. 정식 주소에는 사이트에 거는 noindex(`next.config.ts`)가 없어요. */
const UNLISTED: Metadata = { robots: { index: false } };

/** 어느 매물인지는 그 매물을 볼 수 있는 사람에게만 말해요. 내렸거나 볼 수 없는 매물의 주소는 사이트의 이름 그대로예요. */
export async function generateMetadata(
  { params }: PageProps,
  parent: ResolvingMetadata,
): Promise<Metadata> {
  const id = await idOf(params);
  const view = await listingOf(id).catch(() => null);
  if (!view) return UNLISTED;
  const meta = await getTranslations("meta");
  const shown = {
    title: meta("of", { what: lineOf(await getTranslations("listings"), view) }),
    description:
      sizesOf(await getTranslations("find.card"), view, false).join(" · ") || meta("description"),
  };
  const url = ROUTES.listings.detail(id);
  const { openGraph } = await parent;
  return {
    ...UNLISTED,
    ...shown,
    alternates: { canonical: url },
    openGraph: { ...openGraph, ...shown, url },
  };
}

/** 매물의 제 주소. 지도 위에 그 매물의 판이 열려 있어요: 둘 다 레이아웃이 그려요. */
export default async function ListingPage({ params }: PageProps) {
  await idOf(params);
  return null;
}

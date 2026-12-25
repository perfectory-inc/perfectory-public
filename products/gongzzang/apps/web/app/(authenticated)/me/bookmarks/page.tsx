import { Panel, PanelSection } from "@perfectory/ui";
import { getTranslations } from "next-intl/server";
import { BookmarkList } from "@/components/earlier-screens";
import { Slot } from "@/parts/board";
import { MapBoard } from "@/screens/frame/map-board";

/** `/me/bookmarks` — 관심 매물. 카드를 누르면 지도에서 누른 것과 같은 판이 같은 `?p=` 에 열려요. */
export default async function BookmarksPage(): Promise<React.ReactElement> {
  const t = await getTranslations("bookmark.page");
  return (
    <MapBoard>
      <Slot>
        <Panel title={t("title")}>
          <PanelSection>
            <BookmarkList />
          </PanelSection>
        </Panel>
      </Slot>
    </MapBoard>
  );
}

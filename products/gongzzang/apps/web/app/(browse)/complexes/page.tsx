import { Panel } from "@perfectory/ui";
import { getTranslations } from "next-intl/server";
import { ComplexList } from "@/components/earlier-screens";
import { Slot } from "@/parts/board";
import { MapBoard } from "@/screens/frame/map-board";

/** `/complexes` — 산업단지 목록. 줄을 누르면 지도에서 누른 것과 같은 판이 같은 `?p=` 에 열려요. */
export default async function ComplexesPage(): Promise<React.ReactElement> {
  const t = await getTranslations("complexes.page");
  return (
    <MapBoard>
      <Slot>
        <Panel title={t("title")}>
          <ComplexList />
        </Panel>
      </Slot>
    </MapBoard>
  );
}

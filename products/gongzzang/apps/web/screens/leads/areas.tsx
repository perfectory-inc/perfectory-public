/** @jsxImportSource @perfectory/ui */
"use client";

import type { ActivityAreas, Membership } from "@perfectory/platform/member";
import {
  IconButton,
  List,
  ListRow,
  Panel,
  PanelSection,
  Stack,
  Text,
  TextField,
  toast,
} from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { notDone } from "@/lib/api/not-done";
import { useAside } from "@/lib/aside";
import { activityAreasQuery, useSetAreas } from "@/lib/data/leads";
import { areasQuery, isNamed } from "@/lib/data/regions";
import { ROUTES } from "@/lib/routes";
import { ReadPanel } from "../frame/read-panel";
import { useOffice } from "../me/use-business";
import { useWayOut } from "../me/way-out";
import { Named } from "../sell/named";
import { useAreaLabel, useAreaLabels } from "./labels";

/** 한 번에 보이는 지역의 수. */
const FOUND = 8;

/** `/me/leads/areas`: 의뢰를 받을 지역. 더하고 빼면 바로 저장돼요. */
export function Areas(): React.ReactElement {
  const title = useTranslations("leads")("areas");
  const way = useWayOut(undefined, ROUTES.me.leads);
  return (
    <ReadPanel title={title} way={way} read={useOffice()}>
      {(office) => <Saved office={office} title={title} way={way} />}
    </ReadPanel>
  );
}

interface Around {
  readonly office: Membership;
  readonly title: string;
  readonly way: ReturnType<typeof useWayOut>;
}

function Saved(around: Around) {
  const { office, title, way } = around;
  const read = useRead(activityAreasQuery(office.organization.organization_id));
  return (
    <ReadPanel title={title} way={way} read={read}>
      {(now) => <Change now={now} {...around} />}
    </ReadPanel>
  );
}

function Change({
  now: { areas: saved, version },
  office: { organization, can },
  title,
  way,
}: Around & { readonly now: ActivityAreas }) {
  const t = useTranslations("leads.area");
  const acts = can.includes("offer");
  const set = useSetAreas(organization.organization_id);
  // 누른 대로 바로 보여요. 저장하지 못하면 저장된 것으로 돌아가요.
  const areas = set.isPending ? set.variables.areas : saved;
  const labelOf = useAreaLabel();
  const on = useAreaLabels(areas)(areas);
  const [text, setText] = useState("");
  const all = useAside(useRead(areasQuery), "areas");
  const asked = text.trim();
  const found =
    asked && all
      ? [...all.wide, ...all.narrow]
          .filter((area) => !areas.includes(area.code) && isNamed(area, asked))
          .slice(0, FOUND)
      : [];
  const save = (to: string[], said: string) => {
    if (set.isPending) return;
    set.mutate(
      { areas: to, version },
      {
        onSuccess: () => toast(said),
        onError: (error) => toast(notDone(error, t("failed")), { done: false }),
      },
    );
  };
  return (
    <Panel title={title} {...way}>
      <PanelSection look="question" title={t("ask")} description={t("what")}>
        {acts && (
          <TextField
            size="l"
            label={t("add")}
            help={t(asked && all && found.length === 0 ? "none" : "help")}
            value={text}
            onChange={setText}
          />
        )}
        {found.length > 0 && (
          <List>
            {found.map((area) => {
              const name = labelOf(area);
              return (
                <ListRow
                  key={area.code}
                  icon="plus"
                  title={name}
                  onPress={() => {
                    save([...areas, area.code], t("added", { name }));
                    if (!set.isPending) setText("");
                  }}
                />
              );
            })}
          </List>
        )}
        <Named name={t("now", { count: areas.length })}>
          <Stack gap="8">
            {on.map(({ code, label }) => (
              <Stack key={code} row between align="center">
                <Text typography="body">{label}</Text>
                {acts && areas.length > 1 && (
                  <IconButton
                    icon="close"
                    size="s"
                    label={t("drop", { name: label })}
                    onPress={() =>
                      save(
                        areas.filter((each) => each !== code),
                        t("dropped", { name: label }),
                      )
                    }
                  />
                )}
              </Stack>
            ))}
          </Stack>
        </Named>
        {(!acts || areas.length === 1) && (
          <Text as="p" typography="caption" color="tertiary">
            {t(acts ? "last" : "assistant")}
          </Text>
        )}
      </PanelSection>
    </Panel>
  );
}

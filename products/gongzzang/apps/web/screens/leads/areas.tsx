/** @jsxImportSource @perfectory/ui */
"use client";

import type { ActivityAreas } from "@perfectory/platform/member";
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
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { activityAreasQuery, useSetAreas } from "@/lib/data/leads";
import { areasQuery, isNamed } from "@/lib/data/regions";
import leadsWords from "@/lib/i18n/messages/leads.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { useOffice } from "../me/use-business";
import { useWayOut } from "../me/way-out";
import { Named } from "../sell/named";
import { useAreaLabel, useAreaLabels } from "./labels";
import { useActs } from "./lead";

const useTranslations = translationsFrom(leadsWords);

/** 한 번에 보이는 지역의 수. */
const FOUND = 8;

/** `/me/leads/areas`: 의뢰를 받을 지역. 더하고 빼면 바로 저장돼요. */
export function Areas(): React.ReactElement {
  const t = useTranslations("leads");
  const way = useWayOut(undefined, ROUTES.me.leads);
  const office = useOffice()?.organization_id;
  const read = useQuery(activityAreasQuery(office));
  if (!read.data) return <WaitingPanel title={t("areas")} way={way} read={waitOn(read)} />;
  return <Change now={read.data} office={office} way={way} />;
}

function Change({
  now: { areas, version },
  office,
  way,
}: {
  readonly now: ActivityAreas;
  readonly office: string | undefined;
  readonly way: ReturnType<typeof useWayOut>;
}) {
  const t = useTranslations("leads.area");
  const title = useTranslations("leads")("areas");
  const acts = useActs(office);
  const set = useSetAreas(office);
  const labelOf = useAreaLabel();
  const on = useAreaLabels(areas)(areas);
  const [text, setText] = useState("");
  const all = useQuery(areasQuery).data;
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
        onError: () => toast(t("failed"), { done: false }),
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
                    setText("");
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

/** @jsxImportSource @perfectory/ui */
"use client";

import type { Notification } from "@perfectory/platform/member";
import { notificationsOptions } from "@perfectory/platform/member/query";
import {
  List,
  ListRow,
  Panel,
  type PanelCard,
  Result,
  Stack,
  Text,
  TextButton,
  toast,
} from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { notDone } from "@/lib/api/not-done";
import { useReadNotifications } from "@/lib/data/notifications";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { MapBoard } from "../frame/map-board";
import { lostCard } from "../frame/read-panel";
import { useWayOut } from "../me/way-out";
import { placeOf, useSaid } from "./said";
import { groupOf, useWhen } from "./when";

/** 회원 서비스가 한 번에 주는 가장 많은 수. */
const MOST = 200;
const GROUPS = ["today", "week", "before"] as const;

/** `/me/notifications`: 알림. 누르면 읽은 것이 되고, 할 일이 있는 자리로 가요. */
export function NotificationsScreen(): React.ReactElement {
  return (
    <MapBoard>
      <Slot>
        <NotificationsPanel />
      </Slot>
    </MapBoard>
  );
}

function NotificationsPanel() {
  const t = useTranslations("notifications");
  const wayOut = useWayOut(undefined, ROUTES.listings.index);
  const news = useRead(notificationsOptions({ query: { limit: MOST } }));
  const read = useReadNotifications();
  const readAll = () =>
    read.mutate(null, {
      onError: (error) => toast(notDone(error, t("readFailed")), { done: false }),
    });
  const now = Date.now();
  const { fresh, ...cards } = news.match<{
    fresh: boolean;
    loading?: boolean;
    items: PanelCard[];
  }>({
    waiting: () => ({ fresh: false, loading: true, items: [] }),
    lost: (lost) => ({ fresh: false, items: [lostCard(lost)] }),
    read: (all) => ({
      fresh: all.some(({ read_at }) => read_at === null),
      items:
        all.length === 0
          ? [{ id: "none", children: <Result title={t("none")} description={t("noneWhat")} /> }]
          : GROUPS.flatMap((group) => {
              const of = all.filter(({ created_at }) => groupOf(created_at, now) === group);
              const title = t(`group.${group}`);
              return of.length === 0
                ? []
                : [{ id: group, children: <Group title={title} of={of} now={now} /> }];
            }),
    }),
  });
  return (
    <Panel
      title={t("title")}
      {...wayOut}
      actions={
        fresh && (
          <TextButton size="body-small" color="neutral" onPress={readAll}>
            {t("readAll")}
          </TextButton>
        )
      }
      cards={{ title: t("lastYear"), ...cards }}
    />
  );
}

function Group({
  title,
  of,
  now,
}: {
  readonly title: string;
  readonly of: readonly Notification[];
  readonly now: number;
}) {
  const router = useRouter();
  const saidOf = useSaid();
  const whenOf = useWhen();
  // 못 적었으면 다음에 또 새 소식으로 보일 뿐이에요.
  const read = useReadNotifications();
  return (
    <Stack gap="4">
      <Text as="h3" typography="caption" color="tertiary" strong>
        {title}
      </Text>
      <List>
        {of.map((one) => {
          const fresh = one.read_at === null;
          const place = placeOf(one);
          const press = () => {
            if (fresh) read.mutate(one.notification_id);
            if (place) router.push(place as Route);
          };
          const { note, ...said } = saidOf(one);
          return (
            <ListRow
              key={one.notification_id}
              {...said}
              {...(note && { note })}
              fresh={fresh}
              side={whenOf(one.created_at, now)}
              {...((fresh || place) && { onPress: press })}
            />
          );
        })}
      </List>
    </Stack>
  );
}

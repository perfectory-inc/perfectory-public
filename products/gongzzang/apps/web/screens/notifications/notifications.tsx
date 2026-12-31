/** @jsxImportSource @perfectory/ui */
"use client";

import {
  type Notification,
  readAllNotifications,
  readNotification,
} from "@perfectory/platform/member";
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
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { notificationsRead } from "@/lib/data/notifications";
import notificationsWords from "@/lib/i18n/messages/notifications.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { Failed } from "../find/listing-list";
import { MapBoard } from "../frame/map-board";
import { useWayOut } from "../me/way-out";
import { placeOf, useSaid } from "./said";
import { groupOf, useWhen } from "./when";

const useTranslations = translationsFrom(notificationsWords);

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
  const queryClient = useQueryClient();
  const wayOut = useWayOut(undefined, ROUTES.listings.index);
  const news = useQuery(notificationsOptions({ query: { limit: MOST } }));
  const readAll = useMutation({
    mutationFn: () => readAllNotifications(),
    onSuccess: () => notificationsRead(queryClient),
    onError: () => toast(t("readFailed"), { done: false }),
  });
  const all = news.data ?? [];
  const now = Date.now();
  const items: PanelCard[] = news.isLoadingError
    ? [{ id: "failed", children: <Failed of={news.error} again={() => void news.refetch()} /> }]
    : all.length === 0
      ? [{ id: "none", children: <Result title={t("none")} description={t("noneWhat")} /> }]
      : GROUPS.flatMap((group) => {
          const of = all.filter(({ created_at }) => groupOf(created_at, now) === group);
          return of.length === 0
            ? []
            : [{ id: group, children: <Group title={t(`group.${group}`)} of={of} now={now} /> }];
        });
  return (
    <Panel
      title={t("title")}
      {...wayOut}
      actions={
        all.some(({ read_at }) => read_at === null) && (
          <TextButton size="body-small" color="neutral" onPress={() => readAll.mutate()}>
            {t("readAll")}
          </TextButton>
        )
      }
      cards={{ title: t("lastYear"), loading: news.isPending, items }}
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
  const queryClient = useQueryClient();
  const saidOf = useSaid();
  const whenOf = useWhen();
  // 못 적었으면 다음에 또 새 소식으로 보일 뿐이에요.
  const read = useMutation({
    mutationFn: (notification_id: string) => readNotification({ path: { notification_id } }),
    onSuccess: () => notificationsRead(queryClient),
  });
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

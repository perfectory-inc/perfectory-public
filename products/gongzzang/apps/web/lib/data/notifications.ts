import {
  type Notification,
  readAllNotifications,
  readNotification,
  type UnreadNotifications,
} from "@perfectory/platform/member";
import {
  notificationsQueryKey,
  unreadNotificationsOptions,
  unreadNotificationsQueryKey,
} from "@perfectory/platform/member/query";
import { shownIn } from "@perfectory/ui/send";
import type { QueryClient } from "@tanstack/react-query";
import { type Telling, useSend } from "@/lib/send";

/** 종의 숫자: 1분마다, 그리고 이 창으로 돌아올 때 다시 물어요. */
export const unreadOptions = () => ({
  ...unreadNotificationsOptions(),
  refetchInterval: 60_000,
  refetchOnWindowFocus: true,
  retry: 0,
});

/** 알림을 읽은 뒤: 목록과 숫자를 다시 읽어요. */
export async function notificationsRead(queryClient: QueryClient): Promise<void> {
  await Promise.all(
    [notificationsQueryKey(), unreadNotificationsQueryKey()].map((queryKey) =>
      queryClient.invalidateQueries({ queryKey }),
    ),
  );
}

/** 알림 하나(번호), 또는 모두(`null`)를 읽은 것으로. */
export function useReadNotifications(telling: Telling) {
  const list = notificationsQueryKey();
  const unread = unreadNotificationsQueryKey();
  return useSend({
    send: async (id: string | null, headers) => {
      await (id === null
        ? readAllNotifications({ headers })
        : readNotification({ path: { notification_id: id }, headers }));
    },
    shows: (id) => [
      shownIn(list, (now: Notification[]) =>
        now.map((one) =>
          one.read_at === null && (id === null || one.notification_id === id)
            ? { ...one, read_at: new Date().toISOString() }
            : one,
        ),
      ),
      shownIn(unread, (now: UnreadNotifications) =>
        id === null
          ? { ...now, count: 0, deal_leads: 0 }
          : { ...now, count: Math.max(0, now.count - 1) },
      ),
    ],
    ...telling,
  });
}

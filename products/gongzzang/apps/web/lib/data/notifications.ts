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
import { type QueryClient, useMutation, useQueryClient } from "@tanstack/react-query";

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

/** 알림 하나(번호), 또는 모두(`null`)를 읽은 것으로. 답을 기다리지 않고 바뀌고, 거절되면 돌아와요. */
export function useReadNotifications() {
  const queryClient = useQueryClient();
  const list = notificationsQueryKey();
  const unread = unreadNotificationsQueryKey();
  return useMutation({
    mutationFn: async (id: string | null) => {
      await (id === null
        ? readAllNotifications()
        : readNotification({ path: { notification_id: id } }));
    },
    onMutate: async (id) => {
      await Promise.all([list, unread].map((queryKey) => queryClient.cancelQueries({ queryKey })));
      const before = [list, unread].flatMap((queryKey) => queryClient.getQueriesData({ queryKey }));
      const read_at = new Date().toISOString();
      queryClient.setQueriesData<Notification[]>({ queryKey: list }, (now) =>
        now?.map((one) =>
          one.read_at === null && (id === null || one.notification_id === id)
            ? { ...one, read_at }
            : one,
        ),
      );
      queryClient.setQueryData<UnreadNotifications>(
        unread,
        (now) =>
          now &&
          (id === null
            ? { ...now, count: 0, deal_leads: 0 }
            : { ...now, count: Math.max(0, now.count - 1) }),
      );
      return before;
    },
    onError: (_error, _id, before) => {
      for (const [queryKey, data] of before ?? []) queryClient.setQueryData(queryKey, data);
    },
    onSettled: () => notificationsRead(queryClient),
  });
}

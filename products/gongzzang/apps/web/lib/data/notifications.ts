import {
  notificationsQueryKey,
  unreadNotificationsOptions,
  unreadNotificationsQueryKey,
} from "@perfectory/platform/member/query";
import type { QueryClient } from "@tanstack/react-query";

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

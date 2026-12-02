# ADR 0638: 공짱 매물 북마크 알림은 받는 사람·매물·북마크한 사람마다 한 번만 남고, 미읽음 읽기는 상한을 가진다

- Status: Accepted
- Date: 2026-12-03

## Context

보안 감사 run-1 확정 5.3(`gongzzang-api/bookmarks/listing-bookmarked-notification-per-save-unbounded-recipient-inbox`).

- `POST /listings/{id}/bookmark` 는 멱등 upsert 인데, 남의 매물이면 저장할 때마다 소유자에게 새
  `listing_bookmarked` 알림을 넣었다. 새 북마크인지도, 같은 알림이 이미 있는지도 보지 않았다.
- 그래서 로그인한 사용자 하나가 요청을 되풀이해 남의 알림함을 채울 수 있었다(BFF 경유 분당 약 60, API 직접 120).
  알림 목록은 최신 100개뿐이라 앞선 알림이 밀려나고, 배지 수와 미읽음 목록은 미읽음 전부를 읽었다(`fetch_all`, LIMIT 없음).
- 북마크를 지웠다 다시 만들면 "새 북마크" 판정만으로는 다시 알림이 간다. 막는 규칙이 DB 에 있어야 동시 저장과
  지웠다 만들기까지 한 곳에서 닫힌다.
- 공짱 API·DB 는 오늘 어디에도 배포돼 있지 않다(W123 확인: gongzzang-api 는 어디서도 돌지 않는다). 아래 마이그레이션의
  중복 삭제가 지울 운영 행은 없다.

## Decision

1. **새 북마크에만 알린다.** `BookmarkRepository::save_listing_bookmark` 는 `ListingBookmarkSaved::{Created, NoteUpdated}` 를
   돌려준다(`insert ... on conflict do update ... returning (xmax = 0)`). 라우트는 `Created` 일 때만 소유자에게 알린다.
2. **DB 가 한 번을 강제한다.** 부분 유일 인덱스 `notification_listing_bookmarked_once_idx`
   `(user_id, payload->>'listing_id', payload->>'bookmarker_id') where kind = 'listing_bookmarked'`.
   `NotificationRepository::insert` 는 `on conflict do nothing` 이고, 걸리면 알림·감사·outbox 어느 것도 쓰지 않고 `Ok(())`.
   `bookmarker_id` 가 없는 행은 NULL 이라 서로 부딪치지 않는다(다른 종류·옛 형식 행에는 영향 없음).
3. **이미 있는 중복은 가장 이른 행 하나만 남긴다.** 인덱스를 만들려면 필요하고, 나머지 행은 같은 매물·같은 사람이라
   가장 이른 행이 담지 않은 것을 담지 않는다. 데이터 append-only 원칙의 예외인데, 대상은 공짱 알림(보존 365일 뒤 삭제하는
   운영 표)이고 오늘 이 DB 는 배포된 곳이 없어 지워지는 운영 행이 없다. 배포된 DB 가 생긴 뒤의 같은 정리는 이 ADR 이 아니라
   새 결정이다.
4. **미읽음 읽기는 언제나 상한을 가진다.** `find_unread_by_user(user, limit)` 는 목록의 `limit`(최대 200)을 따른다.
   배지는 `count_unread_by_user(user, cap)` 로 행을 싣지 않고 부분 인덱스에서 최대 `UNREAD_COUNT_CAP`(1000)까지만 센다 —
   `count` 가 1000 이면 "1000 이상"이다(배지는 99 를 넘으면 "99+").
5. 가드: `products/gongzzang/tests/migrations/test_v001_full.sh` 가 인덱스(유일·`kind` 부분)를 확인하고, 통합 시험
   `listing_bookmarked_is_stored_once_per_listing_and_bookmarker`·`unread_reads_stop_at_their_bound` 와
   `upsert_listing_bookmark_updates_note`(Created → NoteUpdated)가 규칙을 실 Postgres 에서 본다. 막는 사고: 한 계정의 요청
   반복이 다른 사용자의 알림함을 묻는 것(감사 5.3).

## 기각한 대안

- **라우트에서 "이미 알렸나"를 먼저 읽기**: 읽고 쓰는 사이에 동시 저장이 끼면 두 번 간다. 유일 인덱스는 경쟁 없이 닫힌다.
- **사용자별 알림 상한·오래된 알림 자르기**: 피해자의 알림을 지우는 쪽으로 막는 것이라 공격이 그대로 성공한다(밀어내기).
- **배지에 정확한 `count(*)`**: 행을 싣지 않아도 미읽음 전체를 훑는다. 화면은 99 까지만 보이므로 상한이 정확도를 잃지 않는다.

## Consequences

- 북마크를 지웠다 다시 만들어도 소유자는 다시 알림을 받지 않는다(같은 사람·같은 매물). 제품이 "다시 북마크했다"를 알리고
  싶어지면 새 결정이 필요하다.
- `count` 의 뜻이 "1000 에서 멈추는 수"가 된다. 정확한 큰 수가 필요한 화면은 따로 정한다.
- 남은 일(감사 권고 중 이 ADR 밖): `/me/notifications` 커서 페이지·종류 필터, 365일 보존 작업, `(user_id, created_at)` 전체
  인덱스.

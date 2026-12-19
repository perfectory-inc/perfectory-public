-- 공짱은 사람을 따로 두지 않아요: 사람은 플랫폼 회원 서비스의 member_id(uuid)로만 가리키고,
-- 찜과 알림도 회원 서비스가 맡아요. 그래서 공짱의 회원·외부 계정·찜·알림 표를 지우고,
-- 사람을 가리키던 열은 FK 없는 uuid 가 돼요.
-- 출시 전이라 사람이 붙은 운영 행은 비우고 다시 시작해요 (옛 char(30) 회원 id 는 새 id 로 옮길 수 없어요).
-- 사람이 없어도 남는 행(감사 기록, 추천 노출, 시스템 경보)은 남기고 사람 칸만 비워요.

truncate listing, admin_action, business_verification_queue, analysis_report, search_history cascade;

drop table bookmark_listing, bookmark_external, notification, external_account;
drop table "user" cascade;

alter table listing alter column owner_id type uuid using null;
alter table admin_action alter column admin_id type uuid using null;
alter table business_verification_queue
    alter column user_id type uuid using null,
    alter column reviewer_id type uuid using null;
alter table business_verification_status_history
    alter column user_id type uuid using null,
    alter column reviewer_id type uuid using null;
alter table listing_review_queue alter column reviewer_id type uuid using null;
alter table analysis_report alter column user_id type uuid using null;
alter table search_history alter column user_id type uuid using null;
alter table featured_content alter column purchased_by type uuid using null;
alter table system_alert alter column acknowledged_by type uuid using null;
alter table audit_log alter column actor_id type uuid using null;

-- handler_id 는 이력 트리거의 조건에 쓰여서, 트리거를 내렸다가 같은 정의로 다시 올려요.
drop trigger trg_listing_report_status_history_update on listing_report;
alter table listing_report
    alter column reporter_id type uuid using null,
    alter column handler_id type uuid using null;
alter table listing_report_status_history alter column handler_id type uuid using null;
create trigger trg_listing_report_status_history_update
    after update of status, handler_id, handler_note on listing_report
    for each row
    when (old.status is distinct from new.status
          or old.handler_id is distinct from new.handler_id
          or old.handler_note is distinct from new.handler_note)
    execute function record_listing_report_status_history();

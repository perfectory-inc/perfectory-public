-- 매물 신고(분쟁 기록)는 처리가 끝난 날부터 보존 계약(privacy-retention.contract.json, stores 에 gongzzang.listing_report 가
-- 있는 종류 dispute_record)의 날수가 지나면 그 상태 이력과 같이 지워요. 처리 중인 신고(open, investigating)는 지우지 않아요.
-- 끝난 날은 resolved_at, 없으면 상태 이력에서 끝난 상태(confirmed, dismissed)가 처음 나온 시각이에요.
-- 날수는 audit_log 와 같이 배포의 grants 단계가 migrator 로 listing_report_keep_days() 에 심어요(gongzzang-grants-aws.sql).
-- API 는 날수를 넘기지 않고 listing_reports_past_retention() 만 불러요. 날수가 없으면(로컬·시험) 아무것도 지우지 않아요.

create function listing_report_keep_days() returns integer
language sql
stable
as $$ select null::integer $$;

-- 이력은 덧붙이기만 해요. 이 보존 정리가 트랜잭션 안에서 켠 표시가 있을 때만 지우기를 받아요(앱 역할은 이력을 읽기만 해요).
create or replace function reject_listing_report_status_history_mutation()
returns trigger
language plpgsql
as $$
begin
    if tg_op = 'DELETE' and current_setting('gongzzang.listing_report_retention', true) = 'on' then
        return old;
    end if;
    raise exception 'listing_report_status_history is append-only: % not allowed', tg_op
        using errcode = '45000';
end $$;

create function listing_reports_past_retention() returns integer
language plpgsql
security definer
set search_path = public
as $$
declare
    keep_days integer := listing_report_keep_days();
    past char(30)[];
begin
    if keep_days is null then
        return 0;
    end if;
    if keep_days < 1 then
        raise exception 'listing_report keep days must be positive, got %', keep_days;
    end if;
    select coalesce(array_agg(r.id), '{}') into past
    from listing_report r
    where r.status in ('confirmed', 'dismissed')
      and coalesce(r.resolved_at,
                   (select min(h.changed_at) from listing_report_status_history h
                    where h.report_id = r.id and h.status in ('confirmed', 'dismissed')))
          < now() - make_interval(days => keep_days);
    perform set_config('gongzzang.listing_report_retention', 'on', true);
    delete from listing_report_status_history where report_id = any(past);
    perform set_config('gongzzang.listing_report_retention', 'off', true);
    delete from listing_report where id = any(past);
    return cardinality(past);
end $$;

revoke all on function listing_report_keep_days(), listing_reports_past_retention() from public;
grant execute on function listing_reports_past_retention() to gongzzang_app_writer;

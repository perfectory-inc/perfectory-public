-- audit_log 은 접속 기록(IP, user agent)이라 사람 단위로 지우지 않고, 보존 기간이 지난 달을 통째로 버려요. 기간은 플랫폼의
-- 보존 계약(privacy-retention.contract.json, stores 에 gongzzang.audit_log 가 있는 종류)이고 API 가 audit_log_keep_months 로
-- 넘겨요. 행 삭제는 불변 트리거가 막으므로 월마다 파티션을 두고 지난 파티션을 DROP 해요(DROP 은 행 트리거를 부르지 않아요).
-- pg_partman 이 하는 일이지만 CI·로컬의 postgis 이미지에 없어서, Postgres 의 선언적 파티션과 함수 둘로 해요.

alter table audit_log rename to audit_log_unpartitioned;
alter index audit_log_pkey rename to audit_log_unpartitioned_pkey;
alter index audit_log_created_brin_idx rename to audit_log_unpartitioned_created_brin_idx;
alter index audit_log_resource_idx rename to audit_log_unpartitioned_resource_idx;
alter index audit_log_actor_idx rename to audit_log_unpartitioned_actor_idx;

create table audit_log (like audit_log_unpartitioned including defaults including constraints)
    partition by range (created_at);
alter table audit_log add primary key (id, created_at);
create index audit_log_created_brin_idx on audit_log using brin(created_at);
create index audit_log_resource_idx on audit_log(resource_kind, resource_id, created_at desc);
create index audit_log_actor_idx on audit_log(actor_id, created_at desc) where actor_id is not null;

-- 한 달(UTC)의 파티션 audit_log_YYYYMM. 있으면 그대로.
create function audit_log_month(month date) returns void
language plpgsql
security definer
set search_path = public
set timezone = 'UTC'
as $$
begin
    execute format(
        'create table if not exists %I partition of audit_log for values from (%L) to (%L)',
        'audit_log_' || to_char(month, 'YYYYMM'),
        date_trunc('month', month::timestamptz),
        date_trunc('month', month::timestamptz) + interval '1 month'
    );
end $$;

-- 이번 달과 다음 두 달의 파티션을 두고, keep_days 가 주어지면 끝이 그보다 오래된 달을 버려요. 버린 달 수를 돌려줘요.
create function audit_log_keep_months(keep_days integer) returns integer
language plpgsql
security definer
set search_path = public
set timezone = 'UTC'
as $$
declare
    part record;
    dropped integer := 0;
begin
    for i in 0..2 loop
        perform audit_log_month((date_trunc('month', now()) + make_interval(months => i))::date);
    end loop;
    if keep_days is null then
        return 0;
    end if;
    -- 접속 기록은 1년 이상 보관해요(개인정보의 안전성 확보조치 기준 제8조): API 를 쥔 쪽도 그보다 짧게 지우지 못해요.
    if keep_days < 365 then
        raise exception 'audit_log is kept at least 365 days, got %', keep_days;
    end if;
    for part in
        select c.relname
        from pg_inherits i
        join pg_class c on c.oid = i.inhrelid
        where i.inhparent = 'audit_log'::regclass
          and c.relname ~ '^audit_log_[0-9]{6}$'
          and to_timestamp(right(c.relname, 6), 'YYYYMM') + interval '1 month'
              <= now() - make_interval(days => keep_days)
    loop
        execute format('drop table %I', part.relname);
        dropped := dropped + 1;
    end loop;
    return dropped;
end $$;

revoke all on function audit_log_month(date), audit_log_keep_months(integer) from public;
grant execute on function audit_log_keep_months(integer) to gongzzang_app_writer;

-- 있던 행의 달들과 이번 달부터 세 달의 파티션을 두고 행을 옮겨요.
select audit_log_month(month::date)
from (select distinct date_trunc('month', created_at at time zone 'UTC') as month from audit_log_unpartitioned) months;
select audit_log_keep_months(null);
insert into audit_log select * from audit_log_unpartitioned;
drop table audit_log_unpartitioned;

-- 불변: 어떤 역할도 행을 고치거나 지우지 못해요(20261016160000). 파티션에도 복제돼요.
create trigger trg_audit_no_update
    before update on audit_log
    for each row
    execute function reject_audit_mutation();
create trigger trg_audit_no_delete
    before delete on audit_log
    for each row
    execute function reject_audit_mutation();

grant select, insert on audit_log to gongzzang_app_writer;
grant select on audit_log to gongzzang_app_reader, gongzzang_audit_archiver;

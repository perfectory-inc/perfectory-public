-- audit_log 를 얼마나 두는지는 보존 계약(privacy-retention.contract.json) 그 줄 하나에서 와요. 배포의 grants 단계가
-- migrator 로 audit_log_keep_days() 를 계약의 날수를 돌려주게 다시 만들어요(gongzzang-grants-aws.sql). API 는 날수를
-- 넘기지 않고 audit_log_keep_months() 만 불러요: 앱 역할은 기간을 줄여 최근 기록을 지울 수 없어요. 날수가 없으면
-- (로컬·시험) 아무 달도 지우지 않아요.
drop function audit_log_keep_months(integer);

create function audit_log_keep_days() returns integer
language sql
stable
as $$ select null::integer $$;

create function audit_log_keep_months() returns integer
language plpgsql
security definer
set search_path = public
set timezone = 'UTC'
as $$
declare
    keep_days integer := audit_log_keep_days();
    part record;
    dropped integer := 0;
begin
    for i in 0..2 loop
        perform audit_log_month((date_trunc('month', now()) + make_interval(months => i))::date);
    end loop;
    if keep_days is null then
        return 0;
    end if;
    if keep_days < 1 then
        raise exception 'audit_log keep days must be positive, got %', keep_days;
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

revoke all on function audit_log_keep_days(), audit_log_keep_months() from public;
grant execute on function audit_log_keep_months() to gongzzang_app_writer;

-- 웹 세션, 거부한 접근 토큰(jti), 갱신 잠금, 요청 한도 창을 Valkey 대신 이 DB 에 둬요(사장 결정 8, 2026-12-19:
-- 공짱은 플랫폼 RDS 안의 자기 DB 하나만 쓰고 Valkey 는 없어요). 모두 만료 시각을 들고, 만료된 행은 읽을 때
-- 없는 것으로 보고 gongzzang-api 의 청소가 지워요.

create table web_session (
    sid text primary key,
    data jsonb not null,
    expires_at timestamptz not null
);
create index web_session_expires_at on web_session (expires_at);

create table denied_token (
    jti text primary key,
    expires_at timestamptz not null
);
create index denied_token_expires_at on denied_token (expires_at);

create table single_flight_lock (
    key text primary key,
    token text not null,
    expires_at timestamptz not null
);
create index single_flight_lock_expires_at on single_flight_lock (expires_at);

-- 고정 창 하나에 들어온 요청 수: 이번 창과 지난 창 둘로 미끄러지는 창을 어림한다(한 줄은 두 창 동안 산다).
create table rate_limit_window (
    key text not null,
    window_start timestamptz not null,
    hits integer not null,
    expires_at timestamptz not null,
    primary key (key, window_start)
);
create index rate_limit_window_expires_at on rate_limit_window (expires_at);

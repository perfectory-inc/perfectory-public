-- After the web's tables (gongzzang.tf, the migrate task's last step), as the migrator, their owner: the web reads and
-- writes them alone. Idempotent.
GRANT USAGE ON SCHEMA public TO gongzzang_web;
GRANT SELECT, INSERT, UPDATE, DELETE ON web_session, single_flight_lock, rate_limit_window TO gongzzang_web;

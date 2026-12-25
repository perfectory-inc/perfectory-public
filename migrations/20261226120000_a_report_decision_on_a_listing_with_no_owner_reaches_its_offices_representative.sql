-- A listing whose owner left stays its office's, owner empty (owner 2026-12-02, notification brief 11.8): a report's
-- decision on it tells the office's 대표 instead, or with none its longest-standing 소속 공인중개사, never an 중개보조원.
-- The decision event carries the report's office, and the member service's inbox keeps it.
ALTER TABLE member.listing_report_event ADD COLUMN brokerage_id uuid;

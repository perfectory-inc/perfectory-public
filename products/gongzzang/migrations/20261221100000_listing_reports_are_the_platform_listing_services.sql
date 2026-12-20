-- 매물 신고는 플랫폼 매물 서비스가 받고 결정한다(listing.listing_report·listing_report_decision, 계약 x-listing.report).
-- 공짱의 옛 신고 표와 상태 이력, 보관 함수는 쓰는 곳이 없어 지운다. 출시 전이라 옮길 신고가 없다.
drop function listing_reports_past_retention();
drop function listing_report_keep_days();
drop table listing_report_status_history;
drop table listing_report;
drop function reject_listing_report_status_history_mutation();
drop function record_listing_report_status_history();

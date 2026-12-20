-- 신고는 매물을 플랫폼 매물 서비스의 매물 id(uuid)로 가리켜요. 옛 공짱 매물 id(lst_…)는 플랫폼 id 로 옮길 수 없어서,
-- 출시 전이라 옛 id 를 가리키던 신고는 이력째 버려요.
truncate listing_report cascade;
alter table listing_report alter column listing_id type uuid using listing_id::uuid;

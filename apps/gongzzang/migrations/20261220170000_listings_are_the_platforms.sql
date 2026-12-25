-- 매물은 플랫폼 매물 서비스의 것이에요. 공짱 웹은 그 경로로 매물을 쓰고 읽고, 사진도 거기 올려요. 그래서 공짱의 옛
-- 매물 표(매물, 사진, 사진 내용주소 대응, 상태·가격 이력, 조회 기록)를 지워요. 출시 전이라 행도 같이 버려요.
--
-- 매물 신고는 남아요(처리 방식은 따로 정해요). 신고가 가리키던 옛 매물 표가 없어지니 그 외래키만 빠지고, 신고는 매물을
-- id 로만 기억해요. 추천 콘텐츠가 매물을 가리킬 때는 플랫폼 매물 id(UUID)예요. 옛 id 로 가리키던 행은 같이 버려요.

alter table listing_report drop constraint listing_report_listing_id_fkey;

drop table listing_status_price_history, listing_view_event, listing_photo_content_address, listing_photo, listing;

drop function record_listing_status_price_history(), reject_listing_status_price_history_update(),
    reject_listing_view_event_update(), reject_listing_photo_content_address_mutation();

delete from featured_content where target_kind = 'listing';
alter table featured_content
    add constraint featured_content_listing_target_is_platform_listing_id
    check (target_kind <> 'listing' or target_id::uuid is not null);

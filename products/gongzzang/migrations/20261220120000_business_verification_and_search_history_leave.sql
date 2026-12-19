-- 사업자 인증 대기열·이력과 검색 기록을 지워요. 사업자번호·서류 키·처리 메모·검색어를 사람 id 와 함께 남기던 옛 공짱의
-- 표인데, 서비스도 웹도 쓰지 않아요(중개사 확인은 플랫폼 회원 서비스의 사무소 들기가 해요). 출시 전이라 행도 같이 버려요.

drop table business_verification_status_history, business_verification_queue, search_history;

drop function record_business_verification_status_history(), reject_business_verification_status_history_update();

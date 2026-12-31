-- What a member reads before they ask is one version: the fee, the brokerage, and now the words that say when the fee is
-- paid and who sees their contact. They were on the screens alone, so a request kept the number of a version whose words no
-- one could read again. The default is the words of the next version: other words are a new default and a new version, and
-- the versions before keep theirs. `{fee}` is the version's fee, `{count}` how many offices were told.
ALTER TABLE member.deal_notice
    ADD COLUMN words jsonb NOT NULL CHECK (jsonb_typeof(words) = 'object') DEFAULT '{
  "buy": {
    "fee": "거래가 되면 매매가의 {fee}%를 내요",
    "what": "의뢰하는 것은 무료예요. 거래가 안 되면 내지 않아요.",
    "points": [
      {"code": "only_introduced", "text": "저희가 소개한 공장을 살 때만 내요"},
      {"code": "known_before", "text": "이미 보고 있던 공장은 소개한 것으로 치지 않아요"},
      {"code": "direct_is_free", "text": "직거래 매물에 직접 연락하면 수수료가 없어요"}
    ],
    "line": "의뢰는 무료예요. 거래가 되면 매매가의 {fee}%를 내요.",
    "seen_by": [
      {"code": "staff", "text": "담당자와 관리자만 이름과 연락처를 봐요", "note": null},
      {"code": "offices_may_be_asked", "text": "맞는 공장이 없으면 지역 중개사에게 물어볼 수 있어요", "note": "이름과 연락처는 빼고 조건만 보내요"}
    ]
  },
  "sell": {
    "fee": "거래가 되면 매매가의 {fee}%를 내요",
    "what": "의뢰하는 것은 무료예요. 거래가 안 되면 내지 않아요.",
    "points": [
      {"code": "others_too", "text": "다른 중개사에게도 함께 맡길 수 있어요"}
    ],
    "line": "의뢰는 무료예요. 거래가 되면 매매가의 {fee}%를 내요.",
    "seen_by": [
      {"code": "staff", "text": "담당자와 관리자만 이름과 연락처를 봐요", "note": null}
    ]
  },
  "one": {
    "fee": "거래가 되면 매매가의 {fee}%를 내요",
    "what": "사는 분만 내요. 파는 분은 내지 않아요.",
    "points": [
      {"code": "no_deal_no_fee", "text": "거래가 안 되면 내지 않아요"},
      {"code": "direct_is_free", "text": "올린 분에게 직접 연락하면 수수료가 없어요"}
    ],
    "line": "거래가 되면 사는 분만 매매가의 {fee}%를 내요.",
    "seen_by": [
      {"code": "staff", "text": "담당자와 관리자만 이름과 연락처를 봐요", "note": null}
    ]
  },
  "direct_fee": "수수료 없음",
  "entrust_fee": "사는 분만 매매가의 {fee}%",
  "sell_fee": "거래가 되면 매매가의 {fee}%",
  "offices_told": {"code": "offices_told", "text": "조건만 중개사무소 {count}곳에 보냈어요", "note": "이름과 연락처는 뺐어요"}
}';

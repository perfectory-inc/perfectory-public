---
status: current
owner: gongzzang-제품
doc_type: runbook
last_reviewed: 2026-11-11
---

# 임시 웹 미리보기 (읽기 전용)

결정: 루트 [ADR-0249](../../../../docs/adr/0249-a-temporary-read-only-web-preview-lives-in-one-free-worker.md).
Cloudflare 무료 플랜의 Worker `gongzzang-web-preview` 하나가 서울 CloudFront 앞문(`web_preview` 문) 뒤에서 공짱 지도 페이지를
로그인 없이 보여 준다. 전달 경로 전체는 [전달 계층](../../../../docs/architecture/edge-delivery.md).
데이터는 공개 엣지(타일·필지·건물·호 가격·지도 편집)에서 온다. 매물 목록·마커·로그인은 없다.

## 올리기

```sh
npx wrangler login        # 한 번, 실행하는 사람의 Cloudflare 계정
products/gongzzang/scripts/web-preview/deploy.sh             # origin/main 을 올린다
products/gongzzang/scripts/web-preview/deploy.sh <git-ref>   # 다른 커밋
```

필요한 것: git, docker, node(npx), curl. 네이버 지도 client id 는 이
체크아웃의 `apps/web/.env.local` 에서 읽는다(없으면 `NAVER_MAPS_CLIENT_ID` 를 준다). 스크립트는 다음을 한다.

1. 방문 주소는 서울 앞문(루트 [ADR-0461](../../../../docs/adr/0461-korean-visitors-enter-through-a-cloudfront-front-door-in-seoul-in-a-separate-aws-account-applied-by-the-host.md))의
   `web_preview` 문 이름(`config/cdn-front-door.contract.json`, 지금 `https://web-preview.perfectory.io`)이고, 앱은 그 주소로
   빌드된다. 그 문의 원점은 계정의 workers.dev 주소 `https://gongzzang-web-preview.<서브도메인>.workers.dev` 다. 앱 안의 엣지
   읽기는 미리보기 자신의 `/edge/*` 중계로 가므로(같은 출처) 엣지 Worker 의 CORS 목록은 바꾸지 않는다. 중계는 앞문이 선 엣지를
   그 문의 원점 이름으로 부른다(Cloudflare 안에서 바로).
2. `git archive` 한 트리를 Docker(Linux) 안에서 빌드한다. OpenNext·wrangler 는 컨테이너 안에서만 설치한다.
3. 타일 엣지의 runtime-manifest(`https://tiles.perfectory.io/runtime-manifest`, 타일 release 가 쓴다)를 찍어 정적 자산으로 넣는다(타일 주소는 `/edge/tiles` 로).
4. 압축 크기가 무료 한도 3 MiB 를 넘으면 배포하지 않고 멈춘다.
5. 배포하고 앞문 주소로 `/listings` 200, 매니페스트 200, 엣지 중계 200, `/profile`·`/api/*` 404 를, workers.dev 주소가
   `/listings` 를 앞문의 같은 경로로 301 하는 것을 확인한다.

**미리보기 주소는 `https://web-preview.perfectory.io` 하나다.** 옛 workers.dev 주소(`gongzzang-web-preview.<서브도메인>.workers.dev`)는
앞문의 원점일 뿐이다: CloudFront 를 거치지 않은 요청(`X-Amz-Cf-Id` 없음)은 같은 경로·쿼리로 앞문에 301(POST 는 308) 한다
(`worker.mjs`·`edge-relay.mjs`). 2026-11-10 사장이 옛 주소에서 "필지정보를 불러오지 못했다" 를 봤다: 앞문용으로 빌드된 페이지가
다른 출처에서 열려 패널 읽기가 CORS 로 막혔다. 엣지 CORS 는 넓히지 않는다.

지도가 옛 릴리스를 보이면(새 타일 발행 뒤) 같은 명령을 다시 돌린다.

## 네이버 지도 (사람이 한 번)

네이버 클라우드 콘솔 → Services → AI·NAVER API → Maps → Application → 공짱 웹 앱 → 수정 →
Web 서비스 URL 에 미리보기 주소(앞문 `https://web-preview.perfectory.io`)를 추가한다. 등록 전에는 배경지도가 인증 실패로 사라지고 폴리곤도 그려지지 않는다.
패널은 주소의 `?p=` 로 열 수 있다.

## 내리기

```sh
products/gongzzang/scripts/web-preview/teardown.sh
```

Worker 를 지우고(버전·정적 자산·변수·workers.dev 주소가 함께 사라진다), Cloudflare API 에서 Worker·KV·D1·R2 에
이름이 남지 않았는지, 주소가 404 인지 확인한다. 하나라도 남으면 `LEFT:` 를 찍고 실패한다. 다시 돌려도 안전하다.
끝으로 네이버 콘솔의 Web 서비스 URL 한 줄을 사람이 지운다.

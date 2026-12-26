# 용어집

같은 개념을 코드·API·화면·문서에서 같은 말로 쓰기 위한 정본이다. 한국어(사람이 읽는 말)와 영어(코드 식별자)는
1:1 로 대응한다. 코드·API·패키지·환경변수 이름은 한글로 바꾸지 않는다. 괄호 속 식별자는 그 개념의 정본 위치이고,
의미는 그 코드가 정한다. 새 도메인 용어는 코드를 쓰기 전에 여기에 더한다.

## 토지·장소

| 한국어 | 코드 | 뜻 | 쓰지 않는 말 |
|---|---|---|---|
| 필지 | `Parcel` | 토지의 등록 단위. PNU 로 식별한다 | `Land`, `Lot` |
| 지번 | — | 필지의 번호(본번·부번, 산 여부). 주소의 땅 부분 | |
| PNU | `Pnu` (값 객체) | 19자리 필지고유번호: 법정동 코드 10 + 산 구분 1 + 본번 4 + 부번 4 | |
| 법정동 | — | 법으로 정한 동·리. 법정동 코드(10자리)가 PNU 의 앞 10자리다 | 행정동과 혼용 |
| 행정동 | — | 행정 사무를 위해 나눈 동. 법정동과 1:1 이 아니다 | 법정동과 혼용 |
| 법정동 코드 변경 | `silver.legal_dong_code_change` | 법정동의 신설·폐지·통합·분할. 바뀐 코드의 필지는 새 코드의 PNU 로 따라간다 | |
| 장소 ID | `place_id` (`gold.place_id_registry`) | PNU 가 바뀌어도 그대로인 장소 신원. 원천끼리는 장소 ID 로만 잇는다 | |
| 장소 등록부(Place Registry) | — | 장소 신원의 정본 표들을 부르는 이름: 법정동 코드와 그 변경, 필지 계보(`silver.parcel_lineage`), 장소 ID, 다리(`gold.place_id_bridge`). 새 부품이 아니다 | 무엇의 것인지 없는 "레지스트리" |
| 지목 | `LandUseType` | 토지 분류(대·공장용지·창고용지 등 28종) | |
| 용도지역 | `Zoning` | 국토계획법상 토지 용도 분류 | `Zone` |
| 지구단위계획 | `DistrictPlan` | 도시계획의 세부 계획 | |
| 도시계획시설 | `UrbanFacility` | 도시계획시설 9종 | |
| 개발제한구역 | `DevelopmentRestrictionZone` | 그린벨트 | |
| 건폐율 | `BuildingCoverageRatio` | 대지 면적 대비 건축 면적 비율(%) | |
| 용적률 | `FloorAreaRatio` | 대지 면적 대비 연면적 비율(%) | |

## 건축물·시설

| 한국어 | 코드 | 뜻 | 쓰지 않는 말 |
|---|---|---|---|
| 건축물대장 | `BuildingRegister` | 국토교통부의 건축물 공식 등록부(표제부·총괄표제부·전유부 등) | |
| 표제부 | `BuildingTitleSection` | 건축물대장의 건물 기본 정보 | |
| 총괄표제부 | `BuildingRecapTitle` | 한 대지의 여러 건물을 묶은 정보 | |
| 전유부 | `BuildingExclusiveSection` | 호실별 정보 | |
| 연면적 | `TotalFloorArea` | 건물 모든 층 바닥 면적의 합(㎡) | `BuildingSize` |
| 산업단지 | `IndustrialComplex` | 정부가 지정한 산업 집적 구역 | |
| 지식산업센터 | `KnowledgeIndustryCenter` | 도시형 공장과 사무실의 복합 건물 | `IT 빌딩` |
| 공장 · 창고 · 물류센터 · 사옥 | `Factory` · `Warehouse` · `LogisticsCenter` · `OfficeBuilding` | 매물이 되는 시설 종류 | |

## 거래·가격

| 한국어 | 코드 | 뜻 | 쓰지 않는 말 |
|---|---|---|---|
| 실거래가 | `RealTransactionPrice` | 국토교통부에 신고된 거래 가격(만원) | |
| 거래 위치 추정(Deal Placement) | `real_transaction_placement`, `place_tier` | 지번이 가려진 거래가 장소 등록부의 어느 필지인지 면적·건축연도·소유권 이전일 등으로 점수를 매겨 고르는 일(규칙은 계약의 `place_inference`). 결과는 확정·추정·후보 여럿·못 찾음. 장소 등록부는 필지의 신원이고, 이것은 거래를 그 신원에 잇는 일이다. 새 부품이나 새 표가 아니다 | |
| 공시지가 | `OfficialLandPrice` | 표준지·개별 공시지가(원/㎡) | |
| 공시가격 | `OfficialPrice` | 토지와 주택 공시가격을 함께 부르는 말 | |
| 세대 공시가격 | `UnitOfficialPrice` | 한 세대의 기준일별 공동주택 공시가격(원) | |
| 평당가 | `PricePerPyeong` | ㎡당 가격의 평 환산(1평 = 3.305785㎡). 화면에서만 쓰고 저장은 ㎡ | |
| 매매 · 임대 | `Sale` · `Lease` | 소유권 이전 거래 · 임차 계약 | `Trade` |
| 경매 · 공매 | `CourtAuction` · `PublicAuction` | 법원 경매 · 공공기관 공매 | `Auction` |

## 제품(공짱)

| 한국어 | 코드 | 뜻 | 쓰지 않는 말 |
|---|---|---|---|
| 매물 | `Listing` | 거래 대상 부동산 | `Property`, 화면의 "물건"·"부동산" |
| 사용자 | `User` | 가입한 모든 계정 | |
| 매수자 · 매도자 | `Buyer` · `Seller` | 매물을 찾는 사용자 · 매물을 올리는 사업자 | |
| 공인중개사 | `Broker` | 자격을 가진 중개인 | `Agent`, `Realtor` |
| 시행사 | `Developer` | 부동산 개발 사업자 | `Builder` |
| 조직 | `Organization` | 회원이 속해 매물을 올리는 곳. 중개사무소(`Brokerage`)와 사업자(`Business`) 두 종류 | |
| 소속 | `Membership` | 회원이 한 조직에서 맡은 자리(대표·중개사·보조원)와 그 이력. 끝나도 줄은 남는다 | |
| 신청 | `Claim` | 회원이 조직의 대표라고 밝히고 확인받는 일. 확인 중·직원 확인·들어감·받지 않음 | "인증 요청" |
| 서류 | `Document` | 회원이 올린 사업자등록증·등기부·위임장·인감증명서. 번호를 가린 사본만 둔다 | |
| 읽은 기록 | `DocumentReading` | 서류를 기계가 한 번 읽었거나 직원이 한 번 가린 일. 읽은 값은 잠가 둔다 | |
| 기업 회원 | `EnterpriseMember` | 여러 임직원 계정을 둘 수 있는 법인 사용자 | |
| 사업자등록번호 | `BusinessNumber` (값 객체) | 10자리 사업자 식별 번호 | `BizNo`, `BRN` |
| 본인인증 | `IdentityVerification` | 휴대폰 본인확인 | `Auth` |
| 즐겨찾기 | `Bookmark` | 매물·회사 저장 | `Favorite` |
| 알림 | `Notification` | 즐겨찾기 변경·시세 변동 알림 | |
| 문의 | `Inquiry` | 매물에서 매도자에게 하는 연락 | |
| 분석 리포트 | `AnalysisReport` | 사용자가 만들고 저장한 분석 결과 | |

## 데이터 계층

| 한국어 | 뜻 | 쓰지 않는 말 |
|---|---|---|
| 브론즈(Bronze) | 수집한 원자료와 수집 증거를 그대로 쌓는 계층. 정본이다 | 원장 |
| 실버(Silver) | 검증·정규화한 중간 계층. 브론즈에서 다시 만들 수 있다 | 공개 데이터 |
| 골드(Gold) | 소비자에게 내려고 고른 결과 계층 | 원자료 |
| 원장 | 변경·감사·멱등성을 보존하는 기준 상태(추가만 한다) | 임시 캐시 |
| by-PNU | 필지 하나의 문서를 PNU 로 바로 읽는 서빙 경로(R2 묶음 + 엣지 Worker) | |
| 타일 | 지도에 그리는 벡터 타일(PMTiles). 판 단위로 통째로 바꾼다 | |

## 공간 데이터 발행

| 한국어 | 뜻 | 쓰지 않는 말 |
|---|---|---|
| 발행 단위 | `parcels`·`complex` 처럼 함께 검증하고 함께 바꾸는 논리 지도 계층(`catalog.vector_tile_publication_unit`) | 레이어, 타일셋 |
| 발행 리비전 | 한 발행 단위의 데이터가 어느 정본 스냅샷인지 적은 원장 행(`catalog.publication_revision`) | 데이터 버전 |
| 사실 리비전 | 수집한 사실 자체의 리비전(예: `catalog.administrative_boundary_revision`). 발행 리비전이 이것을 가리킨다 | |
| 투영 적재 | 한 발행 리비전을 PostGIS 서빙 표에 실체화한 1회 실행(`serving_postgis.spatial_projection_load`) | 동기화, 미러링 |
| 릴리스 | 어느 적재를 서빙할지 고정한 불변 기술자(`catalog.vector_tile_release`) | 배포 |
| 제공 세대 | 한 단위의 활성 릴리스가 바뀔 때마다 느는 정수(`serving_generation`) | 데이터 리비전 |
| 런타임 매니페스트 | 모든 발행 단위의 현재 선택을 담은 불변 스냅샷. 활성 포인터는 하나다 | 설정 파일 |
| 승격 | 매니페스트 포인터를 다음 매니페스트로 옮기는 일. 비교·교환(CAS)으로만 한다 | 반영 |
| 계보 | 파생된 사실이 자기가 나온 사실을 가리키는 참조. 방향이 있다 | 링크 |

## 시스템

| 한국어 | 코드 | 뜻 |
|---|---|---|
| 감사 로그 | `AuditLog` | 모든 데이터 변경의 불변 기록 |
| 회로 차단기 | `CircuitBreaker` | 외부 API 장애 때 빨리 실패한다 |
| 멱등성 키 | `IdempotencyKey` | 같은 요청의 두 번째 처리를 막는 헤더 |
| 좌표계 | `SRID` | EPSG 코드(4326·5179·5186·3857) |

## 쓰는 법

- 코드는 영어(`Listing`, `Pnu`), 화면은 위 표의 한국어("매물", "필지")를 그대로 쓴다.
- API 경로는 kebab-case(`/listings/{id}`), 응답 필드와 DB 컬럼은 snake_case(`price_krw`, `listing_id`).
- 처음 나올 때만 한글 뒤에 약어를 괄호로 붙인다. 예: 단일 진실 원천(SSOT).
- 제품명과 표준 이름(`PostgreSQL`, `R2`, `Iceberg`)은 공식 표기를 쓴다.
- 뜻이 넓어지면 새 영어 단어를 만든다(`KnowledgeIndustryCenter` ≠ `OfficeBuilding`).

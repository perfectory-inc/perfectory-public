export type paths = Record<string, never>;
export type webhooks = Record<string, never>;
export interface components {
    schemas: {
        /**
         * @description Card list sort order. The `snake_case` names are the `sort` query values.
         * @enum {string}
         */
        CardSearchSort: "created_at_desc" | "price_asc" | "price_desc" | "area_asc" | "area_desc";
        /**
         * @description 연락처 공개 범위 (3값).
         * @enum {string}
         */
        ContactVisibility: "public" | "login_required" | "verified_only";
        /**
         * @description 지목 (land-categories.contract.json 의 28종 이름).
         * @enum {string}
         */
        LandUseType: "전" | "답" | "과수원" | "목장용지" | "임야" | "광천지" | "염전" | "대" | "공장용지" | "학교용지" | "주차장" | "주유소용지" | "창고용지" | "도로" | "철도용지" | "제방" | "하천" | "구거" | "유지" | "양어장" | "수도용지" | "공원" | "체육용지" | "유원지" | "종교용지" | "사적지" | "묘지" | "잡종지";
        /** @description 매물 설명. 글자 수로 센다. */
        ListingDescription: string;
        /**
         * ListingFilter
         * @description 매물 목록·지도 마커·개수가 함께 쓰는 필터.
         */
        ListingFilter: {
            /** @description 행정구역 코드 앞자리 (시도 2 / 시군구 5 / 읍면동 8자리). */
            admin_code?: string;
            /** @description 지목. */
            land_use_type?: components["schemas"]["LandUseType"];
            /** @description 최대 면적 (㎡, 포함). */
            max_area_m2?: number;
            /**
             * Format: int64
             * @description 최대 가격 (원, 포함).
             */
            max_price_krw?: number;
            /** @description 최소 면적 (㎡, 포함). */
            min_area_m2?: number;
            /**
             * Format: int64
             * @description 최소 가격 (원, 포함).
             */
            min_price_krw?: number;
            /** @description 거래 유형 (하나라도 맞으면). */
            transactions?: components["schemas"]["TransactionType"][];
            /** @description 매물 유형 (하나라도 맞으면). */
            types?: components["schemas"]["ListingType"][];
        };
        /** @description 매물 표지 타일이 매물마다 표지 하나를 싣는 줌(그 아래는 묶음). */
        ListingMarkerExactZoom: number;
        /** @description 매물 표지 타일 API 가 받는 줌. */
        ListingMarkerTileZoom: number;
        /**
         * @description 매물 상태 (6값).
         * @enum {string}
         */
        ListingStatus: "draft" | "pending_review" | "active" | "sold" | "expired" | "rejected";
        /** @description 매물 제목. 앞뒤 공백을 뺀 글자 수로 센다. */
        ListingTitle: string;
        /**
         * @description 매물 유형 (6값).
         * @enum {string}
         */
        ListingType: "factory" | "warehouse" | "office" | "knowledge_industry_center" | "industrial_land" | "logistics_center";
        /**
         * @description 거래 유형 (3값).
         * @enum {string}
         */
        TransactionType: "sale" | "monthly_rent" | "jeonse";
    };
    responses: never;
    parameters: never;
    requestBodies: never;
    headers: never;
    pathItems: never;
}
export type $defs = Record<string, never>;
type FlattenedDeepRequired<T> = {
    [K in keyof T]-?: FlattenedDeepRequired<T[K] extends unknown[] | undefined | null ? Extract<T[K], unknown[]>[number] : T[K]>;
};
type ReadonlyArray<T> = [
    Exclude<T, undefined>
] extends [
    unknown[]
] ? Readonly<Exclude<T, undefined>> : Readonly<Exclude<T, undefined>[]>;
export const cardSearchSortValues: ReadonlyArray<FlattenedDeepRequired<components>["schemas"]["CardSearchSort"]> = ["created_at_desc", "price_asc", "price_desc", "area_asc", "area_desc"];
export const contactVisibilityValues: ReadonlyArray<FlattenedDeepRequired<components>["schemas"]["ContactVisibility"]> = ["public", "login_required", "verified_only"];
export const landUseTypeValues: ReadonlyArray<FlattenedDeepRequired<components>["schemas"]["LandUseType"]> = ["\uC804", "\uB2F5", "\uACFC\uC218\uC6D0", "\uBAA9\uC7A5\uC6A9\uC9C0", "\uC784\uC57C", "\uAD11\uCC9C\uC9C0", "\uC5FC\uC804", "\uB300", "\uACF5\uC7A5\uC6A9\uC9C0", "\uD559\uAD50\uC6A9\uC9C0", "\uC8FC\uCC28\uC7A5", "\uC8FC\uC720\uC18C\uC6A9\uC9C0", "\uCC3D\uACE0\uC6A9\uC9C0", "\uB3C4\uB85C", "\uCCA0\uB3C4\uC6A9\uC9C0", "\uC81C\uBC29", "\uD558\uCC9C", "\uAD6C\uAC70", "\uC720\uC9C0", "\uC591\uC5B4\uC7A5", "\uC218\uB3C4\uC6A9\uC9C0", "\uACF5\uC6D0", "\uCCB4\uC721\uC6A9\uC9C0", "\uC720\uC6D0\uC9C0", "\uC885\uAD50\uC6A9\uC9C0", "\uC0AC\uC801\uC9C0", "\uBB18\uC9C0", "\uC7A1\uC885\uC9C0"];
export const listingStatusValues: ReadonlyArray<FlattenedDeepRequired<components>["schemas"]["ListingStatus"]> = ["draft", "pending_review", "active", "sold", "expired", "rejected"];
export const listingTypeValues: ReadonlyArray<FlattenedDeepRequired<components>["schemas"]["ListingType"]> = ["factory", "warehouse", "office", "knowledge_industry_center", "industrial_land", "logistics_center"];
export const transactionTypeValues: ReadonlyArray<FlattenedDeepRequired<components>["schemas"]["TransactionType"]> = ["sale", "monthly_rent", "jeonse"];
export type operations = Record<string, never>;

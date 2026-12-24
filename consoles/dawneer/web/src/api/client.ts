// The screens' only way to the platforms: the Dawneer server's own routes.
// The browser holds no token. Reads go to `/api/foundation/...`; every write carries the session's
// CSRF value, and a decision carries an idempotency key so a retry cannot decide twice.

import type { components as CatalogComponents } from "./catalog";
import type { components as DataCatalogComponents } from "./data-catalog";
import type { components } from "./foundation";
import type {
	components as ListingComponents,
	operations as ListingOperations,
} from "./listing";
import type { components as MemberComponents } from "./member";
import { type DocumentFilter, documentQuery } from "../lib/documents";

type Schemas = components["schemas"];
export type ReviewItem = Schemas["LineageReviewItem"];
export type ReviewItemPage = Schemas["LineageReviewItemPage"];
export type ReviewStatus = Schemas["LineageReviewStatus"];
export type ReviewKind = Schemas["LineageReviewKind"];
export type LegalDongEvidence = Schemas["LineageLegalDongEvidence"];
export type DecisionRequest = Schemas["LineageDecisionRequest"];
export type DecisionResponse = Schemas["LineageDecisionResponse"];
export type StewardDecision = Schemas["LineageStewardDecision"];
export type ReviewClaim = Schemas["LineageReviewClaim"];
export type ApprovalRequest = Schemas["LineageApprovalRequest"];
type CatalogSchemas = CatalogComponents["schemas"];
export type Complex = CatalogSchemas["IndustrialComplexResponse"];
export type ComplexPage = CatalogSchemas["IndustrialComplexListResponse"];

type DataCatalogSchemas = DataCatalogComponents["schemas"];
export type CatalogEntity = DataCatalogSchemas["DataCatalogEntity"];
export type CatalogSearchPage = DataCatalogSchemas["DataCatalogSearchPage"];
export type CatalogNeighbourhood =
	DataCatalogSchemas["DataCatalogNeighbourhood"];
export type AwsLane = DataCatalogSchemas["AwsLane"];
export type AwsLanes = DataCatalogSchemas["AwsLanes"];
export type RunNowRequest = DataCatalogSchemas["RunNowRequest"];
export type RunNowRecorded = DataCatalogSchemas["RunNowRecorded"];
export type AuditEvent = DataCatalogSchemas["AuditEventView"];
export type AuditEventPage = DataCatalogSchemas["AuditEventPage"];
export type AuditImportStatus = DataCatalogSchemas["AuditImportStatusPage"];
/** A listing version as the listing API writes it (its contract). */
export type Listing = ListingComponents["schemas"]["Listing"];
/** One listing's newest version for a reviewer, with the business that listed it (null unless direct). */
export type ReviewedListing =
	ListingOperations["reviewListing"]["responses"][200]["content"]["application/json"];
/** What the review reads of a place's public `building-sites` record. */
export interface PlaceParcel {
	pnu: string;
	area_m2?: number | null;
}
/** The review queue: listings waiting for review, oldest submission first. */
export type ReviewListingPage =
	ListingOperations["reviewListings"]["responses"][200]["content"]["application/json"];
/** Members' reports waiting for a decision, oldest first. */
export type ReviewReportPage =
	ListingOperations["reviewReports"]["responses"][200]["content"]["application/json"];
/** One report with the listing's newest version, the listing's other reports and its owner's restrictions. */
export type ReviewReport =
	ListingOperations["reviewReport"]["responses"][200]["content"]["application/json"];
/** A report as the listing API keeps it. */
export type ListingReport = ReviewReport["report"];
/** A reviewer's one decision on a report. */
export type ReportDecision =
	ListingOperations["decideReport"]["requestBody"]["content"]["application/json"];

/** A terms version the member service published (its contract): its wording never changes once published. */
export type ConsentTerms = MemberComponents["schemas"]["ConsentTerms"];
/** A terms draft's latest revision and whether staff approved (published) or withdrew it. */
export type TermsDraft = MemberComponents["schemas"]["TermsDraft"];
/** Approving publishes the revision on its effective date; withdrawing ends the draft. */
export type TermsDecision = MemberComponents["schemas"]["TermsDecision"];
/** A member's place in a brokerage office, as staff see it: `verified_by` says how it was checked. */
export type StaffBrokerageMembership =
	MemberComponents["schemas"]["StaffBrokerageMembership"];
/** Staff put a member in an office on the documents they checked; `evidence` is that memo. */
export type StaffBrokeragePlacement =
	MemberComponents["schemas"]["StaffBrokeragePlacement"];
export type BusinessMembership =
	MemberComponents["schemas"]["BusinessMembership"];
export type StaffBusinessPlacement =
	MemberComponents["schemas"]["StaffBusinessPlacement"];
/** A business claim left to staff (another member represents it, or its address could not be checked). */
export type BusinessRequest = MemberComponents["schemas"]["BusinessRequest"];
/** A page of customers' mails, newest first; `next_before` asks for the next. */
export type StaffInquiryPage = MemberComponents["schemas"]["StaffInquiryPage"];
/** One customer's mail as text, with its attachments' names and sizes. */
export type StaffInquiry = MemberComponents["schemas"]["StaffInquiry"];
export type StaffBusinessCertificate =
	MemberComponents["schemas"]["StaffBusinessCertificate"];
export type StaffBusinessDocument =
	MemberComponents["schemas"]["StaffBusinessDocument"];
export type PaperBox = MemberComponents["schemas"]["PaperBox"];
/** A document a member uploaded, as the list shows it: the member's name, and nothing read from the document. */
export type StaffDocumentRow = MemberComponents["schemas"]["StaffDocumentRow"];
/** A document opened: its painted pages, what was read and what each value was compared with. */
export type StaffDocument = MemberComponents["schemas"]["StaffDocument"];
export type StaffDocumentPage =
	MemberComponents["schemas"]["StaffDocumentPage"];
export type FieldRead = MemberComponents["schemas"]["FieldRead"];
export type StaffOwnershipDocument =
	MemberComponents["schemas"]["StaffOwnershipDocument"];
export type StaffBusinessDecision =
	MemberComponents["schemas"]["StaffBusinessDecision"];

/**
 * The parts of `GET /catalog/v1/pipeline-graph` this console reads. The document has no OpenAPI
 * schema: it is the registry `docs/catalog/pipeline-graph.v1.json` with Foundation's live
 * `runtime` overlay (`pipeline_graph.rs`), so only the fields read here are named, optional where
 * the registry or the overlay may leave them out.
 */
export interface PipelineGraph {
	nodes: {
		id: string;
		/** `source_group`, `silver_table`, `reference_table`, `intelligence_table`, `gold_table`, `serving_surface`, `serving_group`. */
		type?: string;
		title?: string;
		description?: string;
		table_name?: string;
		/** For a serving surface, what kind (`tiles`, `r2_baked_documents`, …). */
		surface_kind?: string;
		/** The registry's own status (`implemented`, `planned`, `waiting`, …). */
		status?: string;
		/** Why no scheduled job writes this lakehouse dataset: `on_event`, `not_started`, `needs_job`, `replaced`. */
		unscheduled?: string;
		runtime_bindings?: { kind: string; value: string }[];
	}[];
	edges?: { id: string; from: string; to: string }[];
	runtime?: {
		database_ready?: boolean;
		nodes?: Record<
			string,
			{
				status?: string;
				reason?: string;
				observed?: {
					finished_at_unix_seconds?: number;
					recorded_at_unix_seconds?: number;
				};
			}
		>;
	};
}

/** The complex list's filters, as Foundation names them. */
export interface ComplexFilter {
	q?: string;
	sidoCode?: string;
	/** Development stage codes, comma-separated. */
	developmentStage?: string;
	page?: number;
	size?: number;
	sort?: "name_asc" | "area_desc" | "official_complex_code_asc";
}

export interface SessionInfo {
	sub: string;
	name: string;
	email: string;
	csrf: string;
	/** How long the session lives if the person does nothing more. */
	ends_in_seconds: number;
}

/** A response the platform refused, with its message for the screen. */
export class ApiError extends Error {
	constructor(
		readonly status: number,
		message: string,
		/** Why, as a code of the API's, when it gives one. */
		readonly reason?: string,
		/** Until when that holds, an RFC 3339 time. */
		readonly until?: string,
	) {
		super(message);
	}
}

/** Thrown when there is no session; the screen sends the browser to sign in. */
export class NotSignedIn extends Error {}

export type Fetch = typeof fetch;

// The browser's fetch must be called as a plain function (or on window). Kept as a default
// argument and called as `this.fetchImpl(...)`, it runs with the client as `this` and throws
// "Illegal invocation" — so the default is a wrapper that calls it unbound, at call time.
const browserFetch: Fetch = (input, init) => fetch(input, init);

async function refused(response: Response): Promise<ApiError> {
	const text = await response.text();
	try {
		const body = JSON.parse(text) as {
			error?: string;
			detail?: string;
			violations?: { detail: string }[];
			reason?: string;
			until?: string;
		};
		const told = [
			body.detail,
			...(body.violations ?? []).map((each) => each.detail),
		];
		return new ApiError(
			response.status,
			body.error ?? (body.detail ? told.join(" ") : text),
			body.reason,
			body.until,
		);
	} catch {
		return new ApiError(response.status, text || response.statusText);
	}
}

export class DawneerClient {
	constructor(
		private readonly session: SessionInfo,
		private readonly fetchImpl: Fetch = browserFetch,
	) {}

	private async call<T>(
		path: string,
		init: RequestInit & { idempotencyKey?: string } = {},
		api: "foundation" | "data-catalog" | "listing" | "member" = "foundation",
	): Promise<T> {
		const headers = new Headers(init.headers);
		const method = init.method ?? "GET";
		if (method !== "GET") {
			headers.set("x-dawneer-csrf", this.session.csrf);
			headers.set("content-type", "application/json");
		}
		if (init.idempotencyKey)
			headers.set("idempotency-key", init.idempotencyKey);
		const response = await this.fetchImpl(`/api/${api}/${path}`, {
			...init,
			method,
			headers,
			credentials: "same-origin",
		});
		if (response.status === 401) throw new NotSignedIn();
		if (!response.ok) throw await refused(response);
		if (response.status === 204) return undefined as T;
		return (await response.json()) as T;
	}

	listItems(filter: {
		kind?: ReviewKind;
		status?: ReviewStatus;
		prefix?: string;
		undecidedOnly?: boolean;
		actionableOnly?: boolean;
		after?: string;
		limit?: number;
	}): Promise<ReviewItemPage> {
		const query = new URLSearchParams();
		if (filter.kind) query.set("kind", filter.kind);
		if (filter.status) query.set("status", filter.status);
		if (filter.prefix) query.set("prefix", filter.prefix);
		if (filter.undecidedOnly) query.set("undecided_only", "true");
		if (filter.actionableOnly) query.set("actionable_only", "true");
		if (filter.after) query.set("after", filter.after);
		query.set("limit", String(filter.limit ?? 50));
		return this.call(`lineage-review/items?${query.toString()}`);
	}

	getItem(itemId: string): Promise<ReviewItem> {
		return this.call(`lineage-review/items/${encodeURIComponent(itemId)}`);
	}

	claim(itemId: string): Promise<ReviewClaim> {
		return this.call(
			`lineage-review/items/${encodeURIComponent(itemId)}/claim`,
			{ method: "POST" },
		);
	}

	release(itemId: string): Promise<void> {
		return this.call(
			`lineage-review/items/${encodeURIComponent(itemId)}/release`,
			{ method: "POST" },
		);
	}

	/** Checks a decision with the platform's own rules without storing it. */
	dryRun(itemId: string, decision: DecisionRequest): Promise<DecisionResponse> {
		return this.call(
			`lineage-review/items/${encodeURIComponent(itemId)}/decisions?dry_run=true`,
			{
				method: "POST",
				body: JSON.stringify(decision),
			},
		);
	}

	decide(
		itemId: string,
		decision: DecisionRequest,
		idempotencyKey: string,
	): Promise<DecisionResponse> {
		return this.call(
			`lineage-review/items/${encodeURIComponent(itemId)}/decisions`,
			{
				method: "POST",
				body: JSON.stringify(decision),
				idempotencyKey,
			},
		);
	}

	listComplexes(filter: ComplexFilter): Promise<ComplexPage> {
		const query = new URLSearchParams();
		if (filter.q) query.set("q", filter.q);
		if (filter.sidoCode) query.set("sido_code", filter.sidoCode);
		if (filter.developmentStage)
			query.set("development_stage", filter.developmentStage);
		if (filter.sort) query.set("sort", filter.sort);
		query.set("page", String(filter.page ?? 0));
		query.set("size", String(filter.size ?? 50));
		return this.call(`complexes?${query.toString()}`);
	}

	/** Datasets whose name or description matches, best first (read-only). */
	searchCatalog(
		text: string,
		start = 0,
		count = 20,
	): Promise<CatalogSearchPage> {
		const query = new URLSearchParams({
			q: text,
			start: String(start),
			count: String(count),
		});
		return this.call(`search?${query.toString()}`, {}, "data-catalog");
	}

	/** One dataset or job with its columns and one step of lineage either way. */
	catalogEntity(urn: string): Promise<CatalogNeighbourhood> {
		return this.call(
			`entity?${new URLSearchParams({ urn }).toString()}`,
			{},
			"data-catalog",
		);
	}

	/** Every AWS lane the job list declares; their runs are Dagster's own screen. */
	lanes(): Promise<AwsLanes> {
		return this.call("lanes", {}, "data-catalog");
	}

	/** Runs one lane once now; recorded with who and why. */
	runLaneNow(laneId: string, request: RunNowRequest): Promise<RunNowRecorded> {
		return this.call(
			`lanes/${encodeURIComponent(laneId)}/run-now`,
			{ method: "POST", body: JSON.stringify(request) },
			"data-catalog",
		);
	}

	/** One page of the audit chain, newest first; `query` is `auditQuery`'s. */
	auditEvents(query: URLSearchParams): Promise<AuditEventPage> {
		return this.call(`audit/events?${query.toString()}`, {}, "data-catalog");
	}

	/** Each importer's cursor and the newest digest of the chain. */
	auditImportStatus(): Promise<AuditImportStatus> {
		return this.call("audit/import-status", {}, "data-catalog");
	}

	/** The filtered chain as JSON Lines or CSV, oldest first; the export itself is recorded. */
	async exportAudit(query: URLSearchParams): Promise<Blob> {
		const response = await this.fetchImpl(
			`/api/data-catalog/audit/events/export?${query.toString()}`,
			{
				method: "GET",
				credentials: "same-origin",
			},
		);
		if (response.status === 401) throw new NotSignedIn();
		if (!response.ok) throw await refused(response);
		return response.blob();
	}

	/** The pipeline graph with Foundation's live check of collection, loads and delivery. */
	pipelineGraph(): Promise<PipelineGraph> {
		return this.call("pipeline-graph");
	}

	getComplex(complexId: string): Promise<Complex> {
		return this.call(`complexes/${encodeURIComponent(complexId)}`);
	}

	/** Listings waiting for review, oldest submission first. */
	reviewListings(cursor?: string): Promise<ReviewListingPage> {
		const query = new URLSearchParams({ limit: "50" });
		if (cursor) query.set("cursor", cursor);
		return this.call(`review/listings?${query.toString()}`, {}, "listing");
	}

	/** One listing's newest version, whatever its state, with the business that listed it. */
	reviewListing(listingId: string): Promise<ReviewedListing> {
		return this.call(
			`review/listings/${encodeURIComponent(listingId)}`,
			{},
			"listing",
		);
	}

	/** The parcel of a place by today's number, with its area (m²). */
	parcelOfPlace(placeId: string): Promise<PlaceParcel> {
		return this.call(
			`places/${encodeURIComponent(placeId)}/building-sites`,
			{},
			"listing",
		);
	}

	/** Publishes the version the reviewer read; its ETag is the version number (412 when it moved). */
	publishListing(listingId: string, version: number): Promise<Listing> {
		return this.call(
			`listings/${encodeURIComponent(listingId)}:publish`,
			{ method: "POST", headers: { "if-match": `"${version}"` } },
			"listing",
		);
	}

	/** Every terms version the member service published, the latest effective date first (announced ones too). */
	termsVersions(): Promise<ConsentTerms[]> {
		return this.call("consents/terms/versions", {}, "member");
	}

	/** Every terms draft, newest first, with its latest revision and decision. */
	termsDrafts(): Promise<TermsDraft[]> {
		return this.call("consents/terms/drafts", {}, "member");
	}

	/** Members' reports waiting for a decision, oldest first. */
	reviewReports(cursor?: string): Promise<ReviewReportPage> {
		const query = new URLSearchParams({ limit: "50" });
		if (cursor) query.set("cursor", cursor);
		return this.call(`review/reports?${query.toString()}`, {}, "listing");
	}

	/** One report with what the reviewer needs to decide it. */
	reviewReport(reportId: string): Promise<ReviewReport> {
		return this.call(
			`review/reports/${encodeURIComponent(reportId)}`,
			{},
			"listing",
		);
	}

	/** Decides a report once; the answer is the report as it now stands. */
	decideReport(
		reportId: string,
		decision: ReportDecision,
	): Promise<ReviewReport> {
		return this.call(
			`review/reports/${encodeURIComponent(reportId)}:decide`,
			{ method: "POST", body: JSON.stringify(decision) },
			"listing",
		);
	}

	/** Starts a draft with its first revision. */
	newTermsDraft(version: ConsentTerms): Promise<TermsDraft> {
		return this.call(
			"consents/terms/drafts",
			{ method: "POST", body: JSON.stringify(version) },
			"member",
		);
	}

	/** Adds a revision to an undecided draft; earlier revisions stay. */
	reviseTermsDraft(
		draftId: string,
		version: ConsentTerms,
	): Promise<TermsDraft> {
		return this.call(
			`consents/terms/drafts/${encodeURIComponent(draftId)}/revisions`,
			{ method: "POST", body: JSON.stringify(version) },
			"member",
		);
	}

	/** Approves or withdraws the revision the staff member read. */
	decideTermsDraft(
		draftId: string,
		decision: TermsDecision,
	): Promise<TermsDraft> {
		return this.call(
			`consents/terms/drafts/${encodeURIComponent(draftId)}/decision`,
			{ method: "POST", body: JSON.stringify(decision) },
			"member",
		);
	}

	/** The members whose contact holds the phone number on the documents (the lookup is audited as the staff's). */
	staffLookupMember(phone: string): Promise<{ member_id: string }[]> {
		return this.call(
			"staff/members/lookup",
			{ method: "POST", body: JSON.stringify({ phone }) },
			"member",
		);
	}

	/** The offices a member is in, or waits for. */
	staffMemberBrokerages(memberId: string): Promise<StaffBrokerageMembership[]> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/brokerages`,
			{},
			"member",
		);
	}

	/** Puts a member in an office on the documents the staff checked. */
	staffPlaceMember(
		memberId: string,
		placement: StaffBrokeragePlacement,
	): Promise<StaffBrokerageMembership> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/brokerages`,
			{ method: "POST", body: JSON.stringify(placement) },
			"member",
		);
	}

	/** Takes a member out of an office, with the memo of why. */
	staffRemoveMember(
		memberId: string,
		brokerageId: string,
		evidence: string,
	): Promise<void> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/brokerages/${encodeURIComponent(brokerageId)}/remove`,
			{ method: "POST", body: JSON.stringify({ evidence }) },
			"member",
		);
	}

	/** The businesses a member represents (직거래). */
	staffMemberBusinesses(memberId: string): Promise<BusinessMembership[]> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/businesses`,
			{},
			"member",
		);
	}

	/** Puts a member in a business as its 대표 on the documents the staff checked. */
	staffPlaceMemberInBusiness(
		memberId: string,
		placement: StaffBusinessPlacement,
	): Promise<BusinessMembership> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/businesses`,
			{ method: "POST", body: JSON.stringify(placement) },
			"member",
		);
	}

	/** A member's registration certificates, newest first, each with a link that opens its photo for a few minutes. */
	staffMemberCertificates(
		memberId: string,
	): Promise<StaffBusinessCertificate[]> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/business-certificates`,
			{},
			"member",
		);
	}

	/** A member's documents (an agent's power of attorney and seal certificate, the old Gongzzang's), newest first, each
	 * with a link that opens its photo for a few minutes. */
	staffMemberDocuments(memberId: string): Promise<StaffBusinessDocument[]> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/business-documents`,
			{},
			"member",
		);
	}

	/** A direct listing's ownership documents (its title deed read and compared with the lister and `businessId`'s
	 * 대표·법인등록번호, an agent's power of attorney and seal certificate), newest first, each with a short link. */
	staffListingOwnership(
		listingId: string,
		businessId: string | null,
	): Promise<StaffOwnershipDocument[]> {
		const query = businessId
			? `?${new URLSearchParams({ business_id: businessId }).toString()}`
			: "";
		return this.call(
			`staff/listings/${encodeURIComponent(listingId)}/ownership${query}`,
			{},
			"member",
		);
	}

	/** Customers' mails to the inquiry address, newest first, after the mail `before`. */
	staffInquiries(before?: string): Promise<StaffInquiryPage> {
		const query = before
			? `?${new URLSearchParams({ before }).toString()}`
			: "";
		return this.call(`staff/inquiries${query}`, {}, "member");
	}

	/** One customer's mail. */
	staffInquiry(inquiryId: string): Promise<StaffInquiry> {
		return this.call(
			`staff/inquiries/${encodeURIComponent(inquiryId)}`,
			{},
			"member",
		);
	}

	/** One page of the documents members uploaded, newest first. */
	staffDocuments(filter: DocumentFilter): Promise<StaffDocumentPage> {
		// The API's own default is `attention`; the screen opens on every document.
		const query = documentQuery({ show: "all", ...filter });
		return this.call(`staff/documents?${query}`, {}, "member");
	}

	/** One document, with a link to each page for a few minutes; each look is audited. */
	staffDocument(documentId: string): Promise<StaffDocument> {
		return this.call(
			`staff/documents/${encodeURIComponent(documentId)}`,
			{},
			"member",
		);
	}

	/** Paints `boxes` over a paper, for good; none when the paper that waits shows nothing to paint. */
	staffMaskPaper(paperId: string, boxes: PaperBox[]): Promise<void> {
		return this.call(
			`staff/papers/${encodeURIComponent(paperId)}/mask`,
			{ method: "POST", body: JSON.stringify({ boxes }) },
			"member",
		);
	}

	/** The business claims waiting for staff, oldest first. */
	staffBusinessRequests(): Promise<BusinessRequest[]> {
		return this.call("staff/business-requests", {}, "member");
	}

	/** Approves or refuses a business claim waiting for staff, once, with the memo of what was checked. */
	staffDecideBusinessRequest(
		claimId: string,
		decision: StaffBusinessDecision,
	): Promise<BusinessMembership | undefined> {
		return this.call(
			`staff/business-requests/${encodeURIComponent(claimId)}/decision`,
			{ method: "POST", body: JSON.stringify(decision) },
			"member",
		);
	}

	/** Takes a member out of a business, with the memo of why. */
	staffRemoveMemberFromBusiness(
		memberId: string,
		businessId: string,
		evidence: string,
	): Promise<void> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/businesses/${encodeURIComponent(businessId)}/remove`,
			{ method: "POST", body: JSON.stringify({ evidence }) },
			"member",
		);
	}

	/** Rejects the version the reviewer read, with the reason the audit chain keeps. */
	rejectListing(
		listingId: string,
		version: number,
		reason: string,
	): Promise<Listing> {
		return this.call(
			`listings/${encodeURIComponent(listingId)}:reject`,
			{
				method: "POST",
				headers: { "if-match": `"${version}"` },
				body: JSON.stringify({ reason }),
			},
			"listing",
		);
	}

	rule(decisionId: string, request: ApprovalRequest): Promise<StewardDecision> {
		return this.call(
			`lineage-review/decisions/${encodeURIComponent(decisionId)}/approval`,
			{
				method: "POST",
				body: JSON.stringify(request),
			},
		);
	}
}

/** Who is signed in, or null. */
export async function loadSession(
	fetchImpl: Fetch = browserFetch,
): Promise<SessionInfo | null> {
	const response = await fetchImpl("/api/session", {
		credentials: "same-origin",
	});
	if (response.status === 401) return null;
	if (!response.ok) throw await refused(response);
	return (await response.json()) as SessionInfo;
}

/** Tells the server the person did something: the only request that keeps an unused session from ending. */
export async function sayActive(
	session: SessionInfo,
	fetchImpl: Fetch = browserFetch,
): Promise<void> {
	await fetchImpl("/auth/active", {
		method: "POST",
		headers: { "x-dawneer-csrf": session.csrf },
		credentials: "same-origin",
	});
}

/** Ends the session and returns where to send the browser. */
export async function signOut(
	session: SessionInfo,
	fetchImpl: Fetch = browserFetch,
): Promise<string> {
	const response = await fetchImpl("/auth/logout", {
		method: "POST",
		headers: { "x-dawneer-csrf": session.csrf },
		credentials: "same-origin",
	});
	const body = (await response.json().catch(() => ({}))) as {
		end_session_url?: string | null;
	};
	return body.end_session_url ?? "/";
}

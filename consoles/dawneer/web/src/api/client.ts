// The screens' only way to the platforms: the Dawneer server's own routes.
// The browser holds no token. Reads go to `/api/foundation/...`; every write carries the session's
// CSRF value, and a decision carries an idempotency key so a retry cannot decide twice.

import { asked } from "@perfectory/web-session/again";
import type { components as PublishedComponents } from "./complexes";
import type { components as DataComponents } from "./data";
import type { components as DataCatalogComponents } from "./data-catalog";
import type { components } from "./foundation";
import type { components as StaffComponents } from "./staff-accounts";
import type { components as ListingComponents } from "./listing";
import type { components as MemberComponents } from "./member";
import { type DocumentFilter, documentQuery } from "../lib/documents";

type Schemas = components["schemas"];
export type ReviewItem = Schemas["LineageReviewItem"];
export type ReviewItemPage = Schemas["LineageReviewItemPage"];
export type ReviewStatus = Schemas["LineageReviewStatus"];
export type ReviewKind = Schemas["LineageReviewKind"];
export type DecisionRequest = Schemas["LineageDecisionRequest"];
export type DecisionResponse = Schemas["LineageDecisionResponse"];
export type StewardDecision = Schemas["LineageStewardDecision"];
export type ReviewClaim = Schemas["LineageReviewClaim"];
export type ApprovalRequest = Schemas["LineageApprovalRequest"];
type PublishedDocuments = PublishedComponents["schemas"];
/** A complex as the published list names it. */
export type Complex = PublishedDocuments["ComplexIndex"]["complexes"][number];
/** Everything its source says of one complex. */
export type ComplexProfile = PublishedDocuments["ComplexProfile"]["attributes"];

type DataCatalogSchemas = DataCatalogComponents["schemas"];
export type CatalogNeighbourhood =
	DataCatalogSchemas["DataCatalogNeighbourhood"];
export type AwsLane = DataCatalogSchemas["AwsLane"];
export type AwsLanes = DataCatalogSchemas["AwsLanes"];
export type DataStatus = DataCatalogSchemas["DataStatus"];
export type DataState = DataCatalogSchemas["DataState"];
export type RunNowRequest = DataCatalogSchemas["RunNowRequest"];
export type RunNowRecorded = DataCatalogSchemas["RunNowRecorded"];
export type AuditEvent = DataCatalogSchemas["AuditEventView"];
export type AuditEventPage = DataCatalogSchemas["AuditEventPage"];
export type AuditImportStatus = DataCatalogSchemas["AuditImportStatusPage"];
type ListingSchemas = ListingComponents["schemas"];
/** A listing as its lister wrote it (its contract). */
export type Listing = ListingSchemas["Listing"];
/** A listing with where it stands and what its land says of it. */
export type ListingView = ListingSchemas["ListingView"];
export type ListingState = ListingSchemas["ListingState"];
export type ToMend = ListingSchemas["ToMend"];
/** Everything staff decide on about one listing: its newest version, its lister's standing, its reports and what may be
 * decided now. */
export type ListingCase = ListingSchemas["ListingCase"];
/** One decision on a case, with the `fingerprint` of what was seen. */
export type ListingDecision = ListingSchemas["NewDecision"];
/** How an owner of a direct listing's title deed agreed. */
export type OwnerAgreed = ListingSchemas["Owner"];
/** A member's report of a listing. */
export type ListingReport = ListingSchemas["Report"];
/** What a list names a listing by. */
export type ListingHead = ListingSchemas["ListingHead"];
/** A parcel under the listing's buildings that it leaves out. */
export type LeftOut = ListingSchemas["LeftOut"];
/** Where a listing's photo opens for the one who asked. */
export type SignedPhoto = ListingSchemas["SignedPhoto"];
/** Listings waiting for review, the longest waiting first. */
export type ListingPage = ListingSchemas["Page_WaitingListing"];
/** Reports waiting for a decision, oldest first. */
export type ReportPage = ListingSchemas["Page_Report"];

/** A terms version the member service published (its contract): its wording never changes once published. */
export type ConsentTerms = MemberComponents["schemas"]["ConsentTerms"];
/** A terms version as a list says it: without its wording. */
export type ConsentTermsRow = MemberComponents["schemas"]["ConsentTermsRow"];
/** A terms draft's latest revision and whether staff approved (published) or withdrew it. */
export type TermsDraft = MemberComponents["schemas"]["TermsDraft"];
/** A terms draft as the list says it: without its wording, with whom an approval would ask again. */
export type TermsDraftRow = MemberComponents["schemas"]["TermsDraftRow"];
/** Approving publishes the revision on its effective date; withdrawing ends the draft. */
export type TermsDecision = MemberComponents["schemas"]["TermsDecision"];
/** A claim to an office or a business, as the list shows it: no name of a person and no address. */
export type StaffClaimRow = MemberComponents["schemas"]["StaffClaimRow"];
export type StaffClaimPage = MemberComponents["schemas"]["Page_StaffClaimRow"];
/** A claim opened: everything a decision is made on. */
export type StaffClaim = MemberComponents["schemas"]["StaffClaim"];
/** Staff's one decision on a claim that waits, with the `fingerprint` of what they saw. */
export type StaffDecision = MemberComponents["schemas"]["StaffDecision"];
/** A member's place in an office or a business, an ended one too. */
export type StaffMembership = MemberComponents["schemas"]["StaffMembership"];
/** A member's places, their suspension now, and the name staff know them by; null when there is none. */
export type StaffMemberships = MemberComponents["schemas"]["StaffMemberships"];
/** A member found by an e-mail address or a phone number. */
export type FoundMember = MemberComponents["schemas"]["FoundMember"];
/** Staff put a member in an office or a business on the documents they checked; `note` is that memo. */
export type StaffPlacement = MemberComponents["schemas"]["StaffPlacement"];
/** An office on the brokers' roster, as the roster writes it; null where the roster is silent. */
export type RosterBrokerOffice =
	MemberComponents["schemas"]["RosterBrokerOffice"];
/** Staff suspend a member until a time, or with no end; the rule is shown to the member, the memo is not. */
export type NewSuspension = MemberComponents["schemas"]["NewSuspension"];
/** A page of customers' mails, newest first; `next_before` asks for the next. */
export type StaffInquiryPage = MemberComponents["schemas"]["StaffInquiryPage"];
/** One customer's mail as text, with its attachments' names and sizes. */
export type StaffInquiry = MemberComponents["schemas"]["StaffInquiry"];
/** A place on a page, as ratios of its width and height. */
export type PageRegion = MemberComponents["schemas"]["PageRegion"];
/** A document a member uploaded, as the list shows it: the member's name, and nothing read from the document. */
export type StaffDocumentRow = MemberComponents["schemas"]["StaffDocumentRow"];
/** A document opened: its painted pages, what was read and what each value was compared with. */
export type StaffDocument = MemberComponents["schemas"]["StaffDocument"];
export type StaffDocumentPage =
	MemberComponents["schemas"]["StaffDocumentPage"];
export type FieldRead = MemberComponents["schemas"]["FieldRead"];
/** A member's request for help buying, as the list shows it: nothing of the member. */
export type DealRow = MemberComponents["schemas"]["StaffDealRow"];
export type Deal = MemberComponents["schemas"]["StaffDealRequest"];
export type DealConditions = MemberComponents["schemas"]["DealConditions"];
/** A listing the brokerage holds under a contract, and until when. */
export type HeldListing = MemberComponents["schemas"]["ListingUnderContract"];
export type DealCard = MemberComponents["schemas"]["DealListingCard"];
export type DealStep = MemberComponents["schemas"]["DealStep"];
export type DealWork = MemberComponents["schemas"]["DealWork"];
export type DealClosing = MemberComponents["schemas"]["DealClosing"];
/** The member's name and phone. */
export type DealContact = MemberComponents["schemas"]["DealContact"];
export type DealCandidate = MemberComponents["schemas"]["DealCandidate"];
export type Conversation = MemberComponents["schemas"]["Conversation"];
export type ConversationMessage =
	MemberComponents["schemas"]["ConversationMessage"];
export type ConversationMessages =
	MemberComponents["schemas"]["ConversationMessages"];
/** A member's report of a message, and why. */
export type ConversationReport =
	MemberComponents["schemas"]["ConversationReport"];
export type ConversationReportReason = ConversationReport["reason"];
/** A report with the reported message and those around it. */
export type ConversationReportCase =
	MemberComponents["schemas"]["ConversationReportCase"];
export type ConversationReportVerdict =
	MemberComponents["schemas"]["ConversationReportVerdict"];
/** A visit proposed in a conversation, by its message's number, and how it stands. */
export type Visit = MemberComponents["schemas"]["ConversationVisit"];
type SavedReplies = MemberComponents["schemas"]["SavedReplies"];
type Page<Item> = { items: Item[]; next_page_token?: string | null };
/** What a code asked for stands for today. */
export type FoundRegion = DataComponents["schemas"]["FoundRegion"];

type StaffSchemas = StaffComponents["schemas"];
/** A role of the platform's project, with the name staff know it by. */
export type StaffRole = StaffSchemas["StaffRole"];
/** A staff member's account at the issuer and the roles it holds now. */
export type StaffAccount = StaffSchemas["StaffAccount"];
/** What inviting is made of, each done or not; asking again does what is not. */
export type InviteSteps = StaffSchemas["InviteSteps"];
export type StaffInvited = StaffSchemas["InviteStaffResponse"];

/**
 * The parts of `GET /catalog/v1/pipeline-graph` this console reads. The document has no OpenAPI
 * schema: it is the registry `docs/catalog/pipeline-graph.v1.json`, so only the fields read here
 * are named, optional where the registry may leave them out.
 */
export interface PipelineGraph {
	nodes: {
		id: string;
		/** `source_group`, `silver_table`, `reference_table`, `gold_table`, `serving_surface`, `serving_group`. */
		type?: string;
		title?: string;
		description?: string;
		table_name?: string;
		/** For a serving surface, what kind (`tiles`, `r2_baked_documents`, …). */
		surface_kind?: string;
		/** The registry's own status (`implemented`, `planned`, `waiting`, …). */
		status?: string;
	}[];
	edges?: { id: string; from: string; to: string }[];
}

export interface SessionInfo {
	sub: string;
	name: string;
	email: string;
	/** The platform project's roles the person holds. */
	roles: string[];
	/** What they can do: the names (`operationId`) of the routes that answer them. */
	can: string[];
	csrf: string;
	/** The member site's origin, where a listing's own page is. */
	gongzzang: string;
	/** The public API's origin, where a listing's photos are shown from. */
	photos: string;
	/** How long the session still lives. */
	ends_in_seconds: number;
}

/** A response the platform refused, with its message for the screen. */
export class ApiError extends Error {
	constructor(
		readonly status: number,
		message: string,
		/** Why, as the API's own code. */
		readonly reason?: string,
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
			code?: string;
			violations?: { detail: string }[];
		};
		const told = [
			body.detail,
			...(body.violations ?? []).map((each) => each.detail),
		];
		return new ApiError(
			response.status,
			body.error ?? (body.detail ? told.join(" ") : text),
			body.code,
		);
	} catch {
		return new ApiError(response.status, text || response.statusText);
	}
}

/** `path` with the values of `asked` that are there. */
function withQuery(
	path: string,
	asked: Record<string, string | undefined>,
): string {
	const query = new URLSearchParams();
	for (const [name, value] of Object.entries(asked))
		if (value) query.set(name, value);
	return query.size > 0 ? `${path}?${query}` : path;
}

export class DawneerClient {
	/** The key of each write whose answer never came, so that asking it again does it once. */
	private readonly unanswered = new Map<string, string>();

	constructor(
		private readonly session: SessionInfo,
		private readonly fetchImpl: Fetch = browserFetch,
	) {}

	private async call<T>(
		path: string,
		init: RequestInit & { idempotencyKey?: string } = {},
		api:
			| "foundation"
			| "data-catalog"
			| "listing"
			| "member"
			| "identity"
			| "documents" = "foundation",
	): Promise<T> {
		const headers = new Headers(init.headers);
		const method = init.method ?? "GET";
		if (method !== "GET") {
			headers.set("x-csrf", this.session.csrf);
			if (!headers.has("content-type"))
				headers.set("content-type", "application/json");
		}
		// One whose answer was lost on the way is sent again and done once.
		if (method === "POST")
			headers.set("idempotency-key", init.idempotencyKey ?? crypto.randomUUID());
		const response = await asked(headers, () =>
			this.fetchImpl(`/api/${api}/${path}`, {
				...init,
				method,
				headers,
				credentials: "same-origin",
			}),
		);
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

	/** Every industrial complex, from the published list. */
	async complexes(): Promise<Complex[]> {
		const index: PublishedDocuments["ComplexIndex"] = await this.call(
			"industrial-complexes/index/current.json",
			{},
			"documents",
		);
		return index.complexes;
	}

	/** One complex's document, whose key its line of the list names and which never changes under it. */
	async complexProfile(key: string): Promise<ComplexProfile> {
		const profile: PublishedDocuments["ComplexProfile"] = await this.call(
			key.replace(/^serving\/industrial_complex\//, "industrial-complexes/"),
			{},
			"documents",
		);
		return profile.attributes;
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

	/** Every source's state as last judged, and whether that is recent. */
	dataStatus(): Promise<DataStatus> {
		return this.call("data-status", {}, "data-catalog");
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

	/** The pipeline graph: every dataset and what feeds it. */
	pipelineGraph(): Promise<PipelineGraph> {
		return this.call("pipeline-graph");
	}

	/** Listings waiting for review, the longest waiting first. */
	staffListings(after?: string): Promise<ListingPage> {
		const query = after ? `?${new URLSearchParams({ page_token: after })}` : "";
		return this.call(`staff/listings${query}`, {}, "listing");
	}

	/** Reports waiting for a decision, oldest first. */
	staffReports(after?: string): Promise<ReportPage> {
		const query = after ? `?${new URLSearchParams({ page_token: after })}` : "";
		return this.call(`staff/reports${query}`, {}, "listing");
	}

	/** One listing, whatever its state, with everything staff decide on. */
	staffListingCase(listingId: string): Promise<ListingCase> {
		return this.call(
			`staff/cases/listing/${encodeURIComponent(listingId)}`,
			{},
			"listing",
		);
	}

	/** Decides on what was seen; 409 `case_changed` when it moved. The answer is the case as it now stands. */
	decideListingCase(
		listingId: string,
		decision: ListingDecision,
	): Promise<ListingCase> {
		return this.call(
			`staff/cases/listing/${encodeURIComponent(listingId)}`,
			{ method: "POST", body: JSON.stringify(decision) },
			"listing",
		);
	}

	/** Every terms version the member service published, the latest effective date first (announced ones too). */
	termsVersions(): Promise<ConsentTermsRow[]> {
		return this.call("terms/versions", {}, "member");
	}

	/** One published version with its wording. */
	termsVersion(termsId: string): Promise<ConsentTerms> {
		return this.call(
			`terms/versions/${encodeURIComponent(termsId)}`,
			{},
			"member",
		);
	}

	/** Every terms draft, newest first, with its latest revision and decision. */
	termsDrafts(): Promise<TermsDraftRow[]> {
		return this.call("staff/terms", {}, "member");
	}

	/** One draft's latest revision with its wording. */
	termsDraft(draftId: string): Promise<TermsDraft> {
		return this.call(
			`staff/terms/${encodeURIComponent(draftId)}`,
			{},
			"member",
		);
	}

	/** Starts a draft with its first revision. */
	newTermsDraft(version: ConsentTerms): Promise<TermsDraft> {
		return this.call(
			"staff/terms",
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
			`staff/terms/${encodeURIComponent(draftId)}/revisions`,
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
			`staff/terms/${encodeURIComponent(draftId)}/decision`,
			{ method: "POST", body: JSON.stringify(decision) },
			"member",
		);
	}

	/** The members whose contact holds the e-mail address or phone number (the lookup is audited as the staff's). */
	staffLookupMember(contact: string): Promise<FoundMember[]> {
		return this.call(
			"staff/members/lookup",
			{ method: "POST", body: JSON.stringify({ contact }) },
			"member",
		);
	}

	/** The offices and businesses a member is in, and those they were in. */
	staffMemberships(memberId: string): Promise<StaffMemberships> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/memberships`,
			{},
			"member",
		);
	}

	/** Puts a member in an office or a business on the documents the staff checked; an ended place stands again. */
	staffPlaceMember(
		memberId: string,
		placement: StaffPlacement,
	): Promise<StaffMembership> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/memberships`,
			{ method: "POST", body: JSON.stringify(placement) },
			"member",
		);
	}

	/** Ends a member's place, with the memo of why. */
	staffEndMembership(
		memberId: string,
		organizationId: string,
		note: string,
	): Promise<void> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/memberships/${encodeURIComponent(organizationId)}/end`,
			{ method: "POST", body: JSON.stringify({ note }) },
			"member",
		);
	}

	/** The roster's offices with a registration number, however its spaces and dashes are typed. */
	staffBrokerOffices(
		registrationNumber: string,
	): Promise<RosterBrokerOffice[]> {
		const query = new URLSearchParams({
			registration_number: registrationNumber,
		});
		return this.call(`staff/broker-offices?${query}`, {}, "member");
	}

	/** Suspends a member, or changes the end and the rule of one suspended already. */
	staffSuspendMember(
		memberId: string,
		suspension: NewSuspension,
	): Promise<void> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/suspension`,
			{ method: "POST", body: JSON.stringify(suspension) },
			"member",
		);
	}

	/** Lifts a member's suspension, with the memo of why. */
	staffEndSuspension(memberId: string, note: string): Promise<void> {
		return this.call(
			`staff/members/${encodeURIComponent(memberId)}/suspension/end`,
			{ method: "POST", body: JSON.stringify({ note }) },
			"member",
		);
	}

	/** Every document of a member's, newest first, each opened as [`staffDocument`] opens one. */
	staffMemberDocuments(memberId: string): Promise<StaffDocument[]> {
		return this.every(
			`staff/members/${encodeURIComponent(memberId)}/documents`,
		);
	}

	/** The documents a direct listing's lister put on it, newest first, compared with this listing alone. Opening its
	 * title deed here is what lets it be published. */
	staffListingOwnership(listingId: string): Promise<StaffDocument[]> {
		return this.every(
			`staff/listings/${encodeURIComponent(listingId)}/ownership`,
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

	/** Paints `regions` over a document, for good; none when the document that waits shows nothing to paint. */
	staffMaskDocument(
		documentId: string,
		regions: PageRegion[],
	): Promise<StaffDocument> {
		return this.call(
			`staff/documents/${encodeURIComponent(documentId)}/mask`,
			{ method: "POST", body: JSON.stringify({ regions }) },
			"member",
		);
	}

	/** Has a document read again; what was decided on it stays. */
	staffReadDocumentAgain(documentId: string): Promise<StaffDocumentRow> {
		return this.call(
			`staff/documents/${encodeURIComponent(documentId)}/reading`,
			{ method: "POST" },
			"member",
		);
	}

	/** One page of the claims in `state`: those waiting oldest first, the others newest first. */
	staffClaims(
		state: StaffClaimRow["state"],
		pageToken?: string,
	): Promise<StaffClaimPage> {
		const query = new URLSearchParams({ state });
		if (pageToken) query.set("page_token", pageToken);
		return this.call(`staff/claims?${query}`, {}, "member");
	}

	/** One claim; each look is audited. */
	staffClaim(claimId: string): Promise<StaffClaim> {
		return this.call(
			`staff/claims/${encodeURIComponent(claimId)}`,
			{},
			"member",
		);
	}

	/** Asks the tax office of a waiting claim's earlier representatives again. */
	staffAskRepresentatives(claimId: string): Promise<StaffClaim> {
		return this.call(
			`staff/claims/${encodeURIComponent(claimId)}/ask-representatives`,
			{ method: "POST" },
			"member",
		);
	}

	/** Decides a claim that waits, once. */
	staffDecideClaim(
		claimId: string,
		decision: StaffDecision,
	): Promise<StaffClaim> {
		return this.call(
			`staff/claims/${encodeURIComponent(claimId)}`,
			{ method: "POST", body: JSON.stringify(decision) },
			"member",
		);
	}

	/** The members' requests for help buying: those whose day to call has come, then the longest waiting. */
	deals(filter: {
		side?: DealRow["side"] | undefined;
		status?: DealRow["status"] | undefined;
		region?: string | undefined;
		assigned?: "me" | "nobody" | undefined;
		after?: string | undefined;
	}): Promise<Page<DealRow>> {
		const { after, ...rest } = filter;
		return this.call(
			withQuery("staff/deal-requests", { ...rest, page_token: after }),
			{},
			"member",
		);
	}

	/** One request, what was sent for it and what was done. Every look goes on the audit record. */
	deal(id: string): Promise<Deal> {
		return this.call(
			`staff/deal-requests/${encodeURIComponent(id)}`,
			{},
			"member",
		);
	}

	/** The listings that may be sent for a request, newest first. */
	dealCandidates(
		id: string,
		filter: {
			match: "all" | "region";
			handled_by?: DealCard["handled_by"] | undefined;
			after?: string | undefined;
		},
	): Promise<Page<DealCandidate>> {
		const { after, ...rest } = filter;
		return this.call(
			withQuery(`staff/deal-requests/${encodeURIComponent(id)}/listings`, {
				...rest,
				page_token: after,
			}),
			{},
			"member",
		);
	}

	/** The member's name and phone. Every look goes on the audit record. */
	dealContact(id: string): Promise<DealContact> {
		return this.call(
			`staff/deal-requests/${encodeURIComponent(id)}/contact`,
			{ method: "POST" },
			"member",
		);
	}

	/** The name and phone number of who offers a listing the member left to us, when they agreed to it. Each look is written down. */
	sellerContact(id: string, listingId: string): Promise<DealContact> {
		return this.call(
			`staff/deal-requests/${encodeURIComponent(id)}/seller-contact`,
			{ method: "POST", body: JSON.stringify({ listing_id: listingId }) },
			"member",
		);
	}

	/** Writes to who offers such a listing, in the conversation they already have or a new one. */
	writeToSeller(
		id: string,
		listingId: string,
		text: string,
	): Promise<MemberComponents["schemas"]["StartedConversation"]> {
		return this.once(
			`staff/deal-requests/${encodeURIComponent(id)}/seller-conversation`,
			{ listing_id: listingId, text },
		);
	}

	sendDealListing(id: string, listingId: string): Promise<Deal> {
		return this.once(`staff/deal-requests/${encodeURIComponent(id)}/sends`, {
			listing_id: listingId,
		});
	}

	/** Writes down what an agent did, decided on `version`. */
	recordDealStep(
		id: string,
		version: number,
		what: DealWork,
		memo?: string,
	): Promise<Deal> {
		return this.once(
			`staff/deal-requests/${encodeURIComponent(id)}/steps`,
			{ what, ...(memo ? { memo } : {}) },
			{ "if-match": `"${version}"` },
		);
	}

	/** The listings the brokerage holds under a contract, the nearest end first. */
	heldListings(after?: string): Promise<Page<HeldListing>> {
		return this.call(
			withQuery("staff/listings-under-contract", { page_token: after }),
			{},
			"member",
		);
	}

	/** Passes a seller's listing to the brokerage for the days of their contract, or writes those days again. */
	entrustListing(
		listingId: string,
		version: number,
		contract: ListingSchemas["NewContract"],
	): Promise<unknown> {
		return this.call(
			`staff/listings/${encodeURIComponent(listingId)}/entrust`,
			{
				method: "POST",
				body: JSON.stringify(contract),
				headers: { "if-match": `"${version}"` },
			},
			"listing",
		);
	}

	/** Gives a held listing back to its seller before the contract ends. */
	releaseListing(listingId: string, version: number): Promise<unknown> {
		return this.call(
			`staff/listings/${encodeURIComponent(listingId)}/release`,
			{ method: "POST", headers: { "if-match": `"${version}"` } },
			"listing",
		);
	}

	/** The brokerage's conversations in which something was written, the newest first. Every look goes on the audit record. */
	conversations(filter: {
		unread?: boolean;
		mine?: boolean;
		/** What the other side's name, the listing's address or the request's number holds. */
		q?: string | undefined;
		after?: string | undefined;
	}): Promise<Page<Conversation>> {
		return this.call(
			withQuery("staff/conversations", {
				unread: filter.unread ? "true" : undefined,
				mine: filter.mine ? "true" : undefined,
				q: filter.q,
				page_token: filter.after,
			}),
			{},
			"member",
		);
	}

	/** One conversation, as the list has it. */
	conversation(id: string): Promise<Conversation> {
		return this.call(
			`staff/conversations/${encodeURIComponent(id)}`,
			{},
			"member",
		);
	}

	/** Up to 50 messages: those after a number, those before one, or the newest. */
	conversationMessages(
		id: string,
		at: { after?: number | undefined; before?: number | undefined },
	): Promise<ConversationMessages> {
		return this.call(
			withQuery(`staff/conversations/${encodeURIComponent(id)}/messages`, {
				after: at.after?.toString(),
				before: at.before?.toString(),
			}),
			{},
			"member",
		);
	}

	/** Writes a message once, however often it is asked with the same key. */
	sendMessage(
		id: string,
		key: string,
		text: string,
		/** The number of the message it answers. */
		replyTo?: number,
		photoIds?: string[],
	): Promise<ConversationMessage> {
		return this.call(
			`staff/conversations/${encodeURIComponent(id)}/messages`,
			{
				method: "POST",
				body: JSON.stringify({
					text,
					reply_to: replyTo,
					photo_ids: photoIds,
				}),
				idempotencyKey: key,
			},
			"member",
		);
	}

	/** Uploads a photo to send with a message; until then nobody sees it. */
	uploadConversationPhoto(
		id: string,
		photo: Blob,
	): Promise<ConversationMessage["photos"][number]> {
		return this.call(
			`staff/conversations/${encodeURIComponent(id)}/photos`,
			{ method: "POST", body: photo, headers: { "content-type": photo.type } },
			"member",
		);
	}

	/** The newest 50 messages whose words hold these. */
	searchMessages(
		id: string,
		words: string,
	): Promise<MemberComponents["schemas"]["FoundMessages"]> {
		return this.call(
			withQuery(
				`staff/conversations/${encodeURIComponent(id)}/messages/search`,
				{ q: words },
			),
			{},
			"member",
		);
	}

	/** What the asker often writes. */
	savedReplies(): Promise<SavedReplies> {
		return this.call("staff/saved-replies", {}, "member");
	}

	/** Puts these in place of the whole list. */
	changeSavedReplies(texts: string[]): Promise<SavedReplies> {
		return this.call(
			"staff/saved-replies",
			{ method: "PUT", body: JSON.stringify({ texts }) },
			"member",
		);
	}

	/** Takes back a message the asker wrote, for both sides, within a day. */
	takeBackMessage(id: string, number: number): Promise<void> {
		return this.call(
			`staff/conversations/${encodeURIComponent(id)}/messages/${number}`,
			{ method: "DELETE" },
			"member",
		);
	}

	/** Proposes a visit; the other side is asked. */
	proposeVisit(
		id: string,
		visit: { starts_at: string; place: string },
	): Promise<ConversationMessage> {
		return this.once(
			`staff/conversations/${encodeURIComponent(id)}/visits`,
			visit,
		);
	}

	/** Agrees to the other side's proposal, or calls off a visit or a proposal of either side. */
	answerVisit(
		id: string,
		number: number,
		answer: "agree" | "cancel",
	): Promise<Conversation> {
		return this.call(
			`staff/conversations/${encodeURIComponent(id)}/visits/${number}/${answer}`,
			{ method: "POST" },
			"member",
		);
	}

	/** What tells a screen that conversations change (`text/event-stream`), `since` a query of what it heard to. */
	conversationNews(since: string, signal: AbortSignal): Promise<Response> {
		return this.fetchImpl(`/api/member/staff/stream${since}`, { signal });
	}

	/** Where a photo of a conversation is. Every look at a large one goes on the audit record. */
	conversationPhoto(id: string, photo: string, size: "small" | "large"): string {
		return `/api/member/staff/conversations/${encodeURIComponent(id)}/photos/${encodeURIComponent(photo)}?size=${size}`;
	}

	/** Reported messages waiting for a decision, oldest first. */
	talkReports(after?: string): Promise<Page<ConversationReport>> {
		return this.call(
			withQuery("staff/conversation-reports", { page_token: after }),
			{},
			"member",
		);
	}

	/** One report with what was written around it. Every look goes on the audit record. */
	talkReport(id: string): Promise<ConversationReportCase> {
		return this.call(
			`staff/conversation-reports/${encodeURIComponent(id)}`,
			{},
			"member",
		);
	}

	/** Where a photo of a report's messages is. Every look at a large one goes on the audit record. */
	talkReportPhoto(id: string, photo: string, size: "small" | "large"): string {
		return `/api/member/staff/conversation-reports/${encodeURIComponent(id)}/photos/${encodeURIComponent(photo)}?size=${size}`;
	}

	/** Decides a report, once. Nobody is told. */
	decideTalkReport(
		id: string,
		decision: ConversationReportVerdict,
	): Promise<ConversationReport> {
		return this.call(
			`staff/conversation-reports/${encodeURIComponent(id)}/decision`,
			{ method: "POST", body: JSON.stringify({ decision }) },
			"member",
		);
	}

	/** Says that the brokerage read up to a message. */
	readConversation(id: string, number: number): Promise<void> {
		return this.call(
			`staff/conversations/${encodeURIComponent(id)}/read`,
			{ method: "POST", body: JSON.stringify({ number }) },
			"member",
		);
	}

	/** Says that an agent types in a conversation. Its member is not told which. */
	sayTyping(id: string): Promise<void> {
		return this.call(`staff/conversations/${encodeURIComponent(id)}/typing`, { method: "POST" }, "member");
	}

	/** Every item of the member service's list at `path`, a page after a page. */
	private async every<T>(path: string): Promise<T[]> {
		const items: T[] = [];
		let next: string | null = null;
		do {
			const query: string = next
				? `?${new URLSearchParams({ page_token: next })}`
				: "";
			const page: { items: T[]; next_page_token: string | null } =
				await this.call(`${path}${query}`, {}, "member");
			items.push(...page.items);
			next = page.next_page_token;
		} while (next);
		return items;
	}

	/** A write of the member API that asking again, while no answer came, does once. */
	private async once<T>(
		path: string,
		body: unknown,
		headers: Record<string, string> = {},
	): Promise<T> {
		const write = JSON.stringify([path, body, headers]);
		const key = this.unanswered.get(write) ?? crypto.randomUUID();
		this.unanswered.set(write, key);
		try {
			const answer = await this.call<T>(
				path,
				{
					method: "POST",
					body: JSON.stringify(body),
					headers,
					idempotencyKey: key,
				},
				"member",
			);
			this.unanswered.delete(write);
			return answer;
		} catch (error) {
			if (error instanceof ApiError && error.status < 500)
				this.unanswered.delete(write);
			throw error;
		}
	}

	/** The regions that 10-digit legal-dong codes stand for today; at most 200 codes. */
	async regions(codes: readonly string[]): Promise<FoundRegion[]> {
		const { found } = await this.call<{ found: FoundRegion[] }>(
			withQuery("regions:lookup", { codes: codes.join(",") }),
			{},
			"listing",
		);
		return found;
	}

	/** The names of the staff with these sign-in numbers, those let go too; at most 100 numbers. */
	async staffNames(
		ids: readonly string[],
	): Promise<{ user_id: string; name: string }[]> {
		const { items } = await this.call<{
			items: { user_id: string; name: string }[];
		}>(withQuery("staff-names", { ids: ids.join(",") }), {}, "identity");
		return items;
	}

	/** Every staff member's account, and the roles there are. */
	staffAccounts(): Promise<StaffSchemas["StaffAccounts"]> {
		return this.call("staff-accounts", {}, "identity");
	}

	/** Invites a person, does what an earlier invitation left undone, or takes one let go back in. */
	inviteStaff(invited: {
		email: string;
		name: string;
		roles: string[];
		reason: string;
	}): Promise<StaffInvited> {
		return this.call(
			"staff-accounts",
			{ method: "POST", body: JSON.stringify(oneLined(invited)) },
			"identity",
		);
	}

	/** Sets every role a staff member holds, decided on `revision`. */
	setStaffRoles(
		userId: string,
		change: { roles: string[]; revision: string; reason: string },
	): Promise<StaffAccount> {
		return this.call(
			`staff-accounts/${encodeURIComponent(userId)}/roles`,
			{ method: "PUT", body: JSON.stringify(oneLined(change)) },
			"identity",
		);
	}

	/** How many requests that go on each staff member has; who has none is not there. */
	dealAssignees(): Promise<MemberComponents["schemas"]["DealAssignee"][]> {
		return this.call("staff/deal-requests/assignees", {}, "member");
	}

	/** Leaves the requests a staff member has to no one, for another to take. Asking again is harmless. */
	releaseDeals(
		userId: string,
	): Promise<MemberComponents["schemas"]["DealsReleased"]> {
		return this.call(
			`staff/deal-assignees/${encodeURIComponent(userId)}/release`,
			{ method: "POST" },
			"member",
		);
	}

	/** Gives a staff member another name; their tokens carry it from the next one on. */
	renameStaff(
		userId: string,
		name: string,
		reason: string,
	): Promise<StaffAccount> {
		return this.call(
			`staff-accounts/${encodeURIComponent(userId)}/name`,
			{ method: "PUT", body: JSON.stringify(oneLined({ name, reason })) },
			"identity",
		);
	}

	/** Lets a staff member go: their roles and their sign-in end. */
	deactivateStaff(userId: string, reason: string): Promise<StaffAccount> {
		return this.call(
			`staff-accounts/${encodeURIComponent(userId)}/deactivate`,
			{ method: "POST", body: JSON.stringify(oneLined({ reason })) },
			"identity",
		);
	}

	/** Makes a link with which a staff member sets a new password; it signs them out. */
	staffPasswordLink(userId: string, reason: string): Promise<StaffSchemas["PasswordLinkResponse"]> {
		return this.call(
			`staff-accounts/${encodeURIComponent(userId)}/password-link`,
			{ method: "POST", body: JSON.stringify(oneLined({ reason })) },
			"identity",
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

/** The staff service takes a reason of one line; staff may write it on several. */
const oneLined = <T extends { reason: string }>(change: T): T => ({
	...change,
	reason: change.reason.trim().replace(/\s+/g, " "),
});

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

/** Ends the session and returns where to send the browser. */
export async function signOut(
	session: SessionInfo,
	fetchImpl: Fetch = browserFetch,
): Promise<string> {
	const response = await fetchImpl("/auth/logout", {
		method: "POST",
		headers: { "x-csrf": session.csrf },
		credentials: "same-origin",
	});
	const body = (await response.json().catch(() => ({}))) as {
		end_session_url?: string | null;
	};
	return body.end_session_url ?? "/";
}

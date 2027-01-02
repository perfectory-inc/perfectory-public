import { describe, expect, it } from "vitest";

import { DawneerClient, type Fetch, type SessionInfo } from "./client";
import relayed from "./relayed-routes.json";

const SESSION: SessionInfo = {
	sub: "1",
	name: "Synthetic",
	email: "s@example.test",
	roles: [],
	can: [],
	csrf: "csrf-value",
	gongzzang: "https://site.example.test",
	photos: "https://api.example.test",
	ends_in_seconds: 1800,
};
const ID = "00000000-0000-5000-8000-000000000001";
const ACCOUNT = "123456789012345678";
const LANE = "admin_boundary_release";
const MAIL = "abc123";
const TERMS = "terms-2999-01";

type Route = { method: string; api: string; path: string };
const key = (r: Route) => `${r.method} ${r.api} ${r.path}`;

/** One call of every client method, with synthetic arguments. */
const CALLS: Record<string, (client: DawneerClient) => unknown> = {
	listItems: (c) => c.listItems({}),
	getItem: (c) => c.getItem(ID),
	claim: (c) => c.claim(ID),
	release: (c) => c.release(ID),
	dryRun: (c) => c.dryRun(ID, {} as never),
	dataStatus: (client) => client.dataStatus(),
	decide: (c) => c.decide(ID, {} as never, "key"),
	complexes: (c) => c.complexes(),
	catalogEntity: (c) => c.catalogEntity("urn:li:dataset:synthetic"),
	lanes: (c) => c.lanes(),
	runLaneNow: (c) => c.runLaneNow(LANE, {} as never),
	pipelineGraph: (c) => c.pipelineGraph(),
	complexProfile: (c) => c.complexProfile(`serving/industrial_complex/profile/${ID}.json`),
	rule: (c) => c.rule(ID, {} as never),
	auditEvents: (c) => c.auditEvents(new URLSearchParams()),
	auditImportStatus: (c) => c.auditImportStatus(),
	exportAudit: (c) => c.exportAudit(new URLSearchParams()),
	staffListings: (c) => c.staffListings(),
	staffReports: (c) => c.staffReports(),
	staffListingCase: (c) => c.staffListingCase(ID),
	decideListingCase: (c) => c.decideListingCase(ID, {} as never),
	termsVersions: (c) => c.termsVersions(),
	termsVersion: (c) => c.termsVersion(TERMS),
	termsDrafts: (c) => c.termsDrafts(),
	termsDraft: (c) => c.termsDraft(ID),
	newTermsDraft: (c) => c.newTermsDraft({} as never),
	reviseTermsDraft: (c) => c.reviseTermsDraft(ID, {} as never),
	decideTermsDraft: (c) => c.decideTermsDraft(ID, {} as never),
	staffLookupMember: (c) => c.staffLookupMember("010-0000-0000"),
	staffMemberships: (c) => c.staffMemberships(ID),
	staffPlaceMember: (c) => c.staffPlaceMember(ID, {} as never),
	staffEndMembership: (c) => c.staffEndMembership(ID, ID, "x"),
	staffBrokerOffices: (c) => c.staffBrokerOffices("99999-2026-00001"),
	staffSuspendMember: (c) => c.staffSuspendMember(ID, {} as never),
	staffEndSuspension: (c) => c.staffEndSuspension(ID, "x"),
	staffMemberDocuments: (c) => c.staffMemberDocuments(ID),
	staffListingOwnership: (c) => c.staffListingOwnership(ID),
	staffDocuments: (c) => c.staffDocuments({}),
	staffDocument: (c) => c.staffDocument(ID),
	staffMaskDocument: (c) => c.staffMaskDocument(ID, []),
	staffReadDocumentAgain: (c) => c.staffReadDocumentAgain(ID),
	staffClaims: (c) => c.staffClaims("waiting"),
	staffClaim: (c) => c.staffClaim(ID),
	staffAskRepresentatives: (c) => c.staffAskRepresentatives(ID),
	staffDecideClaim: (c) => c.staffDecideClaim(ID, {} as never),
	staffInquiries: (c) => c.staffInquiries(),
	staffInquiry: (c) => c.staffInquiry(MAIL),
	deals: (c) => c.deals({}),
	dealAssignees: (c) => c.dealAssignees(),
	releaseDeals: (c) => c.releaseDeals(ACCOUNT),
	deal: (c) => c.deal(ID),
	dealCandidates: (c) => c.dealCandidates(ID, { match: "all" }),
	dealContact: (c) => c.dealContact(ID),
	sellerContact: (c) => c.sellerContact(ID, ID),
	writeToSeller: (c) => c.writeToSeller(ID, ID, "x"),
	sendDealListing: (c) => c.sendDealListing(ID, ID),
	recordDealStep: (c) => c.recordDealStep(ID, 1, { kind: "memo" }, "x"),
	heldListings: (c) => c.heldListings(),
	entrustListing: (c) => c.entrustListing(ID, 1, {} as never),
	releaseListing: (c) => c.releaseListing(ID, 1),
	conversations: (c) => c.conversations({}),
	conversation: (c) => c.conversation(ID),
	conversationMessages: (c) => c.conversationMessages(ID, {}),
	sendMessage: (c) => c.sendMessage(ID, ID, "x"),
	uploadConversationPhoto: (c) => c.uploadConversationPhoto(ID, new Blob()),
	searchMessages: (c) => c.searchMessages(ID, "x"),
	savedReplies: (c) => c.savedReplies(),
	changeSavedReplies: (c) => c.changeSavedReplies([]),
	readConversation: (c) => c.readConversation(ID, 1),
	sayTyping: (c) => c.sayTyping(ID),
	takeBackMessage: (c) => c.takeBackMessage(ID, 1),
	proposeVisit: (c) => c.proposeVisit(ID, { starts_at: "", place: "x" }),
	answerVisit: async (c) => {
		await c.answerVisit(ID, 1, "agree");
		await c.answerVisit(ID, 1, "cancel");
	},
	conversationNews: (c) => c.conversationNews("", new AbortController().signal),
	conversationPhoto: (c) => c.conversationPhoto(ID, ID, "small"),
	talkReports: (c) => c.talkReports(),
	talkReport: (c) => c.talkReport(ID),
	talkReportPhoto: (c) => c.talkReportPhoto(ID, ID, "small"),
	decideTalkReport: (c) => c.decideTalkReport(ID, "acted"),
	regions: (c) => c.regions(["9999900000"]),
	staffNames: (c) => c.staffNames([ACCOUNT]),
	staffAccounts: (c) => c.staffAccounts(),
	inviteStaff: (c) =>
		c.inviteStaff({ email: "x", name: "x", roles: [], reason: "x" }),
	setStaffRoles: (c) =>
		c.setStaffRoles(ACCOUNT, { roles: [], revision: "on:", reason: "x" }),
	renameStaff: (c) => c.renameStaff(ACCOUNT, "x", "x"),
	deactivateStaff: (c) => c.deactivateStaff(ACCOUNT, "x"),
	staffPasswordLink: (c) => c.staffPasswordLink(ACCOUNT, "x"),
};

describe("relayed routes", () => {
	it("lists exactly the routes the client calls", async () => {
		const asked: Route[] = [];
		const fetchImpl: Fetch = async (url, init) => {
			const match = /^\/api\/([^/]+)\/([^?]*)/.exec(String(url));
			asked.push({
				method: init?.method ?? "GET",
				api: match?.[1] ?? "",
				path: (match?.[2] ?? "")
					.replaceAll(ID, "{uuid}")
					.replace(ACCOUNT, "{account}")
					.replace(LANE, "{lane}")
					.replace(MAIL, "{mail}")
					.replace(TERMS, "{terms}")
					.replace(/\/1(?=\/|$)/, "/{number}"),
			});
			return new Response('{"items":[]}', {
				status: 200,
				headers: { "content-type": "application/json" },
			});
		};
		const client = new DawneerClient(SESSION, fetchImpl);

		const methods = Object.getOwnPropertyNames(DawneerClient.prototype).filter(
			(name) => !["constructor", "call", "every", "once"].includes(name),
		);
		expect(
			Object.keys(CALLS).sort(),
			"a new client method needs a line in CALLS",
		).toEqual(methods.sort());
		for (const call of Object.values(CALLS)) {
			const answer = await call(client);
			// An address the browser itself reads, such as a picture's.
			if (typeof answer === "string") await fetchImpl(answer);
		}

		expect([...new Set(asked.map(key))].sort()).toEqual(
			relayed.routes.map(key).sort(),
		);
	});
});

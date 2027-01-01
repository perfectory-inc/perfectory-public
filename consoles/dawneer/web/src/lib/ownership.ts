// Who agreed to a direct listing: each owner of its title deed, and the papers another owner may have agreed by.
import type { Owner as OwnerAgreed } from "@perfectory/platform/listing";
import type { StaffDocument } from "@perfectory/platform/member";
import { KIND_LABEL } from "./documents";

const read = (document: StaffDocument, name: string): string[] =>
	document.fields.flatMap(({ field, text }) =>
		field === name && text ? [text] : [],
	);

/** The owners read off the title deeds, as the member API counts them: a name on two deeds (the land's and the
 * building's) is one owner, twice on one deed two. */
export function ownersRead(documents: readonly StaffDocument[]): string[] {
	const most = new Map<string, string[]>();
	for (const document of documents) {
		if (document.kind !== "title_deed") continue;
		const named = new Map<string, string[]>();
		for (const name of read(document, "owner")) {
			const key = name.replace(/\s/g, "");
			named.set(key, [...(named.get(key) ?? []), name]);
		}
		for (const [name, times] of named)
			if (times.length > (most.get(name)?.length ?? 0)) most.set(name, times);
	}
	return [...most.values()].flat();
}

/** Whether fewer owners are named than were read, or a title deed's owner was not read: the reviewer says why. */
export function needsReason(
	documents: readonly StaffDocument[],
	named: number,
): boolean {
	return (
		named < ownersRead(documents).length ||
		documents.some(
			(document) =>
				document.kind === "title_deed" && read(document, "owner").length === 0,
		)
	);
}

/** Each 위임장 with each 인감증명서 of the listing, by the names read off them. */
export function papersOfAnother(
	documents: readonly StaffDocument[],
): { agreed: OwnerAgreed; label: string }[] {
	const of = (kind: StaffDocument["kind"], field: string) =>
		documents
			.filter((document) => document.kind === kind)
			.map((document, at) => ({
				id: document.document_id,
				label: `${KIND_LABEL[kind]} ${at + 1} (${read(document, field).join(", ") || "이름을 못 읽음"})`,
			}));
	const certificates = of("seal_certificate", "name");
	return of("power_of_attorney", "principal").flatMap((power) =>
		certificates.map((certificate) => ({
			agreed: {
				power_of_attorney: power.id,
				seal_certificate: certificate.id,
			},
			label: `${power.label} + ${certificate.label}`,
		})),
	);
}

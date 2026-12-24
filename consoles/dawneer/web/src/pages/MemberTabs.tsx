const TABS = [
	{ id: "claims", href: "#/claims", label: "신청" },
	{ id: "members", href: "#/members", label: "회원의 소속" },
] as const;

/** The two screens of the 회원·신청 menu, the one shown as the page's title. */
export function MemberTabs({
	current,
}: {
	current: (typeof TABS)[number]["id"];
}) {
	return (
		<div className="flex items-baseline gap-4">
			{TABS.map((tab) =>
				tab.id === current ? (
					<h1 key={tab.id} className="text-xl font-semibold">
						{tab.label}
					</h1>
				) : (
					<a
						key={tab.id}
						href={tab.href}
						className="text-sm text-blue-700 hover:underline"
					>
						{tab.label}
					</a>
				),
			)}
		</div>
	);
}

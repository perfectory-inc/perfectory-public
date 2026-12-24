/** @jsxImportSource @perfectory/ui */
import { Stack, Text, TextButton } from "@perfectory/ui";

const TABS = [
  { id: "claims", href: "#/claims", label: "인증 확인" },
  { id: "members", href: "#/members", label: "회원의 소속" },
] as const;

/** The two screens of the 회원·인증 menu, the one shown as the page's title. */
export function MemberTabs({ current }: { current: (typeof TABS)[number]["id"] }) {
  return (
    <Stack row gap="16">
      {TABS.map((tab) =>
        tab.id === current ? (
          <Text key={tab.id} as="h1" typography="title">
            {tab.label}
          </Text>
        ) : (
          <Text key={tab.id} typography="body">
            <TextButton href={tab.href} color="neutral">
              {tab.label}
            </TextButton>
          </Text>
        ),
      )}
    </Stack>
  );
}

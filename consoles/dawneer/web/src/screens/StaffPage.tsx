/** @jsxImportSource @perfectory/ui */
import { formatTime } from "@perfectory/korean";
import {
  Alert,
  Badge,
  Button,
  Card,
  Checkbox,
  ChipGroup,
  Dialog,
  InfoList,
  Stack,
  Table,
  Text,
  TextButton,
  TextField,
  toast,
} from "@perfectory/ui";
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { releaseDealAssignee } from "@perfectory/platform/member";
import { staffDealAssigneesOptions } from "@perfectory/platform/member/query";
import {
  changeStaffRoles,
  deactivateStaff,
  type InviteStaffResponse,
  inviteStaff,
  makeStaffPasswordLink,
  renameStaff,
  type StaffAccount,
  type StaffRole,
} from "@perfectory/platform/staff-accounts";
import { listStaffAccountsOptions } from "@perfectory/platform/staff-accounts/query";
import { useRead } from "@perfectory/ui/read";
import { ActDialog, ConfirmAction } from "../components/ConfirmAction";
import { readAgain, readNow } from "../lib/asks";
import { type Act, act } from "../lib/send";
import { accountRefusal, oneLined, undone } from "../lib/staffAccounts";
import { Screen } from "../parts/Screen";
import { Shown } from "../parts/Shown";

const REASON = { memo: "이유", memoHelp: "기록에 남습니다. 다른 사람이 부탁했으면 그 이름도 적어 주세요", memoMax: 300 };
const NAME_HELP = "의뢰 담당은 중개사 명부에 있는 이름 그대로 적어 주세요";

/** What the person is called; by their address until an administrator has written a name. */
const person = ({ name, email }: Pick<StaffAccount, "name" | "email">) => `${name ?? email} 직원`;

/** A link shown once: an invitation's, or a new password's. An invitation without one is for a password already set. */
type Link = { for: "invite" | "password"; who: string; link: string | null; until: string | null };

/** The staff's accounts and the roles each holds. Every change asks why, and the reason goes on the audit record. */
export function StaffPage() {
  const queries = useQueryClient();
  const read = useRead(listStaffAccountsOptions());
  const accounts = readNow(read);
  const roles = accounts?.roles ?? [];
  const asked = useRead(staffDealAssigneesOptions());
  const assignees = readNow(asked);
  /** How many requests the person has; nothing while it is not known. */
  const dealsOf = ({ user_id }: StaffAccount) =>
    assignees && (assignees.find(({ staff_id }) => staff_id === user_id)?.open ?? 0);
  const [turn, setTurn] = useState<{ account: StaffAccount; role: StaffRole; on: boolean }>();
  const [turning, setTurning] = useState(false);
  const [invited, setInvited] = useState<{ again: StaffAccount | null; at: number }>({ again: null, at: 0 });
  const [inviting, setInviting] = useState(false);
  const [shown, setShown] = useState<Link>();
  const [showing, setShowing] = useState(false);

  /** The accounts are read again whether an act was done, refused or only partly done. */
  const reread = () => readAgain(queries, "listStaffAccounts");
  const rereadDeals = () => readAgain(queries, "staffDealAssignees");
  /** After the person's right is gone. Should it not go through, the table still shows the requests with a button for them. */
  const releaseAfter = async (account: StaffAccount, done: string) => {
    try {
      const { released } = (await releaseDealAssignee({ path: { staff_id: account.user_id } })).data;
      toast(released > 0 ? `${done}. 의뢰 ${released}건이 「맡은 사람 없음」으로 돌아갔습니다` : done);
    } catch {
      toast(`${done}. 맡은 의뢰는 아직 돌려놓지 못했습니다`, { done: false });
    }
    await rereadDeals();
  };
  const invite = (again: StaffAccount | null) => {
    setInvited(({ at }) => ({ again, at: at + 1 }));
    setInviting(true);
  };
  const show = (link: Link) => {
    setShown(link);
    setShowing(true);
  };
  const flip = (account: StaffAccount, role: StaffRole, on: boolean) => {
    setTurn({ account, role, on });
    setTurning(true);
  };

  return (
    <Screen
      title="권한 설정"
      note="누가 누구에게 왜 주고 뺐는지 감사 기록에 남습니다."
      beside={
        <Button disabled={!accounts} onPress={() => invite(null)}>
          직원 초대
        </Button>
      }
    >
      <Card gap="16">
        <Shown read={read} waiting="직원을 불러오는 중" lost={{ title: "직원을 불러오지 못했습니다", why: accountRefusal }}>
          {({ items }) => (
            <Table
              label="직원과 권한"
              rows={items}
              rowKey={(account) => account.user_id}
              columns={[
                {
                  title: "직원",
                  rowHeader: true,
                  cell: (account) => (
                    <Stack gap="4" align="start">
                      <Stack row gap="8" align="center">
                        {account.name && <Text strong>{account.name}</Text>}
                        <Rename
                          key={account.name}
                          account={account}
                          onRename={(name, reason) =>
                            act(
                              renameStaff,
                              { path: { user_id: account.user_id }, body: oneLined({ name, reason }) },
                              {
                                done: () => {
                                  queries.removeQueries({ queryKey: ["staff-names"] });
                                  toast("이름을 저장했습니다");
                                },
                                reread,
                              },
                            )
                          }
                        />
                      </Stack>
                      <Text typography="caption" color="tertiary">
                        {account.email}
                      </Text>
                    </Stack>
                  ),
                },
                { title: "상태", nowrap: true, cell: (account) => <State state={account.state} /> },
                {
                  title: "권한",
                  wide: true,
                  drops: true,
                  cell: (account) =>
                    account.state === "inactive" ? (
                      <Text color="tertiary">권한 없음</Text>
                    ) : (
                      <Stack gap="4" align="start">
                        <Stack row gap="16" wrap>
                          {roles.map((role) => (
                            <Checkbox
                              key={role.key}
                              label={role.display}
                              checked={account.roles.includes(role.key)}
                              disabled={account.last_admin && role.key === "Admin" && account.roles.includes(role.key)}
                              onChange={(on) => flip(account, role, on)}
                            />
                          ))}
                        </Stack>
                        {account.last_admin && (
                          <Text typography="caption" color="tertiary">
                            마지막 관리자라 빼거나 내보낼 수 없습니다. 다른 관리자를 먼저 더하세요.
                          </Text>
                        )}
                      </Stack>
                    ),
                },
                {
                  title: "맡은 의뢰",
                  nowrap: true,
                  cell: (account) => {
                    const open = dealsOf(account);
                    if (open === undefined) return asked.match({ waiting: () => null, lost: () => <Text color="tertiary">불러오지 못함</Text>, read: () => null });
                    if (open === 0) return <Text color="tertiary">없음</Text>;
                    return (
                      <Stack gap="4" align="start">
                        {`${open}건`}
                        {(account.state === "inactive" || !account.roles.includes(AGENT)) && (
                          <ConfirmAction
                            size="s"
                            label="돌려놓기"
                            title={`${person(account)}이 맡은 의뢰를 돌려놓을까요?`}
                            effects={[
                              `의뢰 ${open}건이 「맡은 사람 없음」으로 돌아갑니다. 다른 담당자가 맡아야 합니다.`,
                              "지금 의뢰 담당이 아니라서 이 의뢰들을 이어서 볼 사람이 없습니다.",
                            ]}
                            onConfirm={() =>
                              act(
                                releaseDealAssignee,
                                { path: { staff_id: account.user_id } },
                                { done: ({ released }) => toast(`의뢰 ${released}건을 돌려놓았습니다`), reread: rereadDeals },
                              )
                            }
                            refusal={(error) => accountRefusal(error, { unanswered: "다시 눌러도 됩니다. 남은 것만 돌려놓습니다." })}
                          />
                        )}
                      </Stack>
                    );
                  },
                },
                {
                  title: "할 일",
                  untitled: true,
                  align: "end",
                  nowrap: true,
                  drops: true,
                  cell: (account) => (
                    <Stack row wrap gap="8" align="center">
                      {account.state !== "active" && (
                        <Button size="s" color="neutral" variant="weak" onPress={() => invite(account)}>
                          다시 초대하기
                        </Button>
                      )}
                      {account.state === "active" && (
                        <ConfirmAction
                          size="s"
                          label="비밀번호 다시 정하기"
                          title={`${person(account)}의 비밀번호 링크를 만들까요?`}
                          confirm="링크 만들기"
                          effects={[
                            "비밀번호를 잊은 직원이 새로 정하는 링크입니다. 새 비밀번호는 직원만 압니다.",
                            "한 시간 동안 쓸 수 있습니다. 메일은 가지 않으니 직접 전해 주세요.",
                            "앞에 만든 링크는 못 쓰게 됩니다.",
                            "이 직원은 모든 브라우저에서 로그아웃됩니다.",
                          ]}
                          {...REASON}
                          onConfirm={(reason) =>
                            act(
                              makeStaffPasswordLink,
                              { path: { user_id: account.user_id }, body: oneLined({ reason }) },
                              {
                                done: ({ link, expires_at }) => show({ for: "password", who: person(account), link, until: expires_at }),
                                reread,
                              },
                            )
                          }
                          refusal={accountRefusal}
                        />
                      )}
                      {!account.last_admin && account.state !== "inactive" && (
                        <ConfirmAction
                          size="s"
                          danger
                          label="내보내기"
                          title={`${person(account)}을 내보낼까요?`}
                          now={[
                            ["이메일", account.email],
                            ["권한", named(roles, account.roles)],
                          ]}
                          effects={[
                            "로그아웃되고, 다시 로그인할 수 없습니다.",
                            "더니어의 권한과 데이터 역할이 모두 지워집니다.",
                            returned(dealsOf(account), account),
                            "지금까지 한 일의 기록은 남습니다.",
                          ].filter(Boolean)}
                          {...REASON}
                          seen={account.revision}
                          onConfirm={(reason) =>
                            act(
                              deactivateStaff,
                              { path: { user_id: account.user_id }, body: oneLined({ reason }) },
                              { done: () => releaseAfter(account, `${person(account)}을 내보냈습니다`), reread },
                            )
                          }
                          refusal={(error) =>
                            accountRefusal(error, { unanswered: "일부만 됐을 수 있습니다. 다시 누르면 남은 것만 합니다." })
                          }
                        />
                      )}
                    </Stack>
                  ),
                },
              ]}
            />
          )}
        </Shown>
        {roles.some(({ key }) => key === AGENT) && (
          <Text as="p" typography="caption" color="tertiary">
            의뢰 담당은 플랫폼중개법인의 공인중개사에게만 줍니다. 매수자에게 매물을 보내는 일은 의뢰 담당만 합니다.
          </Text>
        )}
      </Card>

      {turn && (
        <ActDialog
          key={`${turn.account.user_id}/${turn.role.key}/${turn.on}/${turn.account.revision}`}
          open={turning}
          onClose={() => setTurning(false)}
          danger={!turn.on}
          title={
            turn.on
              ? `${person(turn.account)}에게 ${turn.role.display} 권한을 줄까요?`
              : `${person(turn.account)}의 ${turn.role.display} 권한을 뺄까요?`
          }
          confirm={turn.on ? "권한 주기" : "권한 빼기"}
          {...REASON}
          seen={accounts?.items.find(({ user_id }) => user_id === turn.account.user_id)?.revision}
          onConfirm={(reason) => {
            const { account, role, on } = turn;
            const kept = account.roles.filter((key) => key !== role.key);
            const done = on ? `${person(account)}에게 ${role.display} 권한을 줬습니다` : `${person(account)}의 ${role.display} 권한을 뺐습니다`;
            return act(
              changeStaffRoles,
              {
                path: { user_id: account.user_id },
                body: oneLined({ roles: on ? [...kept, role.key] : kept, revision: account.revision, reason }),
              },
              { done: () => (!on && role.key === AGENT ? releaseAfter(account, done) : toast(done)), reread },
            );
          }}
          refusal={(error) => accountRefusal(error, { unanswered: "바뀐 것은 없습니다. 잠시 뒤 다시 하세요." })}
        >
          {turn.role.key === "Admin" && turn.on && (
            <Alert>관리자는 다른 직원의 권한을 바꾸고 내보낼 수 있습니다.</Alert>
          )}
          {turn.role.key === AGENT && !turn.on && dealsOf(turn.account) !== 0 && (
            <Alert color="yellow" icon="warning">
              {returned(dealsOf(turn.account), turn.account)} 다른 담당자가 맡아야 합니다.
            </Alert>
          )}
        </ActDialog>
      )}
      <Invite
        key={invited.at}
        roles={roles}
        again={invited.again}
        open={inviting}
        onClose={() => setInviting(false)}
        reread={reread}
        onDone={({ account, invite_link, invite_expires_at }) =>
          show({ for: "invite", who: person(account), link: invite_link ?? null, until: invite_expires_at ?? null })
        }
      />
      {shown && <OnceLink {...shown} open={showing} onClose={() => setShowing(false)} />}
    </Screen>
  );
}

const AGENT = "DealAgent";
/** What becomes of the requests the person has, `open` of them if that is known. */
const returned = (open: number | undefined, { roles }: StaffAccount) =>
  (open ?? roles.includes(AGENT)) && `맡은 의뢰${open ? ` ${open}건은` : "는"} 「맡은 사람 없음」으로 돌아갑니다.`;

const named = (roles: StaffRole[], keys: string[]) =>
  roles
    .filter(({ key }) => keys.includes(key))
    .map(({ display }) => display)
    .join(", ") || "없음";

function State({ state }: { state: StaffAccount["state"] }) {
  if (state === "active") return "일하는 중";
  return state === "invited" ? <Badge color="yellow">아직 안 들어옴</Badge> : <Badge>내보냄</Badge>;
}

/** Gives the person a name, or another: what the console and the broker's roll are held against. */
function Rename({ account, onRename }: { account: StaffAccount; onRename: (name: string, reason: string) => Act }) {
  const [name, setName] = useState(account.name ?? "");
  const [open, setOpen] = useState(false);
  return (
    <>
      <TextButton size="caption" color="neutral" underline onPress={() => setOpen(true)}>
        {account.name ? "고치기" : "이름 적기"}
      </TextButton>
      <ActDialog
        open={open}
        onClose={() => setOpen(false)}
        confirm="저장하기"
        title={`${person(account)}의 이름을 ${account.name ? "고칠까요" : "적을까요"}?`}
        effects={[
          account.name ? "앞의 이름과 고친 이름이 기록에 남습니다." : "적은 이름이 기록에 남습니다.",
          "이 직원에게는 길어야 5분 뒤부터 새 이름이 보입니다.",
        ]}
        {...REASON}
        onConfirm={(reason) => onRename(name.trim(), reason)}
        refusal={accountRefusal}
      >
        <TextField
          label="이름"
          required
          maxLength={100}
          help={NAME_HELP}
          value={name}
          onChange={setName}
          check={name.trim() === account.name ? "지금 이름과 같습니다. 고쳐서 적어 주세요." : undefined}
        />
      </ActDialog>
    </>
  );
}

function Invite({
  roles,
  again,
  open,
  onClose,
  reread,
  onDone,
}: {
  roles: StaffRole[];
  /** The one who is invited again. */
  again: StaffAccount | null;
  open: boolean;
  onClose: () => void;
  reread: () => unknown;
  onDone: (invited: InviteStaffResponse) => void;
}) {
  const [name, setName] = useState(again?.name ?? "");
  const [email, setEmail] = useState(again?.email ?? "");
  const [chosen, setChosen] = useState(again?.state === "invited" ? again.roles : []);
  const [left, setLeft] = useState<ReturnType<typeof undone>>(null);
  const writesName = !again?.name && !left;
  const invite = (reason: string) =>
    act(
      inviteStaff,
      { body: oneLined({ email: email.trim(), name: name.trim(), roles: chosen, reason }) },
      {
        done: (invited) => {
          const rest = undone(invited);
          setLeft(rest);
          if (!rest) onDone(invited);
        },
        partly: (invited) => undone(invited) !== null,
        reread,
      },
    );
  return (
    <ActDialog
      open={open}
      onClose={onClose}
      title={again ? "직원 다시 초대" : "직원 초대"}
      confirm={left ? "안 된 것만 다시 하기" : again ? "다시 초대하기" : "초대하기"}
      {...REASON}
      onConfirm={invite}
      refusal={accountRefusal}
    >
      {again || left ? (
        <InfoList rows={[!writesName && ["이름", name], ["이메일", email]]} />
      ) : null}
      {writesName && <TextField label="이름" required maxLength={100} help={NAME_HELP} value={name} onChange={setName} />}
      {!again && !left && (
        <TextField
          label="이메일"
          required
          inputMode="email"
          maxLength={200}
          help="로그인할 때 쓰는 주소입니다. 메일은 가지 않습니다"
          value={email}
          onChange={setEmail}
          check={/^\S+@\S+\.\S+$/.test(email.trim()) ? undefined : "이메일 주소를 적어 주세요."}
        />
      )}
      <Stack gap="8">
        <Text typography="body-small" strong>
          권한
        </Text>
        <ChipGroup
          label="권한"
          options={roles.map(({ key, display }) => ({ value: key, label: display }))}
          value={chosen}
          onChange={setChosen}
        />
        <Text typography="caption" color="tertiary">
          나중에 바꿀 수 있습니다.
        </Text>
      </Stack>
      {again && (
        <Text as="p" typography="caption" color="tertiary">
          {again.state === "invited"
            ? "새 링크를 만듭니다. 앞에 드린 링크는 못 쓰게 됩니다."
            : "쓰던 비밀번호가 있으면 그것으로 다시 들어옵니다. 옛 권한은 돌아오지 않고, 지금 고른 권한만 줍니다."}
        </Text>
      )}
      {left && (
        <>
          <Alert color="red" icon="warning" title={left.some(([, done]) => done) ? "일부만 됐습니다" : "초대하지 못했습니다"}>
            다시 누르면 안 된 것만 합니다.
          </Alert>
          <InfoList
            rows={left.map(([part, done]) => [
              part,
              <Text key={part} typography="body-small" strong={!done}>
                {done ? "됨" : "안 됨"}
              </Text>,
            ])}
          />
        </>
      )}
    </ActDialog>
  );
}

function OnceLink({ for: what, who, link, until, open, onClose }: Link & { open: boolean; onClose: () => void }) {
  if (!link)
    return (
      <Dialog
        open={open}
        onClose={onClose}
        title="다시 초대했습니다"
        footer={
          <Button block size="l" onPress={onClose}>
            닫기
          </Button>
        }
      >
        <Text typography="body-small">{who}은 쓰던 비밀번호로 들어오면 됩니다.</Text>
      </Dialog>
    );
  const copy = () =>
    navigator.clipboard.writeText(link).then(
      () => toast("링크를 복사했습니다"),
      () => toast("복사하지 못했습니다. 링크를 끌어 골라 복사하세요", { done: false }),
    );
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={what === "invite" ? "초대 링크" : "비밀번호 링크"}
      footer={
        <Button block size="l" onPress={() => void copy()}>
          링크 복사
        </Button>
      }
    >
      <Stack gap="16">
        <Text as="p" typography="body-small">
          {who}에게 이 링크를 직접 전해 주세요.{" "}
          {what === "invite" ? "열어서 비밀번호를 정하면 들어올 수 있습니다." : "열어서 새 비밀번호를 정하면 됩니다."}
        </Text>
        <InfoList rows={[["링크", link], until !== null && ["언제까지", formatTime(until)]]} />
        <Alert color="yellow" icon="warning">
          이 창을 닫으면 링크를 다시 볼 수 없습니다. 잃어버렸으면 「{what === "invite" ? "다시 초대하기" : "비밀번호 다시 정하기"}」로 새로
          만드세요.
        </Alert>
      </Stack>
    </Dialog>
  );
}

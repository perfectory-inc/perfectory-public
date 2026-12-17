# ADR 0660: 공짱 Pulumi 프로그램을 지운다

- Status: Accepted
- Date: 2026-12-17
- Supersedes: [GZ-ADR-0009](../../products/gongzzang/docs/adr/0009-iac-pulumi.md) (공짱 IaC = Pulumi)
- Related: [ADR-0228](./0228-one-zitadel-setup-in-identity-platform-and-one-gongzzang-infrastructure-folder.md) §7 (`infrastructure-v2/` 처분은 사장 결정)

## Context

플랫폼 인프라는 OpenTofu(`platforms/foundation-platform/infra/aws`)로 관리한다. 저장소에는 그와 별개로
공짱 AWS 계정을 겨냥한 Pulumi 프로그램이 둘 남아 있었다.

- `products/gongzzang/infrastructure/`: WAF WebACL 하나를 만드는 프로그램.
- `products/gongzzang/infrastructure-v2/`: 공짱 AWS 를 새로 짓겠다는 프로그램. 저장소에서 아무도 읽지 않았다.

어느 쪽도 이 저장소의 누구도 실행하지 않는다. AWS 공짱은 손대지 않기로 했기 때문이다. 정리 목록 B-O07 이
이 둘을 가리켰다. 그런데도 Pulumi 의존성(`@pulumi/pulumi -> @npmcli/arborist -> pacote, node-gyp`)이 공짱
lockfile 에 1,300 줄을 더했다. 2026-12-17 dependabot high 경보 21개와 그 OSV 사본 21개는 전부 이 사슬의
`tar` 였다. 이 경보들의 고침은 `tar` 8 에만 있고, 8 은 API 가 바뀌어 `pacote` 최신판이 받지 못한다.

2026-12-17 사장: "우리 Pulumi 안 쓴다, 깔끔한 걸 원한다."

## Decision

1. 두 Pulumi 프로그램을 지운다. `infrastructure-v2/` 는 통째로, `infrastructure/` 는 `index.ts`·`Pulumi*.yaml`·
   `package.json`·`tsconfig.json` 을 지운다. 공짱 pnpm 워크스페이스에서 `infrastructure` 를 뺀다.
2. `infrastructure/` 에는 Pulumi 와 무관한 두 가지만 남는다. `docker/` 는 로컬 개발 스택이고, `security/` 는
   트래픽·인증 정책 레지스트리에서 생성한 엣지 정책이다. WAF 규칙 목록에서 Pulumi 를 가리키던 `managed_by`
   필드를 뺀다.
3. 그 사슬에만 쓰이던 npm 보안 하한 다섯 개(`cross-spawn`, `http-cache-semantics`, `pacote`, `tar`,
   `undici` 6)를 `tools/npm/security-overrides.contract.json` 에서 지운다. 어느 트리도 이제 그 패키지를 풀지
   않는다.
4. AWS 에는 아무 명령도 보내지 않는다. 공짱 AWS 에 이미 만들어진 자원이 있으면 그대로 남는다. 공짱 인프라를
   코드로 다시 관리하게 되면 플랫폼과 같은 OpenTofu 로 한다.

## Consequences

- 공짱 lockfile 이 1,300 줄 줄고, `tar` 경보 42개(dependabot 21, OSV 21)가 닫힌다.
- 공짱 AWS 자원을 선언하는 코드가 저장소에 없다. 그 계정은 동결 중이라 지금 잃는 일은 없다.
- 이력은 git 에 남는다.

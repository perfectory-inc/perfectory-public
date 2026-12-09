# ADR 0643: ai-server 는 SSM 하이브리드·Ansible 로 AWS 가 관리하는 AI 전용 노드이고, AI 는 Tunnel+Access 뒤 LiteLLM 관문 하나로만 닿는다

- Status: Accepted
- Date: 2026-12-09

## Context

- 사장(2026-12-04, W127 계획 §10): "ai-server에 뭐가 남는지도 완전 갈아엎어서 깔끔하게 대기업식으로". 비AI 서비스는 AWS 로 옮긴다(W130·W121f).
  AI 도구는 AWS 작업과 앞으로의 AI 기능이 **막히지 않고 안전하게** 쓴다(NV-3, 12-03). 문서 추출은 인텔리전스 플랫폼의 몫이고 로컬 모델로 한다(11-09).
- 실측(2026-12-09, 읽기 전용): Ubuntu 24.04.4, 커널 6.8, RTX 3060 8 GiB(드라이버 595.71.05), RAM 62 GiB, 루트 SATA 240 GB 86 %, `/data` HDD 91 %.
  손으로 깐 LiteLLM(venv 1.89.4)이 0.0.0.0:4000 에서 키 없이 들었다(배포 단계 `confine-hand-installed-litellm` 이 루프백으로 묶음, #2077).
  `/data/icity-*` 는 사장의 다른 프로젝트다(12-09 답): 보존한다.
- 지금 호스트를 바꾸는 길은 자동배포(ADR-0159) 하나이고, 그것은 sudoers 의 NOPASSWD 줄로 root 가 된다.
- 설계와 비용: `orca-coord/w133-ai-node-design.md`. 코디네이터가 D1–D8 을 권장대로, 보안 경계 셋을 12-09 에 정했다.
- 상류 문서(2026-12-09 읽음):
  - Systems Manager 요금: 2026-06-30 Advanced 등급 폐지, 하이브리드 노드 등록·노드당 요금 없음. 2026-09-30 부터 하이브리드의 Run Command 0.002 USD/회, Session Manager 0.05 USD/세션
    (https://aws.amazon.com/systems-manager/pricing/ , https://docs.aws.amazon.com/systems-manager/latest/userguide/fleet-manager-configure-instance-tiers.html).
  - 하이브리드 서비스 역할의 신뢰(ssm.amazonaws.com, `aws:SourceAccount`·`aws:SourceArn`): https://docs.aws.amazon.com/systems-manager/latest/userguide/hybrid-multicloud-service-role.html
  - 하이브리드 노드의 SSM 에이전트는 도는 자격을 `/root/.aws/credentials` 에 둔다(`ShareCreds` 기본 true):
    https://docs.aws.amazon.com/systems-manager/latest/userguide/ssm-agent-technical-details.html , https://github.com/aws/amazon-ssm-agent/blob/mainline/amazon-ssm-agent.json.template
  - AmazonSSMManagedInstanceCore v2 는 `ssm:GetParameter(s)` 를 모든 매개변수에 준다(IAM 에서 읽음).
  - CloudWatch 에이전트의 NVIDIA GPU 지표: https://docs.aws.amazon.com/AmazonCloudWatch/latest/monitoring/CloudWatch-Agent-NVIDIA-GPU.html
  - LiteLLM 가상 키는 Postgres 가 필요하다: https://docs.litellm.ai/docs/proxy/virtual_keys
  - Cloudflare Access 서비스 토큰: https://developers.cloudflare.com/cloudflare-one/identity/service-tokens/

## Decision

1. **노드에는 모델 런타임, LiteLLM 관문 하나, cloudflared 만 남는다.** 문서 추출의 코드는 AWS 의 Dagster 작업(ECS)으로 돌고 모델이 필요한 부분만 관문을 부른다(ADR-0616 과 같은 자리).
   런타임은 `platforms/intelligence-platform/config/model-runtime.contract.json` 의 `serving` 이고 항상 켜 둔다(노드가 AI 전용이라 ADR-0563 의 메모리 claim 이 필요 없다).
   관문·cloudflared 는 공식 이미지를 digest 로 핀한다. 노드 위의 판 핀은 새 계약 `platforms/intelligence-platform/config/ai-node.contract.json` 하나다.
2. **노드는 Systems Manager 하이브리드 노드다.** 그 서비스 역할 `perfectory-ai-node` 와 노드에서 도는 유일한 Command 문서 `perfectory-ai-node-converge` 는
   고정층(`infra/aws-ci-root/ai-node.tf`, SSO 적용)에 있다. 문서는 이 저장소의 main 을 가져와 매개변수 `commit`(40자리 16진수)이 main 의 조상인지 확인한 뒤,
   그 커밋의 `platforms/intelligence-platform/infra/ai-node/site.yml` 만 Ansible 로 돌린다. 역할은 계약 `ci.ai_node` 의 자기 경로에 있어 어떤 CI 역할도 쓰지 못하고,
   그 정책은 AmazonSSMManagedInstanceCore 에서 모든 매개변수 읽기를 뺀 것 + CloudWatch 에이전트(`CWAgent` 지표, 자기 로그 그룹) + 자기 매개변수다.
3. **고정층의 지킴 정책(`ai_node_guard`)이 모든 CI 역할에게 거절한다:** `ssm:SendCommand`·`StartSession`·`ResumeSession`·`StartAutomationExecution`, 모든 문서 쓰기,
   그 문서가 아닌 문서와의 association, 노드 역할을 Systems Manager 가 아닌 서비스에 넘기기, 다른 역할을 Systems Manager 에 넘기기, 관문 키 읽기·쓰기, 경로로 매개변수 읽기.
   천장(ADR-0640)에 넣지 않는다: 경계는 6,144자 정책 하나이고 이미 5,426자다. 고정층이 이 정책을 CI 역할마다 붙이고, 붙임을 바꾸는 유일한 역할(IAM 파이프라인)은 고정층의 정책을 떼지 못한다. apply 역할은 노드의 활성화와 그 문서의 association 만 만들고 바꾼다
   (`infra/aws-ci/node.tf`). 그래서 노드에서 도는 것은 main 에 병합된 코드뿐이다(지금 자동배포와 같은 신뢰, 셸 없음).
4. **배포·패치·감시는 AWS 가 한다.** `infra/aws` 가 association 의 `commit` 을 병합마다 바꾸고(하루 한 번 다시 적용), Patch Manager 가 주 1 회 패치하며(계약이 핀한 패키지는 거부 목록),
   CloudWatch 에이전트가 CPU·메모리·디스크·GPU 와 로그를 보내고, 경보는 기존 알람 주제 → Chatbot → Slack 으로 간다. 호스트 자동배포는 비AI 서비스가 떠난 뒤(W130) 은퇴한다.
5. **AI 에 닿는 길은 Cloudflare Tunnel + Access 서비스 토큰(호출자마다) + LiteLLM 가상 키(호출자마다, 상한)다.** 노드에 들어오는 포트는 없다.
   경로는 추론 경로만 열고, 키 관리·UI 경로는 엣지에서 404 다. cloudflared 는 Access JWT 를 다시 검사한다. 공짱 사용자는 관문을 직접 부르지 않고, AWS 의 intelligence-api 가 자기 키로 부른다(ADR-0216).
6. **첫 등록:** `infra/aws` 가 활성화(한도 1, 짧은 만료)를 만들어 SSM SecureString 에 두고, 코디네이터가 그 값을 화면에 띄우지 않고 `foundation-release.sh env-set ai-node-activation` 으로 넣는다.
   일회성 배포 단계가 판 핀한 SSM 에이전트를 깔고 등록한 뒤 그 비밀 묶음을 지운다.
7. **다시 세우기는 코드로 한다.** OS 설치는 autoinstall, 나머지는 위의 문서·플레이북이다. 관문 DB 는 백업하지 않는다(키는 계약대로 다시 만들어 SSM 에 쓴다). 모델 가중치는 HF 리비전+sha256 으로 다시 받고,
   서빙 중인 것 하나만 R2 에 사본을 둔다. `/data/icity-*` 는 계약의 보존 대상이다.

## Consequences

- 노드 쪽 변경은 PR 로만 들어가고, 실행 기록은 Systems Manager 와 CloudTrail 에 남는다. 사람의 셸은 Session Manager(세션 0.05 USD)이고, 작업자의 SSH 키는 은퇴한다.
- 고정층의 역할·문서를 바꾸려면 SSO 적용이 필요하다(드물다). 플레이북은 main 의 커밋마다 바뀐다.
- 문서가 GitHub 에서 저장소를 가져오므로 GitHub 이 멈추면 배포도 멈춘다(돌고 있는 서비스는 그대로).
- 새 월 비용은 약 5.7 USD(계산; 설계 §7).
- 가드: `orchestration/tests/test_aws_ci_identity.py` 의 `TheAiNode`(역할의 신뢰·경로, 자기 매개변수만, main 의 커밋만, 모든 CI 역할에 붙은 지킴 정책과 떼기 거절, 그 정책의 셸·다른 문서·역할 넘기기 거절, apply 역할의 범위)가
  이 결정이 막는 부류(병합 하나가 노드에서 아무 명령이나 돌리거나 노드의 권한을 넓히는 것)를 지킨다.

## 2026-12-09 덧붙임: 노드 쪽에서 닫는다 — 어떤 주체도 고정 문서의 association 말고는 노드에 닿지 못한다 (W133, 코디네이터 결정)

- 계기(W130 보고): 셸 거절(`ai_node_guard`)은 CI 역할 다섯에만 붙어 있다. 실측(2026-12-09, 읽기 전용 `simulate-principal-policy`, 서비스 연결 역할을 뺀 역할 124개, IAM 사용자 없음, 등록된 노드 없음):
  노드에 `SendCommand`·`StartSession`·`CreateAssociation`·`UpdateAssociation`·`StartAutomationExecution` 을 할 수 있는 것은 SSO `AdministratorAccess` 와 `OrganizationAccountAccessRole` 둘이다.
  121개는 작업 경계·지킴 정책이 명시적으로 막았고, IAM 파이프라인 역할(`perfectory-ci-iam`)은 허용이 없어서 막혔을 뿐이다. 주체 이름을 늘어놓아 막으면 새 역할·사용자가 생길 때마다 구멍이 다시 난다.
- 결정: 거절을 주체가 아니라 노드의 역할(`infra/aws-ci-root/ai-node.tf` 의 `ai_node`)에 둔다. 누가 보내든 같다.
  1. **메시지 통로가 없다.** `ssmmessages:*`·`ec2messages:*` 를 거절한다. Run Command, Session Manager(셸·포트 포워딩), 자동화의 runCommand 단계, 유지 관리 창의 작업은 에이전트에 이 통로로만 온다.
  2. **고정 문서 말고는 읽지 못한다.** `ssm:GetDocument` 는 `perfectory-ai-node-converge` 에만 허용하고 나머지는 거절한다. 에이전트는 association 의 문서를 노드의 자격으로 가져오므로,
     다른 문서(AWS 소유 포함)의 association 은 돌기 전에 실패한다.
  3. **association 길은 그대로 선다**(amazon-ssm-agent 3.3 소스, 2026-12-09 읽음). 메시지 서비스의 MDS 상호작용기는 서비스를 부르지 않고 초기화되어 명령 처리기를 띄우고, 그 처리기가 association 처리기를 띄운다.
     association 처리기는 10분마다 `ListInstanceAssociations` 로 노드의 association 을 읽고 `GetDocument` 로 문서를 가져온다.
  4. 정책에서 그 길에 쓰이지 않는 것도 뺀다: Patch Manager·Distributor·인벤토리의 호출, 에이전트의 AWS 소유 S3 버킷.
- 바뀌는 것:
  - **사람의 셸은 없다**(위 Consequences 의 Session Manager 를 대신한다). 비상시에는 고정층 PR 로 통로를 잠시 열고 SSO 로 적용하거나, 기기 앞에서 한다.
  - **Patch Manager 는 쓰지 않는다**(결정 4 의 패치를 대신한다). `AWS-RunPatchBaseline` 도 다른 문서이고, 패치 기준선의 원천 저장소를 바꿀 수 있는 주체는 노드에 root 로 패키지를 깔 수 있다.
    패치는 플레이북이 한다(Ubuntu 무인 업그레이드, 계약이 핀한 패키지 제외; 계약 `patching`, 템플릿 `52perfectory-patching.j2`). 보안 저장소만 쓰고 자동 재부팅은 끈다(무인 업그레이드는 `/var/run/reboot-required` 가 있으면 누가 썼든 재부팅한다).
    커널과 NVIDIA 드라이버는 한 묶음(계약 `gpu_unit`)으로 무인 업그레이드에서 뺀다. 2026-12-09 실측(읽기 전용):
    - 새 커널의 사전 빌드 모듈은 새 드라이버를 요구하고, 새 드라이버는 옛 커널들의 모듈 패키지를 지운다. 무인 업그레이드는 지우지 않으므로 커널 6.8.0-151 만 깔리고 드라이버·모듈은 뒤에 남았다.
    - GRUB 은 가장 새 커널을 부팅했으므로, 다음 재부팅은 NVIDIA 모듈 없이 올라올 참이었다.

    코디네이터 결정(같은 날)은 셋이다.
    1. GRUB 은 저장 항목을 부팅한다. `ai-node-boot-kernel.sh` 가 저장 항목을 계약의 커널에 둔다. 그 커널에 설치된 드라이버의 모듈이 있을 때만이며, 없으면 모듈이 있는 가장 새 커널에 둔다. apt 훅이 패키지가 바뀔 때마다 다시 정한다. 플레이북이 돌기 전에는 호스트 배포의 한 번 단계가 이를 맡는다.
    2. 묶음은 계약의 `driver`·`kernel`·`fallback_kernel` 을 한 변경으로 바꿔 옮긴다. 플레이북은 다음 순서로 한다:
       - 드라이버와 함께 커널 종류의 모듈 메타 패키지(`linux-modules-nvidia-595-open-generic`)를 깐다. 계약 밖에서 apt 가 들인 커널(손으로 한 `apt upgrade`)도 그 모듈과 함께 온다. 저장소가 계약의 드라이버보다 앞서 있으면 설치가 실패해 재부팅 전에 멈춘다.
       - 두 커널 모두 새 드라이버의 모듈이 없으면 재부팅하지 않는다.
       - 새 커널을 한 번만 부팅한다(`grub-reboot`). 저장 항목은 이전 커널로 남는다.
       - 그 부팅의 점검(`perfectory-ai-node-gpu-check`)은 nvidia-smi 가 드라이버 판을 읽을 때만 새 커널을 확정하고, 그다음 서비스와 컨테이너를 본다.
       - 멈춘 새 커널이나 GPU 점검 실패는 이전 커널로 돌아오고, 같은 이동은 계약이 바뀔 때까지 다시 하지 않는다.
    3. 첫 이동(커널 6.8.0-155, 드라이버 595.112.07)은 W130 의 P3 가 기반 서비스를 노드에서 옮긴 뒤 병합한다. 보안 수정이 급하면 코디네이터와 앞당긴다.
  - association 을 바꾸면 노드는 다음 목록 읽기(10분 안)에 그것을 돌린다. 즉시 실행(`StartAssociationsOnce`)은 메시지 통로로 오므로 닿지 않는다.
  - 거절된 통로는 에이전트 로그에 AccessDenied 를 남긴다. 간격은 에이전트의 중지 정책이 둔다.
  - 월 비용에서 Session Manager(약 0.5 USD)가 빠져 약 5.2 USD 가 된다.
- 남는 것: 계정 관리자(SSO `AdministratorAccess`, `OrganizationAccountAccessRole`)는 고정 문서와 노드 역할을 고칠 수 있다(같은 실측).
  고정층을 적용하는 주체가 그들이다. 계정 안에서 그들을 막을 수 있는 것은 조직 관리 계정의 SCP 뿐이고, 이 결정은 그것을 다루지 않는다. 그들이 고치면 고정층 계획에 드리프트로 보인다.
- 가드: `orchestration/tests/test_aws_ci_identity.py` 의 `TheAiNode.test_whoever_asks_nothing_reaches_the_node_but_an_association_of_its_document`(허용에 통로가 없고, 통로와 다른 문서의 명시적 거절, 문서를 읽는 허용은 고정 문서 하나, association 길의 호출은 남음).

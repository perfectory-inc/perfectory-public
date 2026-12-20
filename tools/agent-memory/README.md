# agent-memory — 에이전트 회상 저장소(Hindsight)와 그 모델(Strata)

개발 도구다. 어떤 릴리스에도 들지 않는다. ai-server 의 perfectory 계정이 사용자 systemd 로 돌리고 sudo 는 쓰지 않는다.

| 파일 | 하는 일 |
|---|---|
| `compose.yml` | Hindsight 1.3.3(API·MCP·UI, 로컬 임베딩·재순위)과 pgvector DB |
| `systemd/strata.service` | Strata(Qwen4 35B-A3B Balanced)를 127.0.0.1:11437 에 띄운다. Open WebUI 와 Hindsight 가 같이 쓴다. |
| `systemd/strata-for-memory.socket`·`.service` | compose 망의 게이트웨이(`AGENT_MEMORY_GATEWAY`:11437)만 Strata 로 넘긴다(systemd-socket-proxyd). 주소는 호스트 drop-in 에 둔다. |
| `systemd/hindsight.service` | `docker compose up -d --wait`, Strata 다음에 뜬다. |
| `systemd/hindsight-backup.{service,timer}` | 하루 한 번 `backup.py` 로 pg_dump 를 호스트의 `HINDSIGHT_BACKUP_DIR` 에 쓰고 35일 지난 것은 지운다. Hindsight 는 파생 저장소(정본은 기억 파일)라 같은 호스트 사본으로 충분하다. |
| `.env.example` | 호스트 `~/agent-memory/.env`(0600)의 이름들. 값은 커밋하지 않는다. |

## 무엇을 막았나

- Hindsight 는 기본값이 "인증 없음 · 0.0.0.0" 이다. 여기서는 이렇게 바꾼다.
  - 요청마다 `HINDSIGHT_API_KEY` 를 확인한다(ApiKeyTenantExtension).
  - UI 는 `HINDSIGHT_UI_KEY` 로 연다.
  - 포트는 `HINDSIGHT_BIND_IP`(호스트 LAN 주소, 기본 127.0.0.1)에만 연다.
  - 공유기 포트 개방은 없다. 그래서 외부에 공개되지 않는다.
- 바깥 호출은 없다.
  - LLM 은 같은 호스트의 Strata 다. 유료 API 는 쓰지 않는다.
  - 임베딩·재순위 모델은 이미지 안에 있다(`HF_HUB_OFFLINE`).
  - 추적(OTEL)은 끈다. 텔레메트리 코드는 원래 없다.
- LLM 호출 기록에는 크기와 시간만 남긴다(`LLM_TRACE_DETAIL=metadata`).
- Claude Code 공식 Hindsight 플러그인은 쓰지 않는다. 기본 주소가 클라우드이고, 스스로 업데이트하며, haiku 로 비용을 쓴다. 연결은 MCP 로만 한다.

## 올리기(호스트에서, perfectory 계정)

```
mkdir -p ~/agent-memory ~/.config/systemd/user
cp compose.yml backup.py ~/agent-memory/ && cp systemd/* ~/.config/systemd/user/
# ~/agent-memory/.env 를 .env.example 대로 만든다(키는 openssl rand -hex 32, 출력하지 않는다). chmod 600.
mkdir -p ~/.config/systemd/user/strata-for-memory.socket.d
printf '[Socket]\nListenStream=%s:11437\n' "$(sed -n 's/^AGENT_MEMORY_GATEWAY=//p' ~/agent-memory/.env)" > ~/.config/systemd/user/strata-for-memory.socket.d/listen.conf
systemctl --user daemon-reload
systemctl --user enable --now strata.service strata-for-memory.socket hindsight.service hindsight-backup.timer
```

Claude Code(노트북)에서는 이렇게 연결한다. 키는 호스트 `.env` 의 값이다.

```
claude mcp add --scope user --transport http hindsight http://<호스트 LAN 주소>:8888/mcp/perfectory/ --header "Authorization: Bearer <HINDSIGHT_API_KEY>"
```

## 기억은 한 곳이 정본

- 규칙, 결정, 교훈은 각 Claude Code 의 기억 파일(MEMORY.md 와 파일들)이 정본이다.
- Hindsight 는 지난 작업의 경과(무엇을 시도했고 왜 안 됐는지)를 되찾는 파생 저장소다.
- 오래 갈 교훈이 나오면 기억 파일로 올린다(한 방향).
- 기억 파일을 Hindsight 로 옮기거나 복사하지 않는다.
- 쓰기는 작업이 끝날 때 경과 요약 한 덩이만 한다.
- 은행은 `perfectory` 하나만 두고, 스레드는 태그로 구분한다.

## 판 올리기

`compose.yml` 의 tag@sha256 을 새 판으로 바꾼다. 바꾸기 전에 upstream 릴리스 노트에서 환경 변수 이름이 바뀌었는지 본다.

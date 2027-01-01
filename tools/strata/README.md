# strata — ai-server 에서 Open WebUI 가 쓰는 모델 서버

개발 도구다. 어떤 릴리스에도 들지 않는다. ai-server 의 perfectory 계정이 사용자 systemd 로 돌리고 sudo 는 쓰지 않는다.
Strata 는 그 계정의 `~/strata-trial/control` 에 깔려 있어야 한다.

```
cp strata.service ~/.config/systemd/user/
systemctl --user daemon-reload && systemctl --user enable --now strata.service
```

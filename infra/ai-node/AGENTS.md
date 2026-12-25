# infra/ai-node

AI 노드 설정과, 그 위의 모델을 부르는 문서 추출(`apps/document-text`)의 규칙이다. Foundation 데이터를 직접 바꾸지 않는다.

## 규칙

- 엔진 이름을 코드에 적지 않는다. 작업은 `MODEL_RUNTIME_*` 값으로만 모델을 부른다.
- 값은 `config/*.contract.json` 과 `apps/document-text/config/*.contract.json` 하나에 둔다. 작업·플레이북·Foundation 레인이 같은 파일을 읽는다.
- AI 노드의 계약 `foreign_data` 에 적힌 것과 모델 파일은 지우지 않는다.

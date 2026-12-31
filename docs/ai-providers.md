# 외부 판단·안전성 API 연결 참고

확인 기준: 2026-12-31 공식 문서. 모델 이름만으로 같은 API를 가정하지 않고,
**PII 범주 판정용 모델 호출**과 **안전성/모델 평가 작업**을 구분합니다.

## 실제 PII 2차 판정에 연결하는 백엔드

| 백엔드 | 공식 연결 방식 | 인증/설정 | 현재 적용 |
|---|---|---|---|
| TypeSafe Jev | `POST https://api.typesafe.ai/v1/systemone`, System One Choice | `TYPESAFE_API_KEY` Bearer | 기존 어댑터 유지 |
| BYO LLM | 직접 서빙/구독 API의 OpenAI 호환 `/v1/chat/completions` | `PIISCAN_LLM_API_KEY` (선택) | 기존 어댑터 유지 |
| Anthropic Claude Opus/Sonnet | `POST https://api.anthropic.com/v1/messages` | `ANTHROPIC_API_KEY`; `anthropic-version` (기본 `2026-10-21`) | Messages API 어댑터 추가 |
| Alibaba Qwen3.8-Max | Model Studio Workspace/리전 Base URL의 `/compatible-mode/v1/chat/completions` | `DASHSCOPE_API_KEY` Bearer; 모델 `qwen3.8-max` | OpenAI 호환 어댑터 추가 |

Anthropic은 LLM-as-a-Judge를 별도의 평가 API로 호출하지 않고, 기존 PII 판정 프롬프트를 Messages API에 전달합니다. 모델 ID는 설정에서 Opus/Sonnet 중 원하는 것을 입력합니다.
Alibaba의 Base URL은 Workspace와 리전에 따라 달라집니다. 예를 들면
`https://{WorkspaceId}.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1`이며,
API 키와 같은 리전의 키를 사용해야 합니다. 고정 도메인을 임의로 기본값으로 넣지 않습니다.

공식 참조:
- [TypeSafe Quick start](https://docs.typesafe.ai/quick-start)
- [Anthropic Messages API](https://platform.claude.com/docs/en/api/messages) /
  [인증](https://platform.claude.com/docs/en/manage-claude/authentication)
- [Alibaba OpenAI 호환 API](https://www.alibabacloud.com/help/en/model-studio/compatibility-of-openai-with-dashscope) /
  [qwen3.8-max](https://www.alibabacloud.com/help/en/model-studio/qwen3-8-max)

## 요청한 업체별 서비스와 적용 범위

| 업체 | 서비스/모델 | 확인된 연결 방법 | PII 판정 백엔드 적용 |
|---|---|---|---|
| Anthropic | Claude Opus / Sonnet, LLM-as-a-Judge | Messages API로 판정 프롬프트 호출; 평가용 별도의 판정 엔드포인트는 아님 | **지원** |
| AWS | Bedrock Evaluations | 콘솔/CLI/SDK의 `create-evaluation-job`, AWS IAM credentials + service role, S3 dataset/output, judge model 점수 | **실시간 셀 판정 미지원**; 별도 SigV4 게이트웨이/BYO 필요 |
| Meta | Llama Guard 4 | [공식 모델 카드 URL](https://llama.meta.com/llama/docs/model-cards-and-prompt-formats/llama-guard-4/)과 자체 호스팅·배포 가이드는 확인됐으나, 이 환경에서 호스팅 API 본문 규격은 확인하지 못함 | **PII 분류용 직접 연결 미지원**; 호환 서버가 있으면 BYO |
| Alibaba | Qwen3Guard | 공식 Model Studio 텍스트 생성 모델 인덱스에서 API 규격을 확인하지 못함 | **미확인 상태로 추가하지 않음** |
| Alibaba | Qwen3.8-Max 평가 기능 | 모델 호출은 위 OpenAI 호환 API; Pass/Fail·수치는 별도 Model Evaluation 작업의 scorer prompt/dataset | 모델 판정 **지원**, 평가 작업 **미연동** |
| Mistral | Moderation 2603 (`mistral-moderation-2603`) | `POST https://api.mistral.ai/v1/moderations`, `MISTRAL_API_KEY` Bearer, 본문 `model`/`input` | **보조 안전성 API**; PII 범주별 판정으로 사용하지 않음 |
| Microsoft | Azure AI Content Safety | Content Safety resource endpoint/key (`CONTENT_SAFETY_ENDPOINT`, `CONTENT_SAFETY_KEY` 또는 Azure portal); Text Analyze, Prompt Shields, Task Adherence 등 별도 REST API | **보조 안전성/에이전트 평가**; PII 판정 백엔드 미지원 |

### AWS Bedrock Evaluations

[공식 LLM judge 설명](https://docs.aws.amazon.com/bedrock/latest/userguide/evaluation-judge.html)에서는
생성 모델의 응답 데이터셋을 evaluator 모델이 점수·설명으로 평가합니다.
[작업 생성](https://docs.aws.amazon.com/bedrock/latest/userguide/model-evaluation-jobs-management-create.html)은
콘솔, AWS CLI 또는 지원 SDK로 `create-evaluation-job`을 호출하며 IAM service role과 S3 출력이 필요합니다.
따라서 각 DB 셀을 바로 판정하는 inference endpoint로 사용할 수 없습니다. 현재 Rust 어댑터는 AWS SigV4를 구현하지 않습니다.

### Mistral Moderation 2603

[공식 quickstart](https://docs.mistral.ai/studio/safety-moderation/quickstarts) 기준
`model: mistral-moderation-2603`, `input: [text...]`를 보내고 category scores를 받습니다.
정책 위반/위해성 점수를 PII 타입(`Srn`, `BankAccountNumber` 등)으로 변환하지 않습니다.
`mistral-moderation-latest`는 deprecated 2411을 가리키므로 사용하지 않습니다.

### Azure AI Content Safety

- Text Analyze: `POST <endpoint>/contentsafety/text:analyze?api-version=2024-09-01`,
  `Ocp-Apim-Subscription-Key`, 본문 `text` 및 categories → `categoriesAnalysis` severity.
- Prompt Shields: `POST <endpoint>/contentsafety/text:shieldPrompt?api-version=2024-09-01` → `attackDetected`.
- Agent behavior: Task Adherence는
  `POST <endpoint>/contentsafety/agent:analyzeTaskAdherence?api-version=2025-09-15-preview` → `taskRiskDetected`.
- Groundedness는 grounding sources가 필요한 별도 API이며, 공식 문서의 retirement 공지(2027-04-30)를 확인해야 합니다.

공식 참조: [Content Safety overview](https://learn.microsoft.com/en-us/azure/ai-services/content-safety/overview),
[Prompt Shields](https://learn.microsoft.com/en-us/azure/ai-services/content-safety/quickstart-jailbreak),
[Task Adherence](https://learn.microsoft.com/en-us/azure/ai-services/content-safety/quickstart-task-adherence).

## 개인정보 및 운영 원칙

외부 판정 API에는 원본 셀 값이 아닌 마스킹 값과 정제된 컬럼 메타데이터만 보냅니다.
API 키는 `settings.json`에 저장하지 않고 환경 변수로만 읽습니다. 안전성/평가 API를
추가하더라도 규칙 엔진의 판정은 권위 있게 유지하고, 외부 응답은 보고서에 원문으로 기록하지 않습니다.

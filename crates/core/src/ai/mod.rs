//! AI review layer (optional). The rule engine is fully functional without
//! any model; this layer re-reviews "needs review" findings using models
//! downloaded from Hugging Face (see [`crate::models`]).
//!
//! v0.1 status: prompt building + answer parsing are implemented and tested
//! ([`prompt`]); the llama.cpp (GGUF judge) and ONNX Runtime (NER) inference
//! runtimes are wired in v0.2 behind the `ai-llama` / `ai-onnx` cargo
//! features. Model download/verification/offline preparation works today.
pub mod prompt;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::{AppPaths, ReviewMode, Settings};
use crate::models::{catalog::ModelKind, ModelManager};
use crate::rules::PiiType;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiStatus {
    pub enabled: bool,
    /// "none" | "gguf" (set when the runtime is compiled in v0.2)
    pub judge_backend: String,
    pub judge_model: Option<String>,
    pub ner_backend: String,
    pub ner_model: Option<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JudgeItem {
    pub id: u64,
    pub column: String,
    /// Masked value — the AI layer never sees raw PII.
    pub masked_value: String,
    pub candidates: Vec<PiiType>,
    pub context_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JudgeOutcome {
    pub id: u64,
    pub chosen: Option<PiiType>,
    pub confidence: f64,
    pub raw: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NerEntity {
    pub label: String,
    pub start: usize,
    pub end: usize,
    pub score: f64,
}

pub struct AiEngine {
    status: AiStatus,
    judge_model_path: Option<PathBuf>,
    ner_model_dir: Option<PathBuf>,
}
impl AiEngine {
    /// Build the engine from settings + installed models. Never fails: when
    /// no model/backend is available the engine reports it via [`AiStatus`]
    /// and scans continue in rules-only mode.
    pub fn new(settings: &Settings, models: &ModelManager, _paths: &AppPaths) -> Self {
        let mut status = AiStatus {
            enabled: settings.ai_enabled && settings.ai_review_mode != ReviewMode::None,
            judge_backend: "none".into(),
            judge_model: None,
            ner_backend: "none".into(),
            ner_model: None,
            notes: Vec::new(),
        };
        let mut judge_model_path = None;
        let mut ner_model_dir = None;

        if let Some(key) = settings.active_judge_model.as_deref() {
            match models.find(key) {
                Some(m) if m.kind == ModelKind::JudgeGguf => {
                    let path = models.primary_path(&m);
                    if path.as_ref().is_ok_and(|p| p.is_file()) && models.verify(&m) {
                        judge_model_path = Some(path.expect("path validated above"));
                        status.judge_model = Some(m.display_name.clone());
                        #[cfg(feature = "ai-llama")]
                        {
                            status.judge_backend = "gguf".into();
                        }
                        #[cfg(not(feature = "ai-llama"))]
                        status.notes.push(format!(
                            "판정 모델 '{}' 설치/검증 완료 — 추론 런타임(ai-llama)은 v0.2에서 활성화됩니다.",
                            m.display_name
                        ));
                    } else {
                        status.notes.push(format!(
                            "판정 모델 '{}' 파일 없음/검증 실패 — Models 뷰에서 다시 다운로드하세요.",
                            m.display_name
                        ));
                    }
                }
                Some(_) => status
                    .notes
                    .push("활성 판정 모델이 JudgeGguf 종류가 아닙니다.".into()),
                None => status.notes.push(format!(
                    "활성 판정 모델 '{key}'이(가) 설치되어 있지 않습니다."
                )),
            }
        }

        if let Some(key) = settings.active_ner_model.as_deref() {
            match models.find(key) {
                Some(m) if m.kind == ModelKind::NerOnnx => {
                    let dir = models.model_dir(&m.key);
                    if dir.as_ref().is_ok_and(|d| d.is_dir()) && models.verify(&m) {
                        ner_model_dir = Some(dir.expect("dir validated above"));
                        status.ner_model = Some(m.display_name.clone());
                        #[cfg(feature = "ai-onnx")]
                        {
                            status.ner_backend = "onnx".into();
                        }
                        #[cfg(not(feature = "ai-onnx"))]
                        status.notes.push(format!(
                            "NER 모델 '{}' 설치/검증 완료 — 추론 런타임(ai-onnx)은 v0.2에서 활성화됩니다.",
                            m.display_name
                        ));
                    } else {
                        status.notes.push(format!(
                            "NER 모델 '{}' 파일 없음/검증 실패 — Models 뷰에서 다시 다운로드하세요.",
                            m.display_name
                        ));
                    }
                }
                Some(_) => status
                    .notes
                    .push("활성 NER 모델이 NerOnnx 종류가 아닙니다.".into()),
                None => status.notes.push(format!(
                    "활성 NER 모델 '{key}'이(가) 설치되어 있지 않습니다."
                )),
            }
        }

        Self {
            status,
            judge_model_path,
            ner_model_dir,
        }
    }

    pub fn status(&self) -> &AiStatus {
        &self.status
    }

    /// True when at least one inference backend is compiled AND a model is
    /// installed+verified. v0.1: always false (runtimes land in v0.2).
    pub fn inference_available(&self) -> bool {
        #[cfg(feature = "ai-llama")]
        if self.judge_model_path.is_some() {
            return true;
        }
        #[cfg(feature = "ai-onnx")]
        if self.ner_model_dir.is_some() {
            return true;
        }
        false
    }

    /// Batch-judge ambiguous cells. v0.1: returns an error explaining that
    /// the runtime is not wired yet; callers must treat AI review as
    /// optional and keep rule verdicts (same policy as the legacy system).
    pub async fn judge_cells(&self, items: &[JudgeItem]) -> anyhow::Result<Vec<JudgeOutcome>> {
        let Some(path) = &self.judge_model_path else {
            anyhow::bail!("no judge model installed/verified");
        };
        #[cfg(feature = "ai-llama")]
        {
            return crate::ai::gguf::judge(path, items).await;
        }
        #[cfg(not(feature = "ai-llama"))]
        {
            let _ = (path, items);
            anyhow::bail!(
                "GGUF inference runtime not compiled in this build (feature `ai-llama`, planned v0.2). Rule verdicts remain authoritative."
            )
        }
    }

    /// Token-classification NER over one text. v0.1: same policy as
    /// [`Self::judge_cells`].
    pub async fn ner(&self, text: &str) -> anyhow::Result<Vec<NerEntity>> {
        let Some(dir) = &self.ner_model_dir else {
            anyhow::bail!("no NER model installed/verified");
        };
        #[cfg(feature = "ai-onnx")]
        {
            return crate::ai::onnx::ner(dir, text).await;
        }
        #[cfg(not(feature = "ai-onnx"))]
        {
            let _ = (dir, text);
            anyhow::bail!(
                "ONNX inference runtime not compiled in this build (feature `ai-onnx`, planned v0.2)."
            )
        }
    }
}

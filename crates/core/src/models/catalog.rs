//! Curated model catalog: what piiscan recommends out of the box and why.
//! Every repo/file below was verified to exist on Hugging Face (2026-12).
//! Download and verification are available; local GGUF/ONNX inference is not implemented.
use serde::{Deserialize, Serialize};

/// Inference role of a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    /// Token-classification / NER model running on ONNX Runtime.
    NerOnnx,
    /// Instruction-tuned LLM (GGUF) used as the judgment model
    /// (JEVS-style: state + question + options → per-option probability).
    JudgeGguf,
}

impl ModelKind {
    pub fn label_ko(self) -> &'static str {
        match self {
            ModelKind::NerOnnx => "NER 모델 (ONNX)",
            ModelKind::JudgeGguf => "판정 LLM (GGUF)",
        }
    }
    pub fn label_en(self) -> &'static str {
        match self {
            ModelKind::NerOnnx => "NER model (ONNX)",
            ModelKind::JudgeGguf => "Judge LLM (GGUF)",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CatalogModel {
    /// Stable local id used as the install directory name.
    pub key: &'static str,
    /// Hugging Face repo id.
    pub repo: &'static str,
    pub display_name: &'static str,
    pub kind: ModelKind,
    /// Repo-relative files to download (model + tokenizer etc.).
    pub files: &'static [&'static str],
    pub size_hint: &'static str,
    pub min_ram_gb: u32,
    pub license: &'static str,
    pub languages: &'static [&'static str],
    /// Show as a starred recommendation in the Models view.
    pub recommended: bool,
    /// false → listed for information but not directly runnable (needs
    /// conversion); download is disabled in the UI.
    pub runnable: bool,
    pub purpose_ko: &'static str,
    pub purpose_en: &'static str,
    pub notes_ko: &'static str,
}

impl CatalogModel {
    pub fn url(&self) -> String {
        format!("https://huggingface.co/{}", self.repo)
    }
}

/// The built-in recommendation catalog.
pub fn catalog() -> Vec<CatalogModel> {
    vec![
        CatalogModel {
            key: "qwen2.5-0.5b-instruct-q4_k_m",
            repo: "bartowski/Qwen2.5-0.5B-Instruct-GGUF",
            display_name: "Qwen2.5-0.5B-Instruct Q4_K_M",
            kind: ModelKind::JudgeGguf,
            files: &["Qwen2.5-0.5B-Instruct-Q4_K_M.gguf"],
            size_hint: "~400 MB",
            min_ram_gb: 4,
            license: "Apache-2.0",
            languages: &["ko", "en", "multilingual"],
            recommended: true,
            runnable: true,
            purpose_ko: "향후 판정 LLM용 모델 파일 (현재 추론 미지원)",
            purpose_en: "Future judge LLM model file (inference unavailable in this version)",
            notes_ko: "가장 가벼운 판정 모델. 현재는 다운로드·검증만 지원합니다.",
        },
        CatalogModel {
            key: "qwen2.5-1.5b-instruct-q4_k_m",
            repo: "bartowski/Qwen2.5-1.5B-Instruct-GGUF",
            display_name: "Qwen2.5-1.5B-Instruct Q4_K_M",
            kind: ModelKind::JudgeGguf,
            files: &["Qwen2.5-1.5B-Instruct-Q4_K_M.gguf"],
            size_hint: "~1.0 GB",
            min_ram_gb: 8,
            license: "Apache-2.0",
            languages: &["ko", "en", "multilingual"],
            recommended: true,
            runnable: true,
            purpose_ko: "향후 고정확도 판정 LLM용 모델 파일 (현재 추론 미지원)",
            purpose_en: "Future higher-accuracy judge LLM model file (inference unavailable)",
            notes_ko: "0.5B 대비 판정 품질이 높습니다. 현재는 다운로드·검증만 지원합니다.",
        },
        CatalogModel {
            key: "gemma-3-1b-it-q4_k_m",
            repo: "ggml-org/gemma-3-1b-it-GGUF",
            display_name: "Gemma-3-1B-Instruct Q4_K_M",
            kind: ModelKind::JudgeGguf,
            files: &["gemma-3-1b-it-Q4_K_M.gguf"],
            size_hint: "~760 MB",
            min_ram_gb: 8,
            license: "Gemma license",
            languages: &["ko", "en", "multilingual"],
            recommended: false,
            runnable: true,
            purpose_ko: "향후 판정 LLM 대안 (Google Gemma 3, 현재 추론 미지원)",
            purpose_en: "Future alternative judge LLM (Google Gemma 3, inference unavailable)",
            notes_ko: "다국어 지원이 우수하나 Gemma 라이선스 확인이 필요합니다.",
        },
        CatalogModel {
            key: "korean-ner-electra-onnx",
            repo: "Jsfumato/korean-ner-onnx",
            display_name: "Korean NER (Electra, ONNX)",
            kind: ModelKind::NerOnnx,
            files: &["onnx/model.onnx", "tokenizer.json", "config.json"],
            size_hint: "~450 MB",
            min_ram_gb: 2,
            license: "Apache-2.0",
            languages: &["ko"],
            recommended: true,
            runnable: true,
            purpose_ko: "향후 한국어 NER 보조 판정용 모델 파일 (현재 추론 미지원)",
            purpose_en: "Future Korean NER assistance model file (inference unavailable)",
            notes_ko: "한국어 특화 경량 NER. 현재는 다운로드·검증만 지원하며 셀 판정에는 사용하지 않습니다.",
        },
        CatalogModel {
            key: "multilingual-ner-distilbert-onnx",
            repo: "Xenova/distilbert-base-multilingual-cased-ner-hrl",
            display_name: "Multilingual NER (DistilBERT, ONNX)",
            kind: ModelKind::NerOnnx,
            files: &[
                "onnx/model_quantized.onnx",
                "tokenizer.json",
                "config.json",
                "vocab.txt",
            ],
            size_hint: "~70 MB",
            min_ram_gb: 2,
            license: "see repository",
            languages: &["multilingual"],
            recommended: false,
            runnable: true,
            purpose_ko: "향후 다국어 NER 보조용 모델 파일 (현재 추론 미지원)",
            purpose_en: "Future multilingual NER assistance model file (inference unavailable)",
            notes_ko: "transformers.js 에코시스템의 양자화 ONNX. 현재는 다운로드·검증만 지원합니다.",
        },
        CatalogModel {
            key: "korean-pii-ner-roberta",
            repo: "vmaca123/korean-pii-ner-v3",
            display_name: "Korean PII-NER (RoBERTa, KLUE finetune)",
            kind: ModelKind::NerOnnx,
            files: &[
                "model.safetensors",
                "tokenizer.json",
                "config.json",
                "label_map.json",
            ],
            size_hint: "~1.3 GB",
            min_ram_gb: 8,
            license: "CC-BY-SA-4.0",
            languages: &["ko"],
            recommended: false,
            runnable: false,
            purpose_ko: "향후 개인정보 특화 NER (KLUE RoBERTa 파인튜닝, 현재 추론 미지원)",
            purpose_en: "Future PII-specialized NER (KLUE RoBERTa finetune, inference unavailable)",
            notes_ko: "PyTorch safetensors 형태 — ONNX 변환이 필요합니다 (로드맵). 현재는 참고용 목록 전용입니다.",
        },
    ]
}

pub fn find(key: &str) -> Option<CatalogModel> {
    catalog().into_iter().find(|m| m.key == key)
}

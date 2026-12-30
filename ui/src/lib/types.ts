// Tauri command payload types — serde snake_case field names as-is.
// Rust structs are frozen; unknown/optional fields are rendered defensively.

export type ConnectionKind = 'sqlite' | 'postgres' | 'mysql';

export interface ConnectionConfig {
  id?: string;
  name: string;
  kind: ConnectionKind;
  /** Rust Option<String> serializes None as null over IPC. */
  host?: string | null;
  port?: number | null;
  /** Rust field name is `username` (serde snake_case over IPC). */
  username?: string | null;
  password?: string | null;
  database?: string | null;
  /** Rust field name is `sqlite_path`. */
  sqlite_path?: string | null;
  /** Whether a credential is stored (keychain/fallback). Redacted DTO only. */
  has_password?: boolean;
  created_at?: string;
}

export interface TestResult {
  ok?: boolean;
  /** Rust: server_version (Option<String>). */
  server_version?: string;
  /** Rust: latency_ms (u128). */
  latency_ms?: number;
  error?: string;
  [key: string]: unknown;
}

export interface TableInfo {
  schema: string;
  name: string;
  kind: 'TABLE' | 'VIEW';
  comment?: string;
  row_estimate?: number;
}

export interface ColumnInfo {
  schema: string;
  table: string;
  name: string;
  position: number;
  data_type: string;
  is_nullable: boolean;
  is_primary_key: boolean;
  max_length?: number;
  comment?: string;
}

export type ModelKind = 'ner_onnx' | 'judge_gguf';

export interface CatalogModel {
  key: string;
  repo: string;
  display_name: string;
  kind: ModelKind;
  files: string[];
  size_hint: string | number;
  min_ram_gb: number;
  license: string;
  languages: string[];
  recommended: boolean;
  runnable: boolean;
  purpose_ko: string;
  purpose_en: string;
  notes_ko: string;
}

export interface InstalledModel {
  key: string;
  repo: string;
  file: string;
  files: string[];
  display_name: string;
  kind: ModelKind;
  size_bytes: number;
  sha256?: string;
  installed_at: string;
  source: string;
}

export interface HubModel {
  id: string;
  downloads: number;
  likes: number;
  pipeline_tag?: string;
  description?: string;
}

export interface HubFileInfo {
  rfilename: string;
  size: number | null;
}

export interface Settings {
  language: 'ko' | 'en';
  scan_batch_size: number;
  scan_max_rows: number;
  scan_sample_rate: number;
  keep_detail_hits: number;
  ai_enabled: boolean;
  ai_review_mode: 'selective' | 'all' | 'none';
  ai_max_reviews_per_run: number;
  ai_cell_batch_size: number;
  active_judge_model?: string | null;
  active_ner_model?: string | null;
}

export interface AiStatus {
  enabled: boolean;
  judge_backend: string;
  judge_model?: string | null;
  ner_backend: string;
  ner_model?: string | null;
  notes: string[];
}

export interface DownloadProgress {
  file: string;
  downloaded: number;
  total: number;
}

export interface ReleaseStatus {
  current_version: string;
  latest_version: string;
  release_url: string;
  published_at?: string | null;
  update_available: boolean;
}

// ---- Scan types: canonical per docs/spec-ui.md REVISED block (backend-frozen) ----

export type ScanMode = 'meta_only' | 'full';

export type ScanStatus = 'pending' | 'running' | 'paused' | 'done' | 'failed' | 'cancelled';

export interface ScanOptions {
  mode: ScanMode;
  /** "schema.table" strings; empty array = all tables */
  tables: string[];
  batch_size: number;
  /** 0 = unlimited */
  max_rows: number;
  /** 1.0 = every row */
  sample_rate: number;
  ai_review: boolean;
  include_clean: boolean;
}

export interface ScanProgress {
  run_id: string;
  status: ScanStatus;
  current_table: string | null;
  tables_total: number;
  tables_done: number;
  rows_scanned: number;
  findings_total: number;
  rows_in_table: number;
  message: string;
}

export interface Finding {
  pii_type: string;
  confidence: number;
  source: string;
  detail: string;
  span: [number, number] | null;
}

export interface LocatedFinding {
  row_no: number;
  /** Salted fingerprint of the key column value — never the raw value. */
  row_key: string;
  /** Primary-key metadata; values are masked, never raw. */
  pk_columns?: string[];
  pk_previews?: string[];
  column: string;
  /** Masked preview of the detected cell value (privacy::mask_value). */
  masked_preview?: string;
  finding: Finding;
  /** AI second-pass verdict: "confirmed" | "rule" | null (pass not run). */
  ai_verdict?: string | null;
}

export interface RowAnalysis {
  row_no: number;
  /** Salted fingerprint, never the raw row key. */
  row_key: string;
  has_pii: boolean;
  /** Evidence flags; needs_review must be checked for confidence/context. */
  has_direct_identifier: boolean;
  has_identifying_pair: boolean;
  has_sensitive_data: boolean;
  needs_review: boolean;
  pii_types: string[];
  identifying_pairs: string[];
}

export interface MetaRisk {
  schema: string;
  table: string;
  column: string;
  data_type: string;
  comment: string | null;
  pii_type: string;
  reason: string;
  confidence: number;
}

export interface ScanSummary {
  run_id: string;
  connection_label: string;
  mode: ScanMode;
  status: ScanStatus;
  started_at: string;
  finished_at: string | null;
  tables_total: number;
  tables_done: number;
  rows_scanned: number;
  findings_total: number;
  duration_ms: number;
  ai_review_applied: boolean;
  ai_notes: string[];
}

export interface ScanTableResult {
  schema: string;
  table: string;
  rows_scanned: number;
  columns_scanned: number;
  findings: LocatedFinding[];
  meta_risks: MetaRisk[];
  error: string | null;
  duration_ms: number;
  /** True when findings were truncated by the keep_detail_hits retention cap. */
  findings_truncated?: boolean;
  /** Present for full scans; optional for compatibility with older payloads. */
  row_analysis?: RowAnalysis[];
  sensitive_review_required?: boolean;
}

export interface ScanResult {
  summary: ScanSummary;
  tables: ScanTableResult[];
}
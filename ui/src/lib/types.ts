// Tauri command payload types — serde snake_case field names as-is.
// Rust structs are frozen; unknown/optional fields are rendered defensively.

export type ConnectionKind = 'sqlite' | 'postgres' | 'mysql';

export interface ConnectionConfig {
  id?: string;
  name: string;
  kind: ConnectionKind;
  host?: string;
  port?: number;
  user?: string;
  password?: string;
  database: string;
  path?: string;
  options?: Record<string, unknown>;
}

export interface TestResult {
  ok?: boolean;
  message?: string;
  version?: string;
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

export interface Settings {
  language: 'ko' | 'en';
  scan_batch_size: number;
  scan_max_rows: number;
  scan_sample_rate: number;
  keep_detail_hits: number;
  keep_detail_samples: number;
  ai_enabled: boolean;
  ai_review_mode: 'selective' | 'all' | 'none';
  ai_max_reviews_per_run: number;
  ai_cell_batch_size: number;
  active_judge_model?: string;
  active_ner_model?: string;
}

export interface AiStatus {
  enabled: boolean;
  judge_backend: string;
  judge_model?: string;
  ner_backend: string;
  ner_model?: string;
  notes: string[];
}

export interface ScanTarget {
  schema: string;
  table: string;
  key_column?: string;
}

export interface ScanOptions {
  targets: ScanTarget[];
  run_name?: string;
}

export type ScanState = 'running' | 'done' | 'cancelled' | 'failed';

export interface ScanProgress {
  run_id: string;
  state: ScanState;
  phase: string;
  total_units: number;
  done_units: number;
  rows_scanned: number;
  hits: number;
  message: string;
  error?: string;
}

export interface DownloadProgress {
  file: string;
  downloaded: number;
  total: number;
}

// Result payload shape is not frozen; render every field defensively.
export interface PiiTypeAgg {
  pii_type?: string;
  type?: string;
  count?: number;
  hits?: number;
  [key: string]: unknown;
}

export interface MaskedSample {
  table?: string;
  column?: string;
  pii_type?: string;
  row?: number;
  original?: string;
  masked?: string;
  value?: string;
  [key: string]: unknown;
}

export interface TableStats {
  schema?: string;
  table?: string;
  name?: string;
  rows?: number;
  rows_scanned?: number;
  hits?: number;
  [key: string]: unknown;
}

export interface ScanResult {
  run_id?: string;
  run_name?: string;
  state?: string;
  started_at?: string;
  finished_at?: string;
  duration_ms?: number;
  rows_scanned?: number;
  hits?: number;
  tables?: TableStats[];
  pii_types?: PiiTypeAgg[];
  samples?: MaskedSample[];
  ai_notes?: string[];
  [key: string]: unknown;
}
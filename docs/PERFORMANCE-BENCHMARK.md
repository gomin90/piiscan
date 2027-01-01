# Piiscan P4 성능 벤치마크 및 기업 운영 검토

기준일: 2027-01-01
대상 버전: `piiscan-cli 0.9.0`
측정 호스트: Apple M5 Pro (arm64, 18 cores, 64 GiB RAM), macOS 27.4 (26D5036l)
SQLite: 3.54.0 (Python 3.9.6 `sqlite3` 모듈)
벤치마크 CLI 바이너리 SHA-256: `76e6d9e75b15c23d979d2538ec066440e9fad495fd8b68c9a719fb4f9de9d699`

> 이 문서는 P4의 실측 결과와 한계를 기록한다. **실제 측정값과 추정치, 미수행 항목을
> 구분**하며 측정하지 않은 규모의 처리량을 추정해 지원 규모로 주장하지 않는다.
> 수치는 위 단일 호스트·단일 합성 데이터셋 조건의 결과이며 범용 SLA가 아니다.

## 1. 방법론

### 1.1 측정 도구와 산출물

- 생성기: `scripts/bench/gen-sqlite.py` (Python 표준 라이브러리만 사용)
  - 스키마: `records(id INTEGER PRIMARY KEY, email TEXT, phone TEXT, note TEXT, created_at TEXT)`
  - WAL 모드, 배치 트랜잭션, `ANALYZE`, 결정론적 seed 기반 합성 데이터(실제 PII 없음)
  - 합성 PII는 `dirty_ratio=0.01`로 무작위 표본이 아니라 `i % 1000 < 10`인 결정론적
    행에만 넣었다. 각 dirty 행에는 `@example.com` 이메일과 합성 `010-XXXX-XXXX`
    전화번호가 들어가므로 이 데이터셋에서는 dirty 행당 2건의 finding이 나온다.
- 실행 하네스: `scripts/bench/run-bench.py` (`schema_version: 1`)
  - 릴리스 빌드 CLI를 매 회차 새로운 `PIISCAN_HOME`으로 실행한다.
  - 각 회차 전 `conn add --kind sqlite`로 연결을 등록하고
    `scan --conn bench --mode <full|meta> --json`을 실행한다.
  - 측정값:
    - `wall_seconds`: 스캔 서브프로세스 주변의 단조 벽시계 시간(`time.monotonic`,
      `/usr/bin/time -l` 래퍼 포함)
    - `cli_duration_ms`: CLI가 JSON `summary.duration_ms`에 보고한 값
    - `peak_rss_bytes`: macOS `/usr/bin/time -l`의
      `maximum resident set size`(바이트)로 측정. 도구/라인이 없으면 `null`이며
      추정하지 않는다.
    - `sidecar_bytes`: `<PIISCAN_HOME>/runs/<run_id>.sqlite` 파일의 stat 크기(내용 미조회)
    - `rows_fetched`, `rows_sampled`, `rows_analyzed`, `rows_scanned`,
      `findings_total`, `tables_total`, `status`, `exit_code`
  - stdout은 단일 JSON 보고서이며 진단 로그는 `--verbose`일 때만 stderr로 나간다.
    모든 회차에서 `stdout_parse: "full"`로 파싱되어 CLI stdout에 비-JSON 로그가
    섞이지 않음을 확인했다(WARN→stdout 수정 반영).
- 실행 조건:
  - CLI 기본값: `--batch-size 5000`, `--sample-rate 1.0`, `--max-rows 0`, AI review 미사용
  - `full`은 모든 행을 읽고 분석, `meta`는 스키마/컬럼 메타데이터만 읽음
  - SQLite 원본은 `?mode=ro` 읽기 전용으로 열림
  - `repeats=1` (각 모드 1회 실측)
  - 모든 회차 `status=done`, `tables_total=1`, `exit_code=0`
  - `full` 회차의 `rows_fetched = rows_analyzed = rows_scanned = 데이터 행 수`,
    `findings_total = dirty_rows × 2`를 확인했다.

### 1.2 데이터셋 생성 (별도 실측)

스캔 하네스는 이미 생성된 픽스처를 `--reuse`로 재사용했다. 따라서 하네스 보고서의
`generation_seconds`는 `null`이고, 아래 생성 시간은 동일 픽스처를 만들 때
`scripts/bench/gen-sqlite.py --force`를 직접 실행해 **별도로 실측한 값**이다.
`--reuse`의 `dirty_rows`는 생성기 결정론 공식으로 계산된 값이며 하네스 보고서에도
`dirty_rows_source`로 표기된다.

| 행 수 | dirty ratio | dirty rows | DB 파일 크기 (bytes) | DB 파일 크기 (MiB) | 생성 wall (실측) |
|---:|---:|---:|---:|---:|---:|
| 1,000,000 | 0.01 | 10,000 | 61,497,344 | 58.7 | 2.196 s |
| 10,000,000 | 0.01 | 100,000 | 640,311,296 | 610.7 | 21.74 s |
| 100,000,000 | 0.01 | 1,000,000 | 6,531,964,928 | 6,083.5 (6.08 GiB) | 238.404 s |

### 1.3 재현 명령

```bash
cargo build --release -p piiscan-cli

# 픽스처 생성 (예: 1,000,000행)
python3 scripts/bench/gen-sqlite.py \
  --rows 1000000 --out <work-dir>/sqlite-1000000-dirty0.01.db \
  --dirty-ratio 0.01 --seed 0 --force

# 스캔 실측 (생성된 픽스처 재사용)
python3 scripts/bench/run-bench.py \
  --cli target/release/piiscan-cli \
  --work-dir <work-dir> \
  --rows 1000000 --modes full,meta --dirty-ratio 0.01 \
  --reuse --output <work-dir>/report-1m.json
```

## 2. 스캔 실측 결과

### 2.1 100만 / 1,000만 행

| 행 수 | 모드 | 상태 | wall (s) | CLI duration (ms) | 처리량 (rows/s, wall 기준) | fetched / analyzed | findings | peak RSS (MiB) | sidecar (MiB) |
|---:|---|---|---:|---:|---:|---:|---:|---:|---:|
| 1,000,000 | full | done | 12.441 | 12,375 | 80,379 | 1,000,000 / 1,000,000 | 20,000 | 77.9 | 9.71 |
| 1,000,000 | meta | done | 0.1097 | 6 | n/a | 0 / 0 | 2 (메타데이터 위험) | 13.8 | 0.10 |
| 10,000,000 | full | done | 121.807 | 121,689 | 82,097 | 10,000,000 / 10,000,000 | 200,000 | 79.5 | 46.2 |
| 10,000,000 | meta | done | 0.1092 | 8 | n/a | 0 / 0 | 2 (메타데이터 위험) | 13.8 | 0.10 |

- `sidecar` MiB: 1M full `10,182,656` bytes, 10M full `48,467,968` bytes,
  meta `106,496` bytes를 1 MiB=1,048,576 bytes로 환산했다.
- `peak_rss`: 1M full `81,657,856` bytes, 10M full `83,394,560` bytes,
  1M meta `14,499,840` bytes, 10M meta `14,483,456` bytes.

### 2.2 1억 행

| 행 수 | 모드 | 상태 | wall (s) | CLI duration (ms) | 처리량 (rows/s, wall 기준) | fetched / analyzed | findings | peak RSS (MiB) | sidecar (MiB) |
|---:|---|---|---:|---:|---:|---:|---:|---:|---:|
| 100,000,000 | full | done | 1,269.303 | 1,269,255 | 78,783 | 100,000,000 / 100,000,000 | 2,000,000 | 78.8 | 411.25 |
| 100,000,000 | meta | done | 0.1119 | 6 | n/a | 0 / 0 | 2 (메타데이터 위험) | 13.7 | 0.10 |

- 100M full은 1회 실측이다(wall 21분 9초). `sidecar`는 `431,226,880` bytes,
  full peak RSS는 `82,673,664` bytes, meta peak RSS는 `14,368,768` bytes다.
- 100M에서도 `rows_fetched = rows_analyzed = rows_scanned = 100,000,000`,
  `findings_total = 2,000,000`, `status=done`, `exit_code=0`,
  `stdout_parse="full"`을 확인했다.

### 2.3 관찰

- **full 스캔은 측정 구간에서 행 수에 거의 선형으로 비례했다.** 10M은 1M 대비 행 수
  10배에 wall 9.79배(12.441 → 121.807 s), 100M은 10M 대비 10배에 wall 10.42배
  (121.807 → 1,269.303 s)였다. 처리량은 1M 80,379, 10M 82,097, 100M 78,783
  rows/s(wall 기준)로 약 7.9만~8.2만 rows/s 범위다.
- **메모리는 행 수 증가에 거의 영향을 받지 않았다.** full 스캔 peak RSS는 1M
  77.9 MiB, 10M 79.5 MiB, 100M 78.8 MiB로 100배 데이터에서도 77~80 MiB 범위를
  유지했다. 이는 배치/페이지 단위 처리와 상세 보존 상한(`keep_detail_hits` 기본
  20,000)이 작동함을 보여준다. 다만 이는 이 합성 스키마·단일 테이블 조건의 관측치다.
- **meta 스캔은 행 수와 무관하게 약 0.11초, 13.7~13.8 MiB RSS였다.** 셀을 읽지 않는
  메타데이터 경로임을 수치가 뒷받침한다.
- **sidecar 크기는 행 수보다 느리게 증가하지만 절대량은 커진다.** 1M 9.71 MiB →
  10M 46.2 MiB → 100M 411.25 MiB로, 100M은 1M의 약 42.3배였다. sidecar에는 실행
  요약·테이블/컬럼 집계·보존 샘플 등이 들어가며, finding 수와 보존 정책에 따라
  달라지므로 용량 계획은 보수적으로 해야 한다.
- 100M 결과는 위 2.2절의 단일 실측값이며, 다른 규모/스키마에 대한 보편적 성능으로
  일반화하지 않는다.

## 3. 미수행 항목과 한계

- **PostgreSQL/MySQL 대용량 벤치마크는 수행하지 않았다.** 이번 P4에서는 실서버
  통합 테스트로 정확성만 검증했다(4절 참고). PG/MySQL의 처리량·메모리·sidecar
  크기를 이 SQLite 수치로 추정하지 않는다.
- **1억 행 초과(예: 10억 행)는 측정하지 않았다.**
- **반복 측정 통계가 없다.** 모든 셀은 `repeats=1`이며 1M/10M/100M 각 모드 1회
  실측값이다. 평균/분산/신뢰구간을 주장하지 않는다. 호스트의 다른 작업 부하와
  파일시스템 캐시 상태에 따라 wall 값은 달라질 수 있다.
- **합성 데이터셋 하나만 측정했다.** 단일 INTEGER PK 테이블, 문자열 5컬럼, 1% dirty
  비율, 30~200자 수준의 짧은 값이다. 복합 PK, PK 없음(OFFSET fallback), 큰 텍스트,
  바이너리 컬럼, 다중 테이블, 높은 dirty 비율, `--sample-rate < 1`, AI review,
  네트워크 DB 지연은 처리량 실측에 포함되지 않았다.
- **Tauri 데스크톱 GUI 런타임/패키징 E2E는 이번 측정에 포함되지 않았다.** 벤치마크는
  CLI와 동일한 core 파이프라인을 사용하지만 GUI IPC·렌더링 비용은 별도다.
- **Windows/Linux 호스트 측정은 하지 않았다.** Docker PostgreSQL 16.16/MySQL 8.4.13
  실서버 통합 테스트만 Linux 컨테이너에서 실행했다.
- **파티션 테이블 바이트 추정의 한계:** PostgreSQL 파티션 부모에 대한
  `pg_total_relation_size`는 자식 파티션 저장소를 합산하지 않아 통합 테스트에서
  바이트 추정치가 0으로 관측됐다. 행 추정치와 파티션 플래그는 ANALYZE 후 각각
  양수/`true`임을 확인했다.

## 4. P4 검증 테스트 요약

### 4.1 실서버 통합 테스트 (env-gated)

`scripts/db-test-env.sh up`으로 기동한 `postgres:16-alpine`(16.16)과
`mysql:8.4`(8.4.13)에 대해 다음을 실제로 실행했다.

```bash
PIISCAN_TEST_PG_URL=postgres://piiscan:piiscan_test_pw@127.0.0.1:55432/piiscan_test \
PIISCAN_TEST_MYSQL_URL=mysql://piiscan:piiscan_test_pw@127.0.0.1:53306/piiscan_test \
cargo test -p piiscan-core --test db_integration -- --nocapture
```

- 두 테스트 모두 skip 없이 실행되어 통과했다.
- 검증 범위:
  - `test_connection` 성공 및 `server_version` 존재
  - `list_schemas` / `list_tables` / `list_columns`의 컬럼·nullable·단일/복합 PK 순서
  - 플래너의 카탈로그 행/바이트 추정치(비음수), 인덱스 수 > 0, 파티션 플래그
  - 정수 PK·텍스트 PK·복합 PK keyset 페이지네이션과 PK 없음 테이블의 OFFSET fallback
  - `batch_size=3`으로 배치 경계를 넘는 45행 전체 fetch/analyze 및 합성 PII 탐지
  - 영속 sidecar 생성, `ResultStore` 요약/샘플 조회, 마스킹된 샘플에 원본 합성
    이메일/RRN이 남지 않음
- 환경변수가 없으면 각 테스트는 명시적 skip 메시지를 출력하고 통과한다.
- 수정한 실제 버그:
  - sqlx `Any`는 플레이스홀더를 변환하지 않으므로 PostgreSQL `$n`, MySQL `?`,
    SQLite `?n`을 방언별로 생성하도록 수정(`metadata.rs`, `stream.rs`, `planner.rs`)
  - MySQL 테이블/컬럼/PK 조회 및 스트리밍 스캔이 `$1`/`?1`로 실패하던 문제
  - PG/MySQL 플래너 catalog/index/partition 조회가 `?1` 오류를 조용히 삼키던 문제
  - 텍스트 캐스트 별칭이 keyset `ORDER BY`를 문자열 정렬로 바꾸던 문제
  - PG `reltuples`(REAL) 디코딩 및 `-1`(통계 미수집)을 음수 추정치로 노출하지 않도록 처리
  - PG `indexrelid` OID 디코딩 실패로 인덱스 수가 0으로 fallback 되던 문제
  - CLI tracing writer를 stderr로 보내 `--json` stdout을 순수 JSON으로 유지

### 4.2 기존 운영 시나리오 테스트

`cargo test --workspace`에서 SQLite 기반으로 다음이 계속 통과한다.

- 취소/쿼리 타임아웃(`p0_reader_cancellation_and_query_timeout`,
  `p0_cancelled_run_has_terminal_result`, `p1_cancel_waits_for_final_persistent_progress`)
- 부분 실패/전체 실패 상태와 테이블 오류 격리(`p0_table_errors_produce_partial_and_failed_statuses`,
  `p1_table_errors_are_persisted`)
- PK 없음 OFFSET fallback, nullable 복합 PK fallback, 긴 텍스트 상한
  (`p0_no_pk_fallback_and_long_text_are_bounded`,
  `p0_nullable_composite_pk_falls_back_without_losing_rows`)
- 바이너리 컬럼 제외, datetime 컬럼 캐스트, 민감 메타데이터/행 플래그
  (`scan_sqlite.rs`)
- 읽기 전용 SQLite URL, 존재하지 않는 파일을 생성하지 않음, 특수문자 경로
  (`db::connection::tests`)
- 영속 sidecar 조회/필터/페이지, 마스킹 HTML/CSV/JSONL export와 export 취소,
  원시 CSV의 영속 스캔 거부, 보존 상한과 truncation 플래그
  (`scan_p1.rs`, `scan_p2.rs`, `retention_cap.rs`, `result_filters.rs`, `scan_p3.rs`)
- 비밀번호 미저장 저장/직렬화, legacy plaintext scrub, env/session 주입, TLS URL parser
  검증 및 sidecar 삭제/보존 정책 (`db::connection::tests`, `sidecar_retention.rs`)

UI 검증은 `npm --prefix ui run check`, `npm --prefix ui run build`,
`node --test tests/*.test.ts`, `npx tsc --noEmit`로 통과했다.

## 5. 기업 운영 검토

### 5.1 보안·프라이버시 통제 (코드 기준 확인 사실)

| 항목 | 현재 구현 | 운영 관점 판단 |
|---|---|---|
| SQLite 원본 접근 | `sqlite:<encoded>?mode=ro`, 없는 파일은 오류이며 생성하지 않음. 단위 테스트 존재 | 조회 전용 보장 확인됨 |
| PostgreSQL/MySQL 원본 접근 | 코드에서 세션 `READ ONLY` 트랜잭션 강제 없음. 메타데이터/조회 SELECT만 수행 | **DB 계정을 읽기 전용 role로 제한하는 것이 필수**. 스캐너 코드만으로 변조 방지 보장 안 함 |
| 결과 저장 | `PIISCAN_HOME/runs/<run_id>.sqlite` sidecar에 마스킹 sample/통계만 저장. 실측 파일/디렉터리 권한은 `0600`/`0700`(Unix) | 원본 값 비보존 확인. 나이·개수·용량 보존 정책, 자동 purge, 실행 삭제 명령을 제공 |
| Export | 영속 스캔은 마스킹 HTML/CSV/JSONL만 허용, raw CSV는 거부. 레거시 경로만 명시적 raw CSV 유지 | 원시 PII 반출 위험은 레거시 경로에 한정. 레거시 경로 사용 금지 정책 필요 |
| CSV 수식 인젝션 | `csv_field`가 선행 `= + - @ \t \r`에 `'`를 붙여 무력화 | 통제 확인됨 |
| 로그/오류 | CLI tracing은 stderr. 오류 문자열은 `redact_for_log`와 사용자명 치환으로 마스킹. 비밀번호는 직렬화/로그에 미노출 | `--json` 자동화 안전. DB 오류 원문에 민감 정보가 섞일 수 있는 경계는 지속 점검 필요 |
| 보존 상한 | `keep_detail_hits` 기본 20,000, 컬럼별 sample 50, 초과 시 truncation 플래그. sidecar는 기본 30일/200개/1 GiB 정책으로 자동 정리 | 메모리·디스크 상한 확인. 각 sidecar 정책 값은 0으로 해당 차원을 비활성화할 수 있음 |
| CSP/렌더러 | `withGlobalTauri=false`, 엄격 CSP(`default-src 'self'`, `object-src 'none'`, `frame-ancestors 'none'`) | 통제 확인. `font-src`에 `https://cdn.jsdelivr.net` 허용되어 완전 에어갭 환경은 별도 검토 필요 |

### 5.2 자격증명 관리 — 주요 위험

- GUI(`crates/app/src/main.rs`)와 CLI(`crates/cli/src/main.rs`)는 사용자 요청에 따라
  `DisabledSecretStore`를 유지한다. `save_with_secrets`의 평문 fallback을 제거했으므로
  `connections.json`에는 비밀번호를 기록하지 않는다. GUI 입력값은 앱 프로세스의
  `runtime_secrets`에만 유지하고, CLI는 `--password-env`, 기본 `PIISCAN_DB_PASSWORD`,
  `--password-stdin`으로 실행마다 주입한다. 기존 `--password` flag는 호환성을 위해 유지하지만
  저장하지 않는다.
- 기존 평문 `connections.json`은 로드 시 keychain/store 마이그레이션을 시도하고, 불가하면
  메모리 사용과 별개로 파일에서 password 필드를 제거한다. 새 저장은 직렬화에서 password를
  제외한다. `ConnectionSummary`/`ConnectionConfig` 직렬화와 IPC에서도 비밀번호를 노출하지 않는다.
- 잔여 위험: 프로세스 메모리와 환경 변수는 여전히 credential 노출 경계가 있으므로
  기업 환경의 secret manager, 프로세스 권한, 로그 수집 정책을 별도 검토해야 한다. keychain을
  재활성화하지 않는 현재 구성에서도 디스크 평문 fallback은 제거됐다.

### 5.3 네트워크/TLS·DB 계정

- `ConnectionConfig`에 `ssl_mode`, CA/root 인증서, 클라이언트 인증서·개인 키 경로를
  추가했다. PostgreSQL은 `sslmode`와 `sslrootcert`/`sslcert`/`sslkey`, MySQL은
  `ssl-mode`와 `sslca`/`sslcert`/`sslkey`로 매핑한다. sqlx URL parser로 dialect별
  변환을 단위 테스트한다. SQLite는 TLS 설정을 거부한다. 테스트 컨테이너 자격증명은
  테스트 전용이며, 실제 배포는 서버가 요구하는 TLS 모드와 인증서를 사용해야 한다.
- PostgreSQL/MySQL 스캔은 애플리케이션 수준 읽기 전용 강제가 없으므로, 최소 권한의
  읽기 전용 계정(`SELECT`/카탈로그 조회만)과 별도 감사 로그를 권장한다.
- 연결 테스트는 10초 타임아웃, 행 fetch는 기본 30초 쿼리 타임아웃이 있다. 취소는
  50ms 폴링과 배치 경계에서 cooperative하게 동작하며, 드라이버가 서버 측 쿼리를
  즉시 중단한다고 보장하지 않는다.

### 5.4 신뢰성·데이터 규모 관점

- 실측 1M/10M/100M SQLite full 스캔에서 선형에 가까운 시간 증가와 거의 일정한 RSS를
  확인했다. 다만 단일 반복·합성 스키마 결과이므로 대규모 도입 전 사내 대표 스키마로
  자체 재측정이 필요하다. 100M 1회 스캔의 sidecar는 411.25 MiB였으므로 운영 디스크
  용량 계획에는 결과 보존 정책과 함께 반영해야 한다.
- 영속 재개(`resume_supported=false`)는 광고하지 않으며 checkpoint는 지문일 뿐 복원
  가능한 커서가 아니다. PK 없는 테이블의 OFFSET fallback은 재개 불가로 표시된다.
- sidecar는 실행마다 누적될 수 있지만, 이제 기본 30일/200개/1 GiB 정책과 수동
  `runs prune`/실행 삭제를 지원한다. 정책이 모든 차원을 0으로 설정하면 정리를 끈다.
  활성 handle/export 보호와 경로 검증을 테스트했다. 공유 `PIISCAN_HOME`에서도
  `runs/.locks/<run_id>.lock`의 OS 파일 잠금으로 다른 프로세스의 prune/delete와
  충돌을 방지한다. 잠금 취득은 nonblocking이며 충돌 시 삭제/스캔을 오류로
  중단한다. 공유 lease는 unlink를 막을 뿐 live export의 SQLite snapshot을
  보장하지 않으므로 일관된 보고서는 스캔 종료 후 내보내야 한다. 네트워크
  파일시스템의 잠금 지원과 잠금 실패 시 운영 동작은 배포 대상에서 별도 검증해야 한다.
- Windows/Linux 데스크톱 런타임과 Tauri GUI E2E는 아직 검증 범위 밖이다. macOS 단일
  호스트 실측만으로 타 OS 성능을 보장하지 않는다.

### 5.5 도입 전 권장 체크리스트

**필수(MUST)**

1. 환경 변수/stdin/session 주입 및 secret manager/프로세스 권한 정책 확정(디스크 평문 fallback은 제거됨)
2. 스캔 계정을 DB 읽기 전용 role로 최소 권한 제한(PG/MySQL), 필요 시 TLS 강제 경계 구성
3. `PIISCAN_HOME/runs` 보존 기간·개수·용량·삭제 절차·접근 권한 정책 수립(자동 purge와 수동 명령 제공)
4. 대표 사내 스키마(큰 테이블, 복합 PK, 고카디널리티/고 dirty 비율)로 1회 이상 자체
   벤치마크 및 디스크/메모리 상한 확인
5. Windows/Linux 포함 배포 대상 OS에서 GUI/CLI 스모크 테스트와 패키지 검증

**권장(SHOULD)**

1. 반복 측정과 장기 실행(수시간 이상) 관찰로 메모리/파일 핸들 누수 확인
2. PostgreSQL/MySQL 대용량 스캔 실측 및 쿼리 타임아웃/취소의 서버 측 동작 검증
3. sidecar 자동 보존 정책과 실행 삭제 UI/CLI의 운영 환경 동작을 추가 검증
4. 레거시 raw CSV export의 기업 정책상 비활성화 또는 경고 강화
5. 완전 에어갭 환경을 위해 CDN 폰트 의존 제거 검토

## 6. 결론

- 이번 P4에서 SQLite 1M/10M/100M 스캔을 **실측**했다. full 스캔은 약 7.9만~8.2만
  rows/s(100M 1,269.3초), peak RSS 약 78~80 MiB(100M 78.8 MiB)로 배치/상한 처리가
  메모리를 억제함을 확인했고, 1M/10M/100M 모두 완료 상태로 끝났다.
- MySQL/PostgreSQL은 대용량 성능을 측정하지 않았고, 대신 실서버 컨테이너에서
  메타데이터·플래너·keyset/offset 스캔·영속 결과의 정확성 통합 테스트를 통과시켰다.
- 이번 변경으로 디스크 평문 자격증명 fallback을 제거하고 TLS 연결 옵션, sidecar 보존
  정책과 실행 삭제를 구현했다. 여전히 PG/MySQL 읽기 전용 세션 강제는 애플리케이션 차원에서
  보장하지 않으며, Windows/Linux 및 Tauri GUI E2E는 미검증이다. 기업 배포 전에는
  read-only DB 계정, TLS 인증서, secret 운영 정책과 대상 OS 스모크 테스트를 확인해야 한다.

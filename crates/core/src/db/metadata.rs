//! Schema / table / column metadata discovery.
//! This is the data source for Function B (metadata-only PII analysis) and
//! for the GUI explorer tree.
use std::time::Duration;

use anyhow::{bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use sqlx::AnyPool;
use sqlx::Row as _;

use super::connection::DbKind;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableInfo {
    pub schema: String,
    pub name: String,
    /// "TABLE" or "VIEW"
    pub kind: String,
    pub comment: Option<String>,
    /// Best-effort row estimate (None when unknown/timeout).
    pub row_estimate: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnInfo {
    pub schema: String,
    pub table: String,
    pub name: String,
    pub position: i64,
    pub data_type: String,
    pub is_nullable: bool,
    pub is_primary_key: bool,
    /// One-based position in the table's primary-key constraint. 0 means not a PK.
    #[serde(default)]
    pub primary_key_position: i64,
    pub max_length: Option<i64>,
    pub comment: Option<String>,
}

/// List schemas (PostgreSQL/MySQL) or the single "main" schema (SQLite).
pub async fn list_schemas(kind: DbKind, pool: &AnyPool) -> Result<Vec<String>> {
    match kind {
        DbKind::Sqlite => Ok(vec!["main".to_string()]),
        DbKind::Postgres => {
            // Use pg_catalog.pg_namespace instead of information_schema.schemata:
            // it is never privilege-filtered and returns plain text names, so a
            // restricted role or an unusual column domain can't silently yield an
            // empty list (which previously rendered as "no schemas").
            let rows = sqlx::query(
                "SELECT nspname::text FROM pg_catalog.pg_namespace \
                 WHERE nspname NOT LIKE 'pg_%' AND nspname <> 'information_schema' \
                 ORDER BY nspname",
            )
            .fetch_all(pool)
            .await
            .context("failed to list PostgreSQL schemas")?;
            let mut out = Vec::with_capacity(rows.len());
            for r in &rows {
                let name: String = r
                    .try_get(0)
                    .context("failed to decode PostgreSQL schema name")?;
                out.push(name);
            }
            Ok(out)
        }
        DbKind::Mysql => {
            let rows = sqlx::query("SHOW DATABASES")
                .fetch_all(pool)
                .await
                .context("failed to list MySQL databases")?;
            Ok(rows
                .iter()
                .filter_map(|r| r.try_get::<String, _>(0).ok())
                .collect())
        }
    }
}

/// List tables and views of one schema.
pub async fn list_tables(kind: DbKind, pool: &AnyPool, schema: &str) -> Result<Vec<TableInfo>> {
    kind.validate_ident(schema)?;
    let placeholder = kind.placeholder(1);
    let sql = match kind {
        DbKind::Sqlite => "SELECT name, type FROM sqlite_master \
             WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' \
             ORDER BY name"
            .to_string(),
        // pg_catalog is never privilege-filtered (information_schema.tables hides
        // tables the role lacks SELECT on, which silently rendered as "no tables").
        DbKind::Postgres => format!(
            "SELECT c.relname::text, \
             CASE WHEN c.relkind IN ('v','m') THEN 'VIEW' ELSE 'TABLE' END \
             FROM pg_catalog.pg_class c \
             JOIN pg_catalog.pg_namespace n ON c.relnamespace = n.oid \
             WHERE n.nspname = {placeholder} AND c.relkind IN ('r','p','v','m') \
             ORDER BY c.relname"
        ),
        DbKind::Mysql => format!(
            "SELECT table_name, table_type FROM information_schema.tables \
             WHERE table_schema = {placeholder} AND table_type IN ('BASE TABLE','VIEW') \
             ORDER BY table_name"
        ),
    };
    // sql is built from static dialect strings only (no user input).
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
    if kind != DbKind::Sqlite {
        q = q.bind(schema.to_string());
    }
    let rows = q.fetch_all(pool).await.context("failed to list tables")?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let name: String = r.try_get(0)?;
        let ttype: String = r.try_get(1)?;
        let kind_str = if ttype.eq_ignore_ascii_case("VIEW") {
            "VIEW".to_string()
        } else {
            "TABLE".to_string()
        };
        out.push(TableInfo {
            schema: schema.to_string(),
            name,
            kind: kind_str,
            comment: None,
            row_estimate: None,
        });
    }
    Ok(out)
}
/// List columns of one table, including primary-key flags and comments where
/// the dialect supports them (PostgreSQL/MySQL; SQLite has no comments).
pub async fn list_columns(
    kind: DbKind,
    pool: &AnyPool,
    schema: &str,
    table: &str,
) -> Result<Vec<ColumnInfo>> {
    kind.validate_ident(schema)?;
    kind.validate_ident(table)?;
    let metadata = async {
        match kind {
            DbKind::Sqlite => list_columns_sqlite(pool, schema, table).await,
            DbKind::Postgres => list_columns_pg(pool, schema, table).await,
            DbKind::Mysql => list_columns_std(kind, pool, schema, table).await,
        }
    };
    match tokio::time::timeout(Duration::from_secs(10), metadata).await {
        Ok(result) => result,
        Err(_) => bail!("list_columns timed out after 10s"),
    }
}

async fn list_columns_sqlite(pool: &AnyPool, schema: &str, table: &str) -> Result<Vec<ColumnInfo>> {
    let qname = DbKind::Sqlite.quote_ident(table);
    let sql = format!("PRAGMA table_info({qname})");
    // qname is a quoted identifier validated by `validate_ident` upstream.
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(pool)
        .await
        .context("PRAGMA table_info failed")?;
    let pk_count = rows
        .iter()
        .filter(|r| r.try_get::<Option<i64>, _>(5).ok().flatten().unwrap_or(0) > 0)
        .count();
    let single_integer_pk = pk_count == 1
        && rows.iter().any(|r| {
            let pk = r.try_get::<Option<i64>, _>(5).ok().flatten().unwrap_or(0);
            let data_type = r
                .try_get::<Option<String>, _>(2)
                .ok()
                .flatten()
                .unwrap_or_default();
            pk > 0 && data_type.trim().eq_ignore_ascii_case("integer")
        });
    // A single INTEGER PRIMARY KEY is a rowid alias only when SQLite does not
    // create a separate PK index. In particular, INTEGER PRIMARY KEY DESC is
    // nullable and must not be mistaken for a rowid alias.
    let rowid_alias = if single_integer_pk {
        let index_sql = format!("PRAGMA index_list({qname})");
        let indexes = sqlx::query(sqlx::AssertSqlSafe(index_sql))
            .fetch_all(pool)
            .await
            .context("PRAGMA index_list failed")?;
        let mut alias = true;
        for index in indexes {
            match index.try_get::<Option<String>, _>(3) {
                Ok(Some(origin)) if origin == "pk" => alias = false,
                Ok(Some(_)) => {}
                _ => alias = false,
            }
        }
        alias
    } else {
        false
    };

    let mut cols = Vec::with_capacity(rows.len());
    for r in &rows {
        let position: i64 = r.try_get(0)?;
        let name: String = r.try_get(1)?;
        let data_type: String = r.try_get::<Option<String>, _>(2)?.unwrap_or_default();
        let notnull: i64 = r.try_get::<Option<i64>, _>(3)?.unwrap_or(0);
        // PRAGMA table_info returns the one-based PK ordinal, not just a flag.
        let pk: i64 = r.try_get::<Option<i64>, _>(5)?.unwrap_or(0);
        let is_rowid_alias =
            rowid_alias && pk == 1 && data_type.trim().eq_ignore_ascii_case("integer");
        cols.push(ColumnInfo {
            schema: schema.to_string(),
            table: table.to_string(),
            name,
            position,
            data_type,
            is_nullable: notnull == 0 && !is_rowid_alias,
            is_primary_key: pk > 0,
            primary_key_position: pk,
            max_length: None,
            comment: None,
        });
    }
    Ok(cols)
}

/// PostgreSQL column listing via pg_catalog (never privilege-filtered, unlike
/// information_schema.columns which can error or hide rows for restricted roles).
async fn list_columns_pg(pool: &AnyPool, schema: &str, table: &str) -> Result<Vec<ColumnInfo>> {
    let sql = "SELECT a.attname::text, a.attnum::int8, format_type(a.atttypid, a.atttypmod), \
               (NOT a.attnotnull) \
               FROM pg_catalog.pg_attribute a \
               JOIN pg_catalog.pg_class c ON a.attrelid = c.oid \
               JOIN pg_catalog.pg_namespace n ON c.relnamespace = n.oid \
               WHERE n.nspname = $1 AND c.relname = $2 AND a.attnum > 0 AND NOT a.attisdropped \
               ORDER BY a.attnum";
    let rows = sqlx::query(sql)
        .bind(schema.to_string())
        .bind(table.to_string())
        .fetch_all(pool)
        .await
        .context("failed to list columns")?;

    let mut pk_positions: std::collections::HashMap<String, i64> = Default::default();
    // unnest(... WITH ORDINALITY) preserves the actual composite-PK order.
    // Failure is fatal: guessing table order could skip rows during pagination.
    let pk_sql = "SELECT a.attname::text, (k.ord)::int8 \
                  FROM pg_catalog.pg_index i \
                  CROSS JOIN LATERAL unnest(i.indkey) WITH ORDINALITY AS k(attnum, ord) \
                  JOIN pg_catalog.pg_attribute a \
                    ON a.attrelid = i.indrelid AND a.attnum = k.attnum \
                  JOIN pg_catalog.pg_class c ON c.oid = i.indrelid \
                  JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                  WHERE n.nspname = $1 AND c.relname = $2 AND i.indisprimary \
                  ORDER BY k.ord";
    let pk_rows = sqlx::query(pk_sql)
        .bind(schema.to_string())
        .bind(table.to_string())
        .fetch_all(pool)
        .await
        .context("failed to list PostgreSQL primary keys")?;
    for r in &pk_rows {
        let name = r.try_get::<String, _>(0)?;
        let ordinal = r.try_get::<i64, _>(1)?;
        pk_positions.insert(name, ordinal);
    }

    let cm_sql = "SELECT a.attname::text, pg_catalog.col_description(a.attrelid, a.attnum) \
                  FROM pg_catalog.pg_attribute a \
                  JOIN pg_catalog.pg_class c ON a.attrelid = c.oid \
                  JOIN pg_catalog.pg_namespace n ON c.relnamespace = n.oid \
                  WHERE n.nspname = $1 AND c.relname = $2 AND a.attnum > 0 AND NOT a.attisdropped";
    let mut comments: std::collections::HashMap<String, String> = Default::default();
    if let Ok(cm_rows) = sqlx::query(cm_sql)
        .bind(schema.to_string())
        .bind(table.to_string())
        .fetch_all(pool)
        .await
    {
        for r in &cm_rows {
            if let (Ok(name), Ok(Some(cm))) =
                (r.try_get::<String, _>(0), r.try_get::<Option<String>, _>(1))
            {
                if !cm.trim().is_empty() {
                    comments.insert(name, cm);
                }
            }
        }
    }

    let mut cols = Vec::with_capacity(rows.len());
    for r in &rows {
        let name: String = r.try_get(0)?;
        let position: i64 = r.try_get(1)?;
        let data_type: String = r.try_get::<Option<String>, _>(2)?.unwrap_or_default();
        let nullable: bool = r.try_get::<Option<bool>, _>(3)?.unwrap_or(true);
        let comment = comments.get(&name).cloned();
        cols.push(ColumnInfo {
            schema: schema.to_string(),
            table: table.to_string(),
            name,
            position,
            data_type,
            is_nullable: nullable,
            is_primary_key: false,
            primary_key_position: 0,
            max_length: None,
            comment,
        });
    }
    for c in cols.iter_mut() {
        c.primary_key_position = pk_positions.get(&c.name).copied().unwrap_or(0);
        c.is_primary_key = c.primary_key_position > 0;
    }
    Ok(cols)
}

/// PostgreSQL / MySQL column listing via information_schema (+ PG catalog
/// comments, + primary keys from table_constraints/key_column_usage).
async fn list_columns_std(
    kind: DbKind,
    pool: &AnyPool,
    schema: &str,
    table: &str,
) -> Result<Vec<ColumnInfo>> {
    let mut cols: Vec<ColumnInfo> = Vec::new();
    let mut comments: std::collections::HashMap<String, String> = Default::default();
    let mut pk_positions: std::collections::HashMap<String, i64> = Default::default();

    let comment_col = if kind == DbKind::Mysql {
        ", column_comment"
    } else {
        ""
    };
    let schema_placeholder = kind.placeholder(1);
    let table_placeholder = kind.placeholder(2);
    let sql = format!(
        "SELECT column_name, ordinal_position, data_type, is_nullable, \
         character_maximum_length{comment_col} \
         FROM information_schema.columns \
         WHERE table_schema = {schema_placeholder} AND table_name = {table_placeholder} \
         ORDER BY ordinal_position"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(schema.to_string())
        .bind(table.to_string())
        .fetch_all(pool)
        .await
        .context("failed to list columns")?;
    for r in &rows {
        let name: String = r.try_get(0)?;
        let position: i64 = r.try_get(1)?;
        let data_type: String = r.try_get::<Option<String>, _>(2)?.unwrap_or_default();
        let is_nullable: String = r
            .try_get::<Option<String>, _>(3)?
            .unwrap_or_else(|| "YES".into());
        let max_length: Option<i64> = r.try_get(4)?;
        let comment: Option<String> = if kind == DbKind::Mysql {
            r.try_get::<Option<String>, _>(5).ok().flatten()
        } else {
            None
        };
        cols.push(ColumnInfo {
            schema: schema.to_string(),
            table: table.to_string(),
            name: name.clone(),
            position,
            data_type,
            is_nullable: !is_nullable.eq_ignore_ascii_case("NO"),
            is_primary_key: false,
            primary_key_position: 0,
            max_length,
            comment,
        });
    }

    let pk_sql = format!(
        "SELECT kcu.column_name, kcu.ordinal_position \
         FROM information_schema.table_constraints tc \
         JOIN information_schema.key_column_usage kcu \
           ON tc.constraint_name = kcu.constraint_name \
          AND tc.table_schema = kcu.table_schema \
          AND tc.table_name = kcu.table_name \
         WHERE tc.table_schema = {schema_placeholder} AND tc.table_name = {table_placeholder} \
           AND tc.constraint_type = 'PRIMARY KEY' \
         ORDER BY kcu.ordinal_position"
    );
    let pk_rows = sqlx::query(sqlx::AssertSqlSafe(pk_sql))
        .bind(schema.to_string())
        .bind(table.to_string())
        .fetch_all(pool)
        .await
        .context("failed to list primary keys")?;
    for r in &pk_rows {
        let name = r.try_get::<String, _>(0)?;
        let ordinal = r.try_get::<i64, _>(1)?;
        pk_positions.insert(name, ordinal);
    }

    if kind == DbKind::Postgres {
        let cm_sql = "SELECT a.attname, pg_catalog.col_description(a.attrelid, a.attnum) \
                      FROM pg_catalog.pg_attribute a \
                      JOIN pg_catalog.pg_class c ON a.attrelid = c.oid \
                      JOIN pg_catalog.pg_namespace n ON c.relnamespace = n.oid \
                      WHERE n.nspname = $1 AND c.relname = $2 \
                        AND a.attnum > 0 AND NOT a.attisdropped";
        if let Ok(cm_rows) = sqlx::query(cm_sql)
            .bind(schema.to_string())
            .bind(table.to_string())
            .fetch_all(pool)
            .await
        {
            for r in &cm_rows {
                if let (Ok(name), Ok(Some(cm))) =
                    (r.try_get::<String, _>(0), r.try_get::<Option<String>, _>(1))
                {
                    if !cm.trim().is_empty() {
                        comments.insert(name, cm);
                    }
                }
            }
        }
    }

    for c in cols.iter_mut() {
        c.primary_key_position = pk_positions.get(&c.name).copied().unwrap_or(0);
        c.is_primary_key = c.primary_key_position > 0;
        if c.comment.is_none() {
            c.comment = comments.get(&c.name).cloned();
        }
    }
    Ok(cols)
}

/// Best-effort `count(*)` with a 5s timeout (None on timeout/error).
pub async fn estimate_row_count(
    kind: DbKind,
    pool: &AnyPool,
    schema: &str,
    table: &str,
) -> Option<i64> {
    kind.validate_ident(schema).ok()?;
    kind.validate_ident(table).ok()?;
    let qname = qualified_name(kind, schema, table);
    let sql = format!("SELECT count(*) FROM {qname}");
    // qname is built from validated + quoted identifiers only.
    let fut = sqlx::query(sqlx::AssertSqlSafe(sql)).fetch_one(pool);
    match tokio::time::timeout(std::time::Duration::from_secs(5), fut).await {
        Ok(Ok(row)) => row.try_get::<i64, _>(0).ok(),
        Ok(Err(_)) => None,
        Err(_) => None,
    }
}

/// Quoted, fully-qualified table name for the given dialect.
pub fn qualified_name(kind: DbKind, schema: &str, table: &str) -> String {
    if kind == DbKind::Sqlite {
        kind.quote_ident(table)
    } else {
        format!("{}.{}", kind.quote_ident(schema), kind.quote_ident(table))
    }
}

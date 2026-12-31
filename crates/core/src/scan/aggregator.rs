//! Bounded batch aggregator between the rule engine and SQLite result store.
use anyhow::Result;
use tokio::sync::Mutex;

use super::result_store::{FindingEvent, ResultStore};
use super::ScanTableResult;

const MAX_EVENTS_PER_FLUSH: usize = 1_000;

pub struct ResultAggregator {
    store: ResultStore,
    run_id: String,
    table_id: String,
    events: Mutex<Vec<FindingEvent>>,
}

impl ResultAggregator {
    pub fn new(store: ResultStore, run_id: String, schema: String, table: String) -> Self {
        Self {
            store,
            run_id,
            table_id: format!("{schema}.{table}"),
            events: Mutex::new(Vec::new()),
        }
    }

    /// Queue one finding without retaining raw values. A full batch is flushed
    /// before returning, providing backpressure instead of unbounded growth.
    pub async fn push(&self, event: FindingEvent) -> Result<()> {
        let events = {
            let mut queue = self.events.lock().await;
            queue.push(event);
            if queue.len() < MAX_EVENTS_PER_FLUSH {
                return Ok(());
            }
            std::mem::take(&mut *queue)
        };
        self.store
            .write_events(&self.run_id, &self.table_id, &events)
            .await
    }

    pub async fn flush(&self) -> Result<()> {
        let events = {
            let mut queue = self.events.lock().await;
            std::mem::take(&mut *queue)
        };
        self.store
            .write_events(&self.run_id, &self.table_id, &events)
            .await
    }

    /// Save progress after a batch without retaining the batch in Rust memory.
    pub async fn persist_progress(
        &self,
        rows_fetched: u64,
        rows_sampled: u64,
        rows_analyzed: u64,
        checkpoint: Option<String>,
        status: &str,
    ) -> Result<()> {
        self.store
            .write_progress_values(
                &self.run_id,
                &self.table_id,
                rows_fetched,
                rows_sampled,
                rows_analyzed,
                checkpoint,
                status,
            )
            .await
    }

    /// Persist one completed table after optional AI review. Events collected
    /// during the rule pass preserve counts even when detail samples are capped.
    pub async fn persist_table(
        &self,
        result: &ScanTableResult,
        checkpoint: Option<String>,
    ) -> Result<()> {
        self.flush().await?;
        self.store
            .write_table_summary(&self.run_id, result, checkpoint.clone())
            .await?;
        self.store.write_samples(&self.run_id, result).await?;
        self.store
            .write_progress(&self.run_id, result, checkpoint)
            .await?;
        if result.failed {
            if let Some(error) = &result.error {
                self.store
                    .write_error(&self.run_id, &self.table_id, "table", error)
                    .await?;
            }
        }
        Ok(())
    }
}

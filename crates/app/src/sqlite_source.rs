//! 基于 `agenthome_core::Store` 的数据源。`rusqlite::Connection` 只 `Send` 不 `Sync`，
//! 用 `Mutex` 包一层满足 `DataSource: Send + Sync`；查询都在后台线程发生，UI 线程不阻塞。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use agenthome_core::device::DeviceIdentity;
use agenthome_core::diagnostics::ResultStep;
use agenthome_core::model::{
    CostBreakdown, DailyUsage, Message, Period, ProviderActivity, ProviderHealth, ProviderId,
    QuotaSnapshot, SearchHit, SessionQuery, SessionSummary, UsageTotals,
};
use agenthome_core::providers::registry;
use agenthome_core::usage_import::ImportStore;
use agenthome_core::usage_report::{self, MachineFilter, Window};
use agenthome_core::usage_store::UsageStore;
use agenthome_core::{SourceProvider, Store, claude_statusline, codex_rollout_quota, paths};
use anyhow::{Context as _, anyhow};

use crate::data::{DataSource, ProjectRow};

pub struct SqliteDataSource {
    store: Mutex<Store>,
    /// 来源注册表里的全部来源（活动探测用）。
    providers: Vec<Box<dyn SourceProvider + Send + Sync>>,
    /// 用量库所在的数据目录（`~/AgentHome`）。只在打开默认索引库时有：`--db` 指定的测试库
    /// 不碰真实用量库（和 `sync.rs` 里是否启动用量同步的判断一致），花费卡退回读索引。
    usage_data_dir: Option<PathBuf>,
}

impl SqliteDataSource {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let store = Store::open(path)
            .with_context(|| t!("sync.index_open_failed", path = path.display()).to_string())?;
        Ok(Self {
            store: Mutex::new(store),
            providers: registry::instantiate_all(),
            usage_data_dir: (path == paths::default_index_db()).then(paths::default_data_dir),
        })
    }

    fn with_store<T>(&self, f: impl FnOnce(&Store) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let guard = self
            .store
            .lock()
            .map_err(|_| anyhow!(t!("sync.index_lock_poisoned").to_string()))?;
        f(&guard)
    }

    fn load_usage_identity(data: &Path) -> anyhow::Result<Option<DeviceIdentity>> {
        DeviceIdentity::load(&data.join("device.json")).step("usage.load_identity")
    }

    fn open_remote_usage(
        data: &Path,
        identity: &DeviceIdentity,
    ) -> anyhow::Result<Option<ImportStore>> {
        ImportStore::open_read_only(&data.join("remote").join("usage.db"), identity)
            .step("usage.remote.open_read_only")
    }
}

impl DataSource for SqliteDataSource {
    fn projects(&self) -> anyhow::Result<Vec<ProjectRow>> {
        self.with_store(|store| {
            Ok(store
                .projects()?
                .into_iter()
                .map(|(name, cwd, count)| ProjectRow {
                    name,
                    cwd: Some(cwd),
                    session_count: u32::try_from(count).unwrap_or(u32::MAX),
                })
                .collect())
        })
    }

    fn sessions(&self, q: &SessionQuery) -> anyhow::Result<Vec<SessionSummary>> {
        self.with_store(|store| store.list_sessions(q))
    }

    fn search(&self, query: &str, limit: usize) -> anyhow::Result<Vec<SearchHit>> {
        self.with_store(|store| store.search_messages(query, limit))
    }

    fn messages(&self, session_id: &str) -> anyhow::Result<Vec<Message>> {
        self.with_store(|store| store.messages(session_id))
    }

    fn daily(&self, days: u32) -> anyhow::Result<Vec<DailyUsage>> {
        self.with_store(|store| store.stats_daily(days))
    }

    fn totals(&self, period: Period, provider: Option<ProviderId>) -> anyhow::Result<UsageTotals> {
        self.with_store(|store| store.stats_totals(period, provider.as_ref()))
    }

    /// 读采集用量库（CARM-298 的按机器统计），和 CLI `agenthome report` 同一口径。
    /// 本机还没有用量库（首次采集未完成）时本机部分为空，不报错。
    fn cost_by_model(
        &self,
        period: Period,
        machine: &MachineFilter,
    ) -> anyhow::Result<Vec<CostBreakdown>> {
        let Some(data) = &self.usage_data_dir else {
            return self
                .with_store(|store| store.stats_by_model(period))
                .step("index.stats_by_model");
        };
        let Some(identity) = Self::load_usage_identity(data)? else {
            return Ok(Vec::new());
        };
        let local = UsageStore::open_read_only(&data.join("usage").join("usage.db"), &identity)
            .step("usage.local.open_read_only")?;
        if local.is_none() && *machine == MachineFilter::Local {
            return Ok(Vec::new());
        }
        let remote = if *machine == MachineFilter::Local {
            None
        } else {
            Self::open_remote_usage(data, &identity)?
        };
        let window =
            Window::new(period.since_ms().unwrap_or(0), i64::MAX).step("usage.report_window")?;
        let report = usage_report::query(local.as_ref(), remote.as_ref(), machine, window)
            .step("usage.report_query")?;
        Ok(report
            .rows
            .iter()
            .map(usage_report::ReportRow::cost_breakdown)
            .collect())
    }

    fn remote_machines(&self) -> anyhow::Result<Vec<(String, String)>> {
        let Some(data) = &self.usage_data_dir else {
            return Ok(Vec::new());
        };
        let Some(identity) = Self::load_usage_identity(data)? else {
            return Ok(Vec::new());
        };
        match Self::open_remote_usage(data, &identity)? {
            Some(remote) => remote.peers().step("usage.remote.read_peers"),
            _ => Ok(Vec::new()),
        }
    }

    fn by_project(&self, period: Period, limit: usize) -> anyhow::Result<Vec<CostBreakdown>> {
        self.with_store(|store| store.stats_by_project(period, limit))
    }

    fn archive_health(&self) -> anyhow::Result<Vec<ProviderHealth>> {
        self.with_store(|store| store.archive_health())
    }

    fn activity(&self) -> anyhow::Result<Vec<ProviderActivity>> {
        let providers: Vec<&dyn SourceProvider> = self
            .providers
            .iter()
            .map(|p| -> &dyn SourceProvider { p.as_ref() })
            .collect();
        self.with_store(|store| store.activity(&providers))
    }

    fn quota(&self) -> anyhow::Result<Vec<QuotaSnapshot>> {
        // 两个信号互不依赖；一个读不到不影响另一个，但错误不吞：记到返回值里由 UI 展示。
        let mut out = Vec::new();
        // Claude 额度只走官方 /usage（后台每 15 分钟读一次）。旧版装过的 statusline 包装脚本
        // 写的快照只在 /usage 还没有任何数据时兜底（例如 claude CLI 尚未登录）。
        let usage = agenthome_core::signals::claude_usage_snapshot(None)?;
        let has_usage = usage.as_ref().is_some_and(|s| !s.windows.is_empty());
        let fallback = if has_usage {
            None
        } else {
            claude_statusline(None)?
        };
        if let Some(s) = agenthome_core::signals::merge_claude(fallback, usage) {
            out.push(s);
        }
        if let Some(mut s) = codex_rollout_quota(None)? {
            // 重置额度只在用户手动查询后才有（设置页「查询」），查过就并进来。
            if let Some(reset) = agenthome_core::signals::load_reset_credits(None)? {
                agenthome_core::signals::apply_reset_credits(
                    &mut s,
                    &reset,
                    crate::format::now_ms(),
                );
            }
            out.push(s);
        }
        // Antigravity CLI 额度：后台每 15 分钟跑一次官方 `agy -p /usage`。
        if let Some(s) = agenthome_core::signals::agy_usage_snapshot(None)? {
            out.push(s);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{Connection, params};

    #[test]
    fn gpt_6_3_astra_usage_does_not_report_missing_pricing() {
        assert_priced_dashboard_usage(
            ProviderId::Codex,
            "openai",
            "gpt-6.3-astra",
            (0, 0, 0),
            1.20,
        );
    }

    #[test]
    fn claude_opus_5_6_usage_does_not_report_missing_pricing() {
        // 每类 token 都有用量，核对 Claude 的缓存读和两种缓存写价格。
        assert_priced_dashboard_usage(
            ProviderId::ClaudeCode,
            "anthropic",
            "claude-opus-5-6",
            (200_000, 10_000, 30_000),
            0.93,
        );
    }

    fn assert_priced_dashboard_usage(
        provider: ProviderId,
        vendor: &str,
        model: &str,
        (cache_read_tokens, cache_write_5m_tokens, cache_write_1h_tokens): (u64, u64, u64),
        expected_usd: f64,
    ) {
        use agenthome_core::cost::CostSummary;
        use agenthome_core::usage_store::SourceProgress;
        use agenthome_core::usage_v1::{EventBasis, Op, UsageRecord, VERSION, event_key};

        let data = tempfile::tempdir().unwrap();
        let identity =
            DeviceIdentity::load_or_create(&data.path().join("device.json"), "test").unwrap();
        let record = UsageRecord {
            v: VERSION,
            event_key: event_key(&identity, &provider, EventBasis::Request("test-request")),
            revision: 1,
            op: Op::Upsert,
            machine_id: identity.machine_id().to_owned(),
            source: provider.as_str().to_owned(),
            vendor: Some(vendor.into()),
            model: Some(model.into()),
            ts_ms: 1_763_500_000_000,
            requests: 1,
            input_tokens: 100_000,
            output_tokens: 10_000,
            cache_read_tokens,
            cache_write_5m_tokens,
            cache_write_1h_tokens,
            reasoning_tokens: 0,
        };
        let mut local = UsageStore::open(&data.path().join("usage/usage.db"), &identity).unwrap();
        local
            .commit_file(
                &provider,
                &data.path().join("usage.jsonl"),
                SourceProgress {
                    size: 1,
                    mtime_ms: 1,
                },
                &[record],
            )
            .unwrap();

        let mut source = SqliteDataSource::open(&data.path().join("index.db")).unwrap();
        source.usage_data_dir = Some(data.path().to_owned());
        let rows = source
            .cost_by_model(Period::All, &MachineFilter::Local)
            .unwrap();
        let summary = CostSummary::from_breakdown(&rows);
        let events = sentry::test::with_captured_events(|| {
            crate::telemetry::report_unpriced_models(&summary);
        });
        assert!(events.is_empty(), "{events:?}");
        assert_eq!(summary.unpriced_tokens, 0);
        let [row] = summary.models.as_slice() else {
            panic!("expected one model row, got {:?}", summary.models);
        };
        assert_eq!(row.model, model);
        assert!(!row.is_unpriced());
        assert!((row.cost_usd - expected_usd).abs() < 1e-9);
        assert!((summary.total_usd - expected_usd).abs() < 1e-9);
    }

    #[test]
    fn cost_dashboard_reads_usage_while_local_and_remote_writers_hold_the_wal_lock() {
        let data = tempfile::tempdir().unwrap();
        let identity =
            DeviceIdentity::load_or_create(&data.path().join("device.json"), "mac").unwrap();
        let remote_data = tempfile::tempdir().unwrap();
        let peer =
            DeviceIdentity::load_or_create(&remote_data.path().join("device.json"), "runner")
                .unwrap();
        let local = data.path().join("usage/usage.db");
        let remote = data.path().join("remote/usage.db");
        let _local_store = UsageStore::open(&local, &identity).unwrap();
        let mut remote_store = ImportStore::open(&remote, &identity).unwrap();
        remote_store.pair("runner", peer.machine_id(), 0).unwrap();

        let local_writer = Connection::open(&local).unwrap();
        let remote_writer = Connection::open(&remote).unwrap();
        local_writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        remote_writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        remote_writer
            .execute(
                "UPDATE peers SET label = 'uncommitted' WHERE machine_id = ?1",
                params![peer.machine_id()],
            )
            .unwrap();

        let mut source = SqliteDataSource::open(&data.path().join("index.db")).unwrap();
        source.usage_data_dir = Some(data.path().to_owned());
        assert_eq!(
            source.remote_machines().unwrap(),
            vec![(peer.machine_id().to_owned(), "runner".to_owned())]
        );
        assert!(
            source
                .cost_by_model(Period::Days(30), &MachineFilter::All)
                .unwrap()
                .is_empty()
        );
    }
}

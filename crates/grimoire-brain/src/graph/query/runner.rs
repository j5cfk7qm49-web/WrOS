//! Fixed-point rule runner, cooperative limits, pinned-read cursor handling,
//! and non-blocking query coordinator for Brain queries (Session 9).
//!
//! Every execution produces either [`RunOutcome::Complete`] or
//! [`RunOutcome::Incomplete`]. Incomplete runs (cancelled, wall-time deadline,
//! staged candidate cap, or temp/scratch space budget) never carry partial rows
//! and cannot be treated as authoritative.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
#[cfg(feature = "runtime")]
use std::sync::{
    Condvar, Mutex,
    atomic::{AtomicU8, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(feature = "runtime")]
use std::path::{Path, PathBuf};

#[cfg(feature = "runtime")]
use rusqlite::{Connection, ErrorCode, InterruptHandle, OpenFlags, types::ValueRef};

use crate::graph::projection::{
    Cursor, Page, ProjectionError, QueryPage, ReadScope, ReadStamp, Revision,
};
use crate::graph::query::check::CheckedQuery;
use crate::graph::query::rules::{ReferenceAbort, ReferenceEvalOutcome, eval_reference_rules};
use crate::graph::query::sql::ReferenceStore;
use crate::graph::query::{CancelHandle, Cell, Limit, Limits, SavedDefinition};

#[cfg(feature = "runtime")]
use crate::graph::query::rules::{
    BoundedSqlStep, CompiledRulePlan, EFFECTIVE_TYPE_POPULATE_SQL, EFFECTIVE_TYPE_TEMP_DDL,
    StagedRulePlan, StratumPlan, TAG_UNDER_POPULATE_SQL, TAG_UNDER_TEMP_DDL, compile_rules,
    decode_cell,
};
#[cfg(feature = "runtime")]
use crate::graph::query::sql::{ColumnSpec, QUERY_SCHEMA_SQL, SqlParam};

const CURSOR_VERSION: u8 = 1;

/// Monotonic identifier for a submitted query request, used to discard late
/// completions after cancellation or superseding searches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestId(pub u64);

/// Cooperative resource and SQLite execution budgets for [`run_reference_query`]
/// and [`run_sqlite_query`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunnerConfig {
    /// Core AST, row, candidate, and wall-time budgets from Session 8.
    pub limits: Limits,
    /// Accounted scratch bytes for intermediate tables and indexes. SQLite
    /// sorts in files of its own, which this doesn't count and which can go
    /// beyond it. Only the candidate and wall-time limits hold those back.
    pub scratch_budget_bytes: usize,
    /// Per-connection SQLite page cache limit in KiB (passed as negative
    /// `PRAGMA cache_size`).
    pub cache_kib: i64,
    /// Number of SQLite VM instructions between cooperative progress-handler
    /// deadline/cancellation checks.
    pub progress_interval_ops: i32,
}

impl Default for RunnerConfig {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            scratch_budget_bytes: 16 * 1024 * 1024,
            cache_kib: 4096,
            progress_interval_ops: 1000,
        }
    }
}

/// Structured reason a query run stopped before reaching an authoritative fixed
/// point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IncompleteReason {
    Cancelled,
    LimitReached(Limit),
}

impl IncompleteReason {
    /// Plain-language status message with a refinement hint when a budget was
    /// exhausted.
    pub fn user_message(self) -> String {
        match self {
            Self::Cancelled => "Query cancelled.".to_string(),
            Self::LimitReached(Limit::WallTime) => {
                "Query limit reached: time limit exceeded. Narrow your filters to run faster."
                    .to_string()
            }
            Self::LimitReached(Limit::StagedCandidates) => {
                "Query limit reached: too many intermediate matches. Add a tighter filter or fewer hops."
                    .to_string()
            }
            Self::LimitReached(Limit::ScratchSpace) => {
                "Query limit reached: temporary workspace budget exceeded. Narrow the search scope."
                    .to_string()
            }
            Self::LimitReached(Limit::Rows) => {
                "Query limit reached: maximum row count exceeded. Narrow your filters to see all matches."
                    .to_string()
            }
            Self::LimitReached(other) => {
                format!("Query limit reached: {other:?}. Simplify or narrow the query.")
            }
        }
    }
}

/// Telemetry recorded for a query run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunStats {
    pub rounds: usize,
    pub staged_candidates: usize,
    pub scratch_bytes: usize,
    pub elapsed: Duration,
}

/// A query run whose strata all reached their complete fixed point on a pinned
/// revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompleteQueryRun {
    pub request_id: RequestId,
    pub stamp: ReadStamp,
    pub offset: usize,
    pub page: QueryPage,
    pub stats: RunStats,
}

impl CompleteQueryRun {
    /// True only when the query completed from offset zero AND was not
    /// truncated by `limits.rows` and has no remaining pages, making it safe
    /// to drive a Study session or batch action without missing items.
    pub fn is_authoritative_full_set(&self) -> bool {
        self.offset == 0 && !self.page.truncated && self.page.page.next.is_none()
    }

    /// Authoritative rows from this completed page.
    pub fn rows(&self) -> &[Vec<Cell>] {
        &self.page.page.rows
    }
}

/// A query run that was cancelled or stopped by a cooperative limit before
/// finishing. Intentionally carries no rows so partial results cannot be
/// published as authoritative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncompleteQueryRun {
    pub request_id: RequestId,
    pub stamp: ReadStamp,
    pub reason: IncompleteReason,
    pub stats: RunStats,
}

impl IncompleteQueryRun {
    pub fn message(&self) -> String {
        self.reason.user_message()
    }
}

/// Explicit complete-or-incomplete result of a Brain query run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    Complete(CompleteQueryRun),
    Incomplete(IncompleteQueryRun),
}

impl RunOutcome {
    pub fn request_id(&self) -> RequestId {
        match self {
            Self::Complete(run) => run.request_id,
            Self::Incomplete(run) => run.request_id,
        }
    }

    pub fn stamp(&self) -> &ReadStamp {
        match self {
            Self::Complete(run) => &run.stamp,
            Self::Incomplete(run) => &run.stamp,
        }
    }

    pub fn is_complete(&self) -> bool {
        matches!(self, Self::Complete(_))
    }

    /// Returns the completed run only when authoritative; returns `None` for
    /// cancelled or limit-stopped runs.
    pub fn authoritative_complete(&self) -> Option<&CompleteQueryRun> {
        match self {
            Self::Complete(run) => Some(run),
            Self::Incomplete(_) => None,
        }
    }

    /// Convert to the Session 6 [`ReadRevision::run_query`] return contract.
    pub fn into_projection_result(self) -> Result<QueryPage, ProjectionError> {
        match self {
            Self::Complete(run) => Ok(run.page),
            Self::Incomplete(run) => match run.reason {
                IncompleteReason::Cancelled => Err(ProjectionError::Cancelled),
                IncompleteReason::LimitReached(limit) => Err(ProjectionError::LimitReached(limit)),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Cursor validation & encoding pinned to Revision + ReadScope::Query
// ---------------------------------------------------------------------------

/// Validate a continuation cursor against the pinned revision and query
/// definition, returning the decoded row offset.
pub fn validate_query_cursor(
    revision: &Revision,
    saved: &SavedDefinition,
    cursor: &Cursor,
) -> Result<usize, ProjectionError> {
    if cursor.revision != *revision {
        return Err(ProjectionError::StaleRevision);
    }
    if cursor.scope != ReadScope::Query(saved.clone()) {
        return Err(ProjectionError::WrongCursor);
    }
    if cursor.position.len() != 9 || cursor.position[0] != CURSOR_VERSION {
        return Err(ProjectionError::WrongCursor);
    }
    let bytes: [u8; 8] = cursor.position[1..9]
        .try_into()
        .map_err(|_| ProjectionError::WrongCursor)?;
    let offset = u64::from_be_bytes(bytes);
    usize::try_from(offset).map_err(|_| ProjectionError::WrongCursor)
}

/// Encode a continuation cursor bound to a pinned revision and query definition.
pub fn encode_query_cursor(
    revision: &Revision,
    saved: &SavedDefinition,
    next_offset: usize,
) -> Cursor {
    let mut position = Vec::with_capacity(9);
    position.push(CURSOR_VERSION);
    let offset_u64 = u64::try_from(next_offset).unwrap_or(u64::MAX);
    position.extend_from_slice(&offset_u64.to_be_bytes());
    Cursor {
        revision: revision.clone(),
        scope: ReadScope::Query(saved.clone()),
        position,
    }
}

// ---------------------------------------------------------------------------
// Reference fixed-point runner (always available, no `runtime` feature needed)
// ---------------------------------------------------------------------------

/// Parameters for a single query execution against a pinned read revision.
#[derive(Clone, Copy, Debug)]
pub struct RunRequest<'a> {
    pub saved: &'a SavedDefinition,
    pub checked: &'a CheckedQuery,
    pub cursor: Option<&'a Cursor>,
    pub config: RunnerConfig,
    pub request_id: RequestId,
    pub cancel: &'a CancelHandle,
}

/// Run a checked query against a pinned in-memory [`ReferenceStore`] with
/// cooperative limits, cancellation, and cursor validation.
pub fn run_reference_query(
    store: &ReferenceStore,
    stamp: &ReadStamp,
    req: RunRequest<'_>,
) -> Result<RunOutcome, ProjectionError> {
    let offset = match req.cursor {
        Some(c) => validate_query_cursor(&stamp.revision, req.saved, c)?,
        None => 0,
    };

    let started = Instant::now();
    let deadline = started
        .checked_add(req.config.limits.wall_time)
        .unwrap_or(started);

    let outcome = eval_reference_rules(
        store,
        req.checked,
        req.config.limits,
        req.config.scratch_budget_bytes,
        offset,
        req.cancel,
        deadline,
    )
    .map_err(|err| ProjectionError::Index(err.to_string()))?;

    let elapsed = started.elapsed();
    match outcome {
        ReferenceEvalOutcome::Incomplete {
            reason,
            rounds,
            staged_candidates,
            scratch_bytes,
        } => {
            let reason = match reason {
                ReferenceAbort::Cancelled => IncompleteReason::Cancelled,
                ReferenceAbort::LimitReached(limit) => IncompleteReason::LimitReached(limit),
            };
            Ok(RunOutcome::Incomplete(IncompleteQueryRun {
                request_id: req.request_id,
                stamp: stamp.clone(),
                reason,
                stats: RunStats {
                    rounds,
                    staged_candidates,
                    scratch_bytes,
                    elapsed,
                },
            }))
        }
        ReferenceEvalOutcome::Complete {
            rows,
            has_more_in_cap,
            truncated,
            rounds,
            staged_candidates,
            scratch_bytes,
        } => {
            let next_offset = offset.saturating_add(rows.len());
            let (next, page_truncated) = if has_more_in_cap {
                (
                    Some(encode_query_cursor(&stamp.revision, req.saved, next_offset)),
                    false,
                )
            } else {
                (None, truncated)
            };
            Ok(RunOutcome::Complete(CompleteQueryRun {
                request_id: req.request_id,
                stamp: stamp.clone(),
                offset,
                page: QueryPage {
                    page: Page { rows, next },
                    truncated: page_truncated,
                },
                stats: RunStats {
                    rounds,
                    staged_candidates,
                    scratch_bytes,
                    elapsed,
                },
            }))
        }
    }
}

// ---------------------------------------------------------------------------
// SQLite fixed-point runner (`#[cfg(feature = "runtime")]`)
// ---------------------------------------------------------------------------

#[cfg(feature = "runtime")]
const ABORT_NONE: u8 = 0;
#[cfg(feature = "runtime")]
const ABORT_CANCELLED: u8 = 1;
#[cfg(feature = "runtime")]
const ABORT_WALL_TIME: u8 = 2;

/// A file-backed WAL SQLite query database seeded with [`QUERY_SCHEMA_SQL`],
/// supporting pinned read-only WAL snapshot connections with private `temp`
/// scratch tables.
#[cfg(feature = "runtime")]
pub struct PinnedSqliteQueryDb {
    db_path: PathBuf,
    stamp: ReadStamp,
}

#[cfg(feature = "runtime")]
impl PinnedSqliteQueryDb {
    /// Materialize a [`ReferenceStore`] into a file-backed WAL SQLite database
    /// at `db_path` so read-only snapshot connections can run compiled queries
    /// against it.
    pub fn create_from_reference(
        db_path: &Path,
        store: &ReferenceStore,
        stamp: ReadStamp,
    ) -> Result<Self, ProjectionError> {
        if db_path.exists() {
            return Err(ProjectionError::Index(format!(
                "Seeded query database path already exists: {}",
                db_path.display()
            )));
        }
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| ProjectionError::Index(e.to_string()))?;
        }
        let mut conn = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(sql_err)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;",
        )
        .map_err(sql_err)?;
        conn.execute_batch(QUERY_SCHEMA_SQL).map_err(sql_err)?;

        let tx = conn.transaction().map_err(sql_err)?;
        for (sql, params) in store.to_sqlite_inserts() {
            let mut stmt = tx.prepare(&sql).map_err(sql_err)?;
            bind_sql_params(&mut stmt, &params)?;
            stmt.raw_execute().map_err(sql_err)?;
        }
        tx.commit().map_err(sql_err)?;

        Ok(Self {
            db_path: db_path.to_path_buf(),
            stamp,
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn stamp(&self) -> &ReadStamp {
        &self.stamp
    }

    /// Open a read-only WAL snapshot connection pinned to the committed state.
    ///
    /// Note: The database is opened with `SQLITE_OPEN_READ_ONLY` so the main
    /// index cannot be modified, while private `temp` scratch tables remain
    /// writable for recursive rule evaluation.
    pub fn open_pinned_readonly(&self) -> Result<PinnedSqliteRead, ProjectionError> {
        let conn = Connection::open_with_flags(
            &self.db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(sql_err)?;
        conn.busy_timeout(Duration::from_secs(2)).map_err(sql_err)?;
        conn.execute_batch("BEGIN DEFERRED;").map_err(sql_err)?;
        // Materialize the WAL read snapshot immediately.
        let _: i64 = conn
            .query_row("SELECT COUNT(*) FROM graph_items", [], |r| r.get(0))
            .map_err(sql_err)?;
        Ok(PinnedSqliteRead {
            conn,
            stamp: self.stamp.clone(),
        })
    }
}

/// A pinned read-only SQLite WAL snapshot connection for query execution.
#[cfg(feature = "runtime")]
pub struct PinnedSqliteRead {
    conn: Connection,
    stamp: ReadStamp,
}

#[cfg(feature = "runtime")]
impl PinnedSqliteRead {
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Mutable access, needed to install the query progress handler.
    pub fn connection_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    pub fn stamp(&self) -> &ReadStamp {
        &self.stamp
    }

    pub fn interrupt_handle(&self) -> InterruptHandle {
        self.conn.get_interrupt_handle()
    }
}

#[cfg(feature = "runtime")]
impl Drop for PinnedSqliteRead {
    fn drop(&mut self) {
        let _ = self.conn.execute_batch("ROLLBACK;");
    }
}

/// Execute any [`CheckedQuery`] (legacy, simple, linear recursive, or general
/// recursive) against a read-only SQLite connection using private `temp` tables,
/// cooperative progress-handler deadlines/cancellation, staged candidate caps,
/// temp-space budgets, and row caps.
#[cfg(feature = "runtime")]
pub fn run_sqlite_query(
    conn: &mut Connection,
    stamp: &ReadStamp,
    req: RunRequest<'_>,
) -> Result<RunOutcome, ProjectionError> {
    let saved = req.saved;
    let checked = req.checked;
    let config = req.config;
    let request_id = req.request_id;
    let cancel = req.cancel;
    let offset = match req.cursor {
        Some(c) => validate_query_cursor(&stamp.revision, saved, c)?,
        None => 0,
    };

    let started = Instant::now();
    let deadline = started
        .checked_add(config.limits.wall_time)
        .unwrap_or(started);

    if let Some(reason) = check_immediate_abort(cancel, deadline) {
        return Ok(RunOutcome::Incomplete(IncompleteQueryRun {
            request_id,
            stamp: stamp.clone(),
            reason,
            stats: RunStats {
                elapsed: started.elapsed(),
                ..RunStats::default()
            },
        }));
    }

    let remaining_in_cap = config.limits.rows.saturating_sub(offset);
    let page_want = if remaining_in_cap == 0 {
        0
    } else {
        remaining_in_cap.min(config.limits.page_rows.max(1))
    };
    let fetch_limit = page_want.saturating_add(1);

    let plan = compile_rules(checked, fetch_limit, offset)
        .map_err(|err| ProjectionError::Index(err.to_string()))?;

    // Configure per-connection cache and private temp-space budget.
    configure_connection_budgets(conn, config)?;

    let abort_flag = Arc::new(AtomicU8::new(ABORT_NONE));
    let progress_ops = config.progress_interval_ops.max(1);
    let progress_cancel = cancel.clone();
    let progress_abort = Arc::clone(&abort_flag);
    conn.progress_handler(
        progress_ops,
        Some(move || {
            if progress_cancel.is_cancelled() {
                let _ = progress_abort.compare_exchange(
                    ABORT_NONE,
                    ABORT_CANCELLED,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
                true
            } else if Instant::now() >= deadline {
                let _ = progress_abort.compare_exchange(
                    ABORT_NONE,
                    ABORT_WALL_TIME,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
                true
            } else {
                false
            }
        }),
    )
    .map_err(sql_err)?;
    let watchdog = SqliteInterruptWatchdog::start(
        conn.get_interrupt_handle(),
        cancel.clone(),
        deadline,
        Arc::clone(&abort_flag),
    );

    let mut cleanup_ddls: Vec<String> = Vec::new();
    let exec_result = match &plan {
        CompiledRulePlan::Simple(compiled) => {
            execute_final_select(conn, &compiled.sql, &compiled.params, &compiled.columns).map(
                |rows| SqlExecSuccess {
                    rows,
                    rounds: 0,
                    staged_candidates: 0,
                    scratch_bytes: current_temp_bytes(conn),
                },
            )
        }
        CompiledRulePlan::Staged(staged) => {
            execute_staged_plan(conn, staged, config, cancel, deadline, &mut cleanup_ddls)
        }
    };

    // Always stop the interrupt watchdog and drop all private temp tables before
    // returning, even on cancellation, timeout, or budget exhaustion.
    watchdog.stop();
    let _ = conn.progress_handler(0, None::<fn() -> bool>);
    for drop_sql in cleanup_ddls.iter().rev() {
        let _ = conn.execute_batch(drop_sql);
    }
    let _ = conn.execute_batch(
        "DROP TABLE IF EXISTS temp._tag_under;
         DROP TABLE IF EXISTS temp._effective_type;",
    );

    let elapsed = started.elapsed();

    match exec_result {
        Ok(success) => {
            let has_extra = success.rows.len() > page_want;
            let mut rows = success.rows;
            rows.truncate(page_want);
            let next_offset = offset.saturating_add(rows.len());
            let (next, truncated) = if has_extra && next_offset < config.limits.rows {
                (
                    Some(encode_query_cursor(&stamp.revision, saved, next_offset)),
                    false,
                )
            } else {
                (None, has_extra)
            };
            Ok(RunOutcome::Complete(CompleteQueryRun {
                request_id,
                stamp: stamp.clone(),
                offset,
                page: QueryPage {
                    page: Page { rows, next },
                    truncated,
                },
                stats: RunStats {
                    rounds: success.rounds,
                    staged_candidates: success.staged_candidates,
                    scratch_bytes: success.scratch_bytes,
                    elapsed,
                },
            }))
        }
        Err(SqlExecFailure::Abort {
            reason,
            rounds,
            staged_candidates,
            scratch_bytes,
        }) => Ok(RunOutcome::Incomplete(IncompleteQueryRun {
            request_id,
            stamp: stamp.clone(),
            reason,
            stats: RunStats {
                rounds,
                staged_candidates,
                scratch_bytes,
                elapsed,
            },
        })),
        Err(SqlExecFailure::Sqlite {
            err,
            rounds,
            staged_candidates,
            scratch_bytes,
        }) => {
            if let Some(reason) = classify_sqlite_abort(&err, &abort_flag, cancel, deadline) {
                Ok(RunOutcome::Incomplete(IncompleteQueryRun {
                    request_id,
                    stamp: stamp.clone(),
                    reason,
                    stats: RunStats {
                        rounds,
                        staged_candidates,
                        scratch_bytes,
                        elapsed,
                    },
                }))
            } else {
                Err(sql_err(err))
            }
        }
        Err(SqlExecFailure::Internal(msg)) => Err(ProjectionError::Index(msg)),
    }
}

#[cfg(feature = "runtime")]
struct SqliteInterruptWatchdog {
    done: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<thread::JoinHandle<()>>,
}

#[cfg(feature = "runtime")]
impl SqliteInterruptWatchdog {
    fn start(
        interrupt: InterruptHandle,
        cancel: CancelHandle,
        deadline: Instant,
        abort_flag: Arc<AtomicU8>,
    ) -> Self {
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let done_bg = Arc::clone(&done);
        let handle = thread::spawn(move || {
            let (lock, cvar) = &*done_bg;
            let mut finished = match lock.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            while !*finished {
                if cancel.is_cancelled() {
                    abort_flag.store(ABORT_CANCELLED, Ordering::Release);
                    interrupt.interrupt();
                    break;
                }
                let now = Instant::now();
                if now >= deadline {
                    abort_flag.store(ABORT_WALL_TIME, Ordering::Release);
                    interrupt.interrupt();
                    break;
                }
                let wait = deadline
                    .saturating_duration_since(now)
                    .min(Duration::from_millis(5));
                finished = match cvar.wait_timeout(finished, wait) {
                    Ok((g, _)) => g,
                    Err(e) => e.into_inner().0,
                };
            }
        });
        Self {
            done,
            handle: Some(handle),
        }
    }

    fn stop(mut self) {
        let (lock, cvar) = &*self.done;
        if let Ok(mut finished) = lock.lock() {
            *finished = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(feature = "runtime")]
struct SqlExecSuccess {
    rows: Vec<Vec<Cell>>,
    rounds: usize,
    staged_candidates: usize,
    scratch_bytes: usize,
}

#[cfg(feature = "runtime")]
enum SqlExecFailure {
    Abort {
        reason: IncompleteReason,
        rounds: usize,
        staged_candidates: usize,
        scratch_bytes: usize,
    },
    Sqlite {
        err: rusqlite::Error,
        rounds: usize,
        staged_candidates: usize,
        scratch_bytes: usize,
    },
    Internal(String),
}

#[cfg(feature = "runtime")]
fn configure_connection_budgets(
    conn: &Connection,
    config: RunnerConfig,
) -> Result<(), ProjectionError> {
    let cache_pragma = format!("PRAGMA cache_size = -{};", config.cache_kib.max(64));
    conn.execute_batch(&format!("PRAGMA temp_store = FILE; {cache_pragma}"))
        .map_err(sql_err)?;

    // Initialize temp database so `temp.page_size` and `temp.max_page_count`
    // apply immediately to all private scratch tables and sorts.
    conn.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS _wros_budget_probe (x INTEGER);
         DROP TABLE IF EXISTS temp._wros_budget_probe;",
    )
    .map_err(sql_err)?;

    let page_size: i64 = conn
        .query_row("PRAGMA temp.page_size", [], |r| r.get(0))
        .unwrap_or(4096)
        .max(512);
    let max_pages = (config.scratch_budget_bytes as i64 / page_size).max(1);
    let _ = conn.query_row(
        &format!("PRAGMA temp.max_page_count = {max_pages}"),
        [],
        |r| r.get::<_, i64>(0),
    );
    Ok(())
}

#[cfg(feature = "runtime")]
fn current_temp_bytes(conn: &Connection) -> usize {
    let page_size: i64 = conn
        .query_row("PRAGMA temp.page_size", [], |r| r.get(0))
        .unwrap_or(4096)
        .max(0);
    let page_count: i64 = conn
        .query_row("PRAGMA temp.page_count", [], |r| r.get(0))
        .unwrap_or(0)
        .max(0);
    usize::try_from(page_size.saturating_mul(page_count)).unwrap_or(usize::MAX)
}

#[cfg(feature = "runtime")]
fn check_immediate_abort(cancel: &CancelHandle, deadline: Instant) -> Option<IncompleteReason> {
    if cancel.is_cancelled() {
        return Some(IncompleteReason::Cancelled);
    }
    if Instant::now() >= deadline {
        return Some(IncompleteReason::LimitReached(Limit::WallTime));
    }
    None
}

#[cfg(feature = "runtime")]
fn classify_sqlite_abort(
    err: &rusqlite::Error,
    abort_flag: &AtomicU8,
    cancel: &CancelHandle,
    deadline: Instant,
) -> Option<IncompleteReason> {
    let code = err.sqlite_error_code();
    if code == Some(ErrorCode::DiskFull) {
        return Some(IncompleteReason::LimitReached(Limit::ScratchSpace));
    }
    if code == Some(ErrorCode::OperationInterrupted) {
        return match abort_flag.load(Ordering::Acquire) {
            ABORT_CANCELLED => Some(IncompleteReason::Cancelled),
            ABORT_WALL_TIME => Some(IncompleteReason::LimitReached(Limit::WallTime)),
            _ => {
                if cancel.is_cancelled() {
                    Some(IncompleteReason::Cancelled)
                } else if Instant::now() >= deadline {
                    Some(IncompleteReason::LimitReached(Limit::WallTime))
                } else {
                    Some(IncompleteReason::Cancelled)
                }
            }
        };
    }
    None
}

#[cfg(feature = "runtime")]
fn execute_staged_plan(
    conn: &Connection,
    staged: &StagedRulePlan,
    config: RunnerConfig,
    cancel: &CancelHandle,
    deadline: Instant,
    cleanup_ddls: &mut Vec<String>,
) -> Result<SqlExecSuccess, SqlExecFailure> {
    let mut rounds = 0usize;
    let mut staged_candidates = 0usize;

    let wrap_err = |err: rusqlite::Error, rounds: usize, staged: usize| SqlExecFailure::Sqlite {
        err,
        rounds,
        staged_candidates: staged,
        scratch_bytes: current_temp_bytes(conn),
    };

    // Materialize helper temp tables if needed by any stratum or the final query.
    if staged.needs_tag_under {
        conn.execute_batch(TAG_UNDER_TEMP_DDL)
            .map_err(|e| wrap_err(e, rounds, staged_candidates))?;
        conn.execute(TAG_UNDER_POPULATE_SQL, [])
            .map_err(|e| wrap_err(e, rounds, staged_candidates))?;
    }
    if staged.needs_effective_type {
        conn.execute_batch(EFFECTIVE_TYPE_TEMP_DDL)
            .map_err(|e| wrap_err(e, rounds, staged_candidates))?;
        conn.execute(EFFECTIVE_TYPE_POPULATE_SQL, [])
            .map_err(|e| wrap_err(e, rounds, staged_candidates))?;
    }

    // Register each table's cleanup as soon as this run has created it, so a
    // partial failure (table created, index fails) still drops the table, but
    // a caller's table with the same name, which made the create fail, stays.
    for spec in &staged.rule_tables {
        for ddl in &spec.create_ddl {
            conn.execute_batch(ddl)
                .map_err(|e| wrap_err(e, rounds, staged_candidates))?;
            if let Some(table) = ddl
                .strip_prefix("CREATE TEMP TABLE ")
                .and_then(|rest| rest.split_whitespace().next())
            {
                let table = table.strip_prefix("temp.").unwrap_or(table);
                let suffix = format!("temp.{table}");
                cleanup_ddls.extend(
                    spec.drop_ddl
                        .iter()
                        .filter(|drop| drop.ends_with(&suffix))
                        .cloned(),
                );
            }
        }
    }

    // Check scratch space after DDL creation.
    check_scratch_budget(conn, config, rounds, staged_candidates)?;

    for stratum in &staged.strata {
        if let Some(reason) = check_immediate_abort(cancel, deadline) {
            return Err(SqlExecFailure::Abort {
                reason,
                rounds,
                staged_candidates,
                scratch_bytes: current_temp_bytes(conn),
            });
        }

        match stratum {
            StratumPlan::NonRecursive { step, .. } | StratumPlan::LinearCte { step, .. } => {
                rounds += 1;
                let remaining = config.limits.candidates.saturating_sub(staged_candidates);
                let inserted = execute_bounded_step(conn, step, remaining.saturating_add(1))
                    .map_err(|e| wrap_err(e, rounds, staged_candidates))?;
                staged_candidates = staged_candidates.saturating_add(inserted);
                if staged_candidates > config.limits.candidates {
                    return Err(SqlExecFailure::Abort {
                        reason: IncompleteReason::LimitReached(Limit::StagedCandidates),
                        rounds,
                        staged_candidates,
                        scratch_bytes: current_temp_bytes(conn),
                    });
                }
                check_scratch_budget(conn, config, rounds, staged_candidates)?;
            }
            StratumPlan::FixedPoint {
                rule_indices,
                seed_steps,
                delta_steps,
            } => {
                // Round 0: Seed base clauses into `_n_*`.
                rounds += 1;
                for seed in seed_steps {
                    if let Some(reason) = check_immediate_abort(cancel, deadline) {
                        return Err(SqlExecFailure::Abort {
                            reason,
                            rounds,
                            staged_candidates,
                            scratch_bytes: current_temp_bytes(conn),
                        });
                    }
                    let remaining = config.limits.candidates.saturating_sub(staged_candidates);
                    let inserted =
                        execute_bounded_step(conn, &seed.step, remaining.saturating_add(1))
                            .map_err(|e| wrap_err(e, rounds, staged_candidates))?;
                    staged_candidates = staged_candidates.saturating_add(inserted);
                    if staged_candidates > config.limits.candidates {
                        return Err(SqlExecFailure::Abort {
                            reason: IncompleteReason::LimitReached(Limit::StagedCandidates),
                            rounds,
                            staged_candidates,
                            scratch_bytes: current_temp_bytes(conn),
                        });
                    }
                }
                check_scratch_budget(conn, config, rounds, staged_candidates)?;

                let mut any_new = promote_next_to_delta_and_full(
                    conn,
                    &staged.rule_tables,
                    rule_indices,
                    rounds,
                    staged_candidates,
                )?;

                // Semi-naive delta rounds until fixed point (0 new tuples).
                while any_new {
                    rounds += 1;
                    if let Some(reason) = check_immediate_abort(cancel, deadline) {
                        return Err(SqlExecFailure::Abort {
                            reason,
                            rounds,
                            staged_candidates,
                            scratch_bytes: current_temp_bytes(conn),
                        });
                    }
                    for delta in delta_steps {
                        if let Some(reason) = check_immediate_abort(cancel, deadline) {
                            return Err(SqlExecFailure::Abort {
                                reason,
                                rounds,
                                staged_candidates,
                                scratch_bytes: current_temp_bytes(conn),
                            });
                        }
                        let remaining = config.limits.candidates.saturating_sub(staged_candidates);
                        let inserted =
                            execute_bounded_step(conn, &delta.step, remaining.saturating_add(1))
                                .map_err(|e| wrap_err(e, rounds, staged_candidates))?;
                        staged_candidates = staged_candidates.saturating_add(inserted);
                        if staged_candidates > config.limits.candidates {
                            return Err(SqlExecFailure::Abort {
                                reason: IncompleteReason::LimitReached(Limit::StagedCandidates),
                                rounds,
                                staged_candidates,
                                scratch_bytes: current_temp_bytes(conn),
                            });
                        }
                    }
                    check_scratch_budget(conn, config, rounds, staged_candidates)?;
                    any_new = promote_next_to_delta_and_full(
                        conn,
                        &staged.rule_tables,
                        rule_indices,
                        rounds,
                        staged_candidates,
                    )?;
                }
            }
        }
    }

    // All strata reached fixed point; run the final projection query.
    let rows = execute_final_select(
        conn,
        &staged.final_query.sql,
        &staged.final_query.params,
        &staged.final_query.columns,
    )
    .map_err(|failure| match failure {
        SqlExecFailure::Sqlite { err, .. } => SqlExecFailure::Sqlite {
            err,
            rounds,
            staged_candidates,
            scratch_bytes: current_temp_bytes(conn),
        },
        other => other,
    })?;

    Ok(SqlExecSuccess {
        rows,
        rounds,
        staged_candidates,
        scratch_bytes: current_temp_bytes(conn),
    })
}

#[cfg(feature = "runtime")]
fn check_scratch_budget(
    conn: &Connection,
    config: RunnerConfig,
    rounds: usize,
    staged_candidates: usize,
) -> Result<(), SqlExecFailure> {
    let bytes = current_temp_bytes(conn);
    if bytes > config.scratch_budget_bytes {
        return Err(SqlExecFailure::Abort {
            reason: IncompleteReason::LimitReached(Limit::ScratchSpace),
            rounds,
            staged_candidates,
            scratch_bytes: bytes,
        });
    }
    Ok(())
}

#[cfg(feature = "runtime")]
fn promote_next_to_delta_and_full(
    conn: &Connection,
    rule_tables: &[crate::graph::query::rules::RuleTableSpec],
    rule_indices: &[usize],
    rounds: usize,
    staged_candidates: usize,
) -> Result<bool, SqlExecFailure> {
    let wrap_err = |err: rusqlite::Error| SqlExecFailure::Sqlite {
        err,
        rounds,
        staged_candidates,
        scratch_bytes: current_temp_bytes(conn),
    };
    let mut total_promoted = 0usize;
    for &idx in rule_indices {
        let spec = &rule_tables[idx];
        let full = &spec.table_name;
        let delta = &spec.delta_table_name;
        let next = &spec.next_table_name;

        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {next}"), [], |r| r.get(0))
            .map_err(wrap_err)?;
        conn.execute(&format!("DELETE FROM {delta}"), [])
            .map_err(wrap_err)?;
        if count > 0 {
            total_promoted += usize::try_from(count).unwrap_or(0);
            conn.execute(
                &format!("INSERT OR IGNORE INTO {full} SELECT * FROM {next}"),
                [],
            )
            .map_err(wrap_err)?;
            conn.execute(
                &format!("INSERT OR IGNORE INTO {delta} SELECT * FROM {next}"),
                [],
            )
            .map_err(wrap_err)?;
            conn.execute(&format!("DELETE FROM {next}"), [])
                .map_err(wrap_err)?;
        }
    }
    Ok(total_promoted > 0)
}

#[cfg(feature = "runtime")]
fn execute_bounded_step(
    conn: &Connection,
    step: &BoundedSqlStep,
    limit_value: usize,
) -> Result<usize, rusqlite::Error> {
    let mut params = step.params.clone();
    if let Some(slot) = params.get_mut(step.limit_param_idx) {
        *slot = SqlParam::Integer(i64::try_from(limit_value).unwrap_or(i64::MAX));
    }
    let mut stmt = conn.prepare(&step.sql)?;
    bind_sql_params_raw(&mut stmt, &params)?;
    stmt.raw_execute()
}

#[cfg(feature = "runtime")]
fn execute_final_select(
    conn: &Connection,
    sql: &str,
    params: &[SqlParam],
    columns: &[ColumnSpec],
) -> Result<Vec<Vec<Cell>>, SqlExecFailure> {
    let mut stmt = conn.prepare(sql).map_err(|err| SqlExecFailure::Sqlite {
        err,
        rounds: 0,
        staged_candidates: 0,
        scratch_bytes: current_temp_bytes(conn),
    })?;
    bind_sql_params_raw(&mut stmt, params).map_err(|err| SqlExecFailure::Sqlite {
        err,
        rounds: 0,
        staged_candidates: 0,
        scratch_bytes: current_temp_bytes(conn),
    })?;

    let mut rows_iter = stmt.raw_query();
    let mut out = Vec::new();
    while let Some(row) = rows_iter.next().map_err(|err| SqlExecFailure::Sqlite {
        err,
        rounds: 0,
        staged_candidates: 0,
        scratch_bytes: current_temp_bytes(conn),
    })? {
        let mut cells = Vec::with_capacity(columns.len());
        for (idx, col) in columns.iter().enumerate() {
            let raw = match row.get_ref(idx).map_err(|err| SqlExecFailure::Sqlite {
                err,
                rounds: 0,
                staged_candidates: 0,
                scratch_bytes: current_temp_bytes(conn),
            })? {
                ValueRef::Text(bytes) => std::str::from_utf8(bytes)
                    .map_err(|e| SqlExecFailure::Internal(e.to_string()))?
                    .to_string(),
                other => {
                    return Err(SqlExecFailure::Internal(format!(
                        "Unexpected SQLite cell type {other:?} at column {idx}"
                    )));
                }
            };
            let cell =
                decode_cell(&raw, col.kind).map_err(|e| SqlExecFailure::Internal(e.to_string()))?;
            cells.push(cell);
        }
        out.push(cells);
    }
    Ok(out)
}

#[cfg(feature = "runtime")]
fn bind_sql_params(
    stmt: &mut rusqlite::Statement<'_>,
    params: &[SqlParam],
) -> Result<(), ProjectionError> {
    bind_sql_params_raw(stmt, params).map_err(sql_err)
}

#[cfg(feature = "runtime")]
fn bind_sql_params_raw(
    stmt: &mut rusqlite::Statement<'_>,
    params: &[SqlParam],
) -> Result<(), rusqlite::Error> {
    for (idx, param) in params.iter().enumerate() {
        let pos = idx + 1;
        match param {
            SqlParam::Text(s) => stmt.raw_bind_parameter(pos, s.as_str())?,
            SqlParam::Integer(i) => stmt.raw_bind_parameter(pos, *i)?,
            SqlParam::Real(f) => stmt.raw_bind_parameter(pos, *f)?,
            SqlParam::Blob(b) => stmt.raw_bind_parameter(pos, b.as_slice())?,
            SqlParam::Null => stmt.raw_bind_parameter(pos, rusqlite::types::Null)?,
        }
    }
    Ok(())
}

#[cfg(feature = "runtime")]
fn sql_err(err: rusqlite::Error) -> ProjectionError {
    ProjectionError::Index(err.to_string())
}

// ---------------------------------------------------------------------------
// Non-blocking QueryCoordinator (keeps work off the input loop & discards
// late completions by RequestId and Revision)
// ---------------------------------------------------------------------------

struct ActiveRequest {
    id: RequestId,
    revision: Revision,
    cancel: CancelHandle,
    #[cfg(feature = "runtime")]
    interrupt: Arc<Mutex<Option<InterruptHandle>>>,
}

impl ActiveRequest {
    fn cancel_now(&self) {
        self.cancel.cancel();
        #[cfg(feature = "runtime")]
        if let Ok(guard) = self.interrupt.lock()
            && let Some(handle) = guard.as_ref()
        {
            handle.interrupt();
        }
    }
}

/// One worker's result, labelled with the request and revision it ran for, so
/// a superseded request's error is never taken for the active one's.
#[derive(Debug)]
pub struct Completion {
    pub request_id: RequestId,
    pub revision: Revision,
    pub result: Result<RunOutcome, ProjectionError>,
}

/// Non-blocking coordinator that runs queries on worker threads, cancels
/// superseded requests immediately, and discards late completions whose
/// [`RequestId`] or [`Revision`] no longer matches the active view.
pub struct QueryCoordinator {
    next_id: u64,
    active: Option<ActiveRequest>,
    tx: Sender<Completion>,
    rx: Receiver<Completion>,
    discarded_count: usize,
}

impl Default for QueryCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl QueryCoordinator {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            next_id: 1,
            active: None,
            tx,
            rx,
            discarded_count: 0,
        }
    }

    pub fn active_request_id(&self) -> Option<RequestId> {
        self.active.as_ref().map(|a| a.id)
    }

    pub fn discarded_count(&self) -> usize {
        self.discarded_count
    }

    /// Cancel the currently active request (e.g., on `Esc`, view close, or a
    /// new search) without blocking.
    pub fn cancel_active(&mut self) {
        if let Some(prev) = self.active.take() {
            prev.cancel_now();
        }
    }

    /// Submit a reference-store query on a background thread. Cancels any
    /// previous active request and returns immediately so the input loop never
    /// blocks.
    pub fn submit_reference(
        &mut self,
        store: Arc<ReferenceStore>,
        stamp: ReadStamp,
        saved: SavedDefinition,
        checked: CheckedQuery,
        cursor: Option<Cursor>,
        config: RunnerConfig,
    ) -> RequestId {
        self.submit_reference_inner(store, stamp, saved, checked, cursor, config, None)
    }

    #[doc(hidden)]
    #[allow(clippy::too_many_arguments)]
    pub fn submit_reference_with_barrier(
        &mut self,
        store: Arc<ReferenceStore>,
        stamp: ReadStamp,
        saved: SavedDefinition,
        checked: CheckedQuery,
        cursor: Option<Cursor>,
        config: RunnerConfig,
        started: Sender<()>,
        release: Receiver<()>,
    ) -> RequestId {
        self.submit_reference_inner(
            store,
            stamp,
            saved,
            checked,
            cursor,
            config,
            Some((started, release)),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn submit_reference_inner(
        &mut self,
        store: Arc<ReferenceStore>,
        stamp: ReadStamp,
        saved: SavedDefinition,
        checked: CheckedQuery,
        cursor: Option<Cursor>,
        config: RunnerConfig,
        barrier: Option<(Sender<()>, Receiver<()>)>,
    ) -> RequestId {
        self.cancel_active();
        let id = RequestId(self.next_id);
        self.next_id += 1;
        let cancel = CancelHandle::default();
        self.active = Some(ActiveRequest {
            id,
            revision: stamp.revision.clone(),
            cancel: cancel.clone(),
            #[cfg(feature = "runtime")]
            interrupt: Arc::new(Mutex::new(None)),
        });

        let tx = self.tx.clone();
        let revision = stamp.revision.clone();
        thread::spawn(move || {
            if let Some((started, release)) = barrier {
                let _ = started.send(());
                let _ = release.recv();
            }
            let res = run_reference_query(
                &store,
                &stamp,
                RunRequest {
                    saved: &saved,
                    checked: &checked,
                    cursor: cursor.as_ref(),
                    config,
                    request_id: id,
                    cancel: &cancel,
                },
            );
            let _ = tx.send(Completion {
                request_id: id,
                revision,
                result: res,
            });
        });
        id
    }

    /// Submit a SQLite query against a WAL database file on a background
    /// thread. Cancels and interrupts any previous active request and returns
    /// immediately.
    #[cfg(feature = "runtime")]
    pub fn submit_sqlite(
        &mut self,
        db_path: PathBuf,
        stamp: ReadStamp,
        saved: SavedDefinition,
        checked: CheckedQuery,
        cursor: Option<Cursor>,
        config: RunnerConfig,
    ) -> RequestId {
        self.cancel_active();
        let id = RequestId(self.next_id);
        self.next_id += 1;
        let cancel = CancelHandle::default();
        let interrupt_slot = Arc::new(Mutex::new(None));
        self.active = Some(ActiveRequest {
            id,
            revision: stamp.revision.clone(),
            cancel: cancel.clone(),
            interrupt: Arc::clone(&interrupt_slot),
        });

        let tx = self.tx.clone();
        let revision = stamp.revision.clone();
        thread::spawn(move || {
            let res = (|| -> Result<RunOutcome, ProjectionError> {
                let mut conn = Connection::open_with_flags(
                    &db_path,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )
                .map_err(sql_err)?;
                let handle = conn.get_interrupt_handle();
                if let Ok(mut guard) = interrupt_slot.lock() {
                    *guard = Some(handle);
                }
                if cancel.is_cancelled() {
                    return Ok(RunOutcome::Incomplete(IncompleteQueryRun {
                        request_id: id,
                        stamp: stamp.clone(),
                        reason: IncompleteReason::Cancelled,
                        stats: RunStats::default(),
                    }));
                }
                conn.busy_timeout(Duration::from_secs(2)).map_err(sql_err)?;
                conn.execute_batch("BEGIN DEFERRED;").map_err(sql_err)?;
                let outcome = run_sqlite_query(
                    &mut conn,
                    &stamp,
                    RunRequest {
                        saved: &saved,
                        checked: &checked,
                        cursor: cursor.as_ref(),
                        config,
                        request_id: id,
                        cancel: &cancel,
                    },
                );
                let _ = conn.execute_batch("ROLLBACK;");
                outcome
            })();
            let _ = tx.send(Completion {
                request_id: id,
                revision,
                result: res,
            });
        });
        id
    }

    /// Non-blocking poll for completed results. Discards any late completion
    /// whose [`RequestId`] or [`Revision`] does not match the currently active
    /// request and `current_revision`.
    pub fn poll(
        &mut self,
        current_revision: &Revision,
    ) -> Option<Result<RunOutcome, ProjectionError>> {
        loop {
            match self.rx.try_recv() {
                Ok(msg) => {
                    if let Some(accepted) = self.filter_completion(msg, current_revision) {
                        return Some(accepted);
                    }
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => return None,
            }
        }
    }

    /// Filter a single completion against the active request ID and current
    /// revision, discarding stale or superseded completions, errors included.
    pub fn filter_completion(
        &mut self,
        msg: Completion,
        current_revision: &Revision,
    ) -> Option<Result<RunOutcome, ProjectionError>> {
        let Some(active) = self.active.as_ref() else {
            self.discarded_count += 1;
            return None;
        };
        let superseded = msg.request_id != active.id
            || msg.revision != active.revision
            || active.revision != *current_revision
            || msg
                .result
                .as_ref()
                .is_ok_and(|outcome| outcome.stamp().revision != *current_revision);
        if superseded {
            self.discarded_count += 1;
            return None;
        }
        Some(msg.result)
    }

    /// Blocking helper (bounded by `timeout`) useful for tests and batch
    /// callers waiting for the active request while discarding late results.
    pub fn wait_for_active(
        &mut self,
        current_revision: &Revision,
        timeout: Duration,
    ) -> Option<Result<RunOutcome, ProjectionError>> {
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let remaining = deadline.saturating_duration_since(now);
            match self.rx.recv_timeout(remaining) {
                Ok(msg) => {
                    if let Some(accepted) = self.filter_completion(msg, current_revision) {
                        return Some(accepted);
                    }
                }
                Err(_) => return None,
            }
        }
    }
}

#[cfg(test)]
mod rc36_r158b_tests {
    #[cfg(feature = "runtime")]
    use super::*;

    #[cfg(feature = "runtime")]
    #[test]
    fn rc36_cr250_050_indexed_text_query_fits_default_deadline() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(QUERY_SCHEMA_SQL).unwrap();
        conn.execute_batch(
            r#"WITH RECURSIVE nums(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM nums WHERE i<50000)
               INSERT INTO graph_items(item, body, body_json, status)
               SELECT printf('n-%016x-%016x',i,1),
                      CASE WHEN i=50000 THEN 'alpha' ELSE 'beta' END,
                      CASE WHEN i=50000 THEN '{"Text":"alpha"}' ELSE '{"Text":"beta"}' END, 'live'
               FROM nums;"#,
        )
        .unwrap();
        let saved = crate::graph::query::SavedDefinition::from(crate::schema::SavedQuery::Text(
            "alpha".into(),
        ));
        let checked = crate::graph::query::check_definition(&saved, Limits::default()).unwrap();
        let stamp = ReadStamp {
            revision: Revision {
                library: crate::graph::LibraryId(1),
                frontier: Default::default(),
                schema: 1,
            },
            status: crate::graph::projection::IndexStatus::Current,
        };
        let cancel = CancelHandle::default();
        let start = Instant::now();
        let result = run_sqlite_query(
            &mut conn,
            &stamp,
            RunRequest {
                request_id: RequestId(1),
                saved: &saved,
                checked: &checked,
                config: RunnerConfig::default(),
                cursor: None,
                cancel: &cancel,
            },
        )
        .unwrap();
        let RunOutcome::Complete(run) = result else {
            panic!("query did not finish")
        };
        assert_eq!(run.page.page.rows.len(), 1);
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }

    #[cfg(feature = "runtime")]
    #[test]
    fn rc36_cr250_049() {
        let mut conn = Connection::open_in_memory().expect("open sqlite");
        let saved = crate::graph::query::SavedDefinition::from(crate::schema::SavedQuery::Text(
            "alpha".to_string(),
        ));
        let checked =
            crate::graph::query::check_definition(&saved, Limits::default()).expect("check legacy");
        let stamp = ReadStamp {
            revision: Revision {
                library: crate::graph::LibraryId(1),
                frontier: std::collections::BTreeSet::new(),
                schema: 1,
            },
            status: crate::graph::projection::IndexStatus::Current,
        };
        let cancel = CancelHandle::default();
        let config = RunnerConfig {
            progress_interval_ops: 1,
            ..RunnerConfig::default()
        };
        conn.execute_batch(QUERY_SCHEMA_SQL).expect("schema");
        let outcome = run_sqlite_query(
            &mut conn,
            &stamp,
            RunRequest {
                request_id: RequestId(1),
                saved: &saved,
                checked: &checked,
                config,
                cursor: None,
                cancel: &cancel,
            },
        )
        .expect("run sqlite query");
        assert!(matches!(outcome, RunOutcome::Complete(_)));
    }

    #[cfg(feature = "runtime")]
    #[test]
    fn rc36_cr250_051() {
        let conn = Connection::open_in_memory().expect("open sqlite");
        let staged = StagedRulePlan {
            needs_tag_under: false,
            needs_effective_type: false,
            rule_tables: vec![crate::graph::query::rules::RuleTableSpec {
                rule_name: "r".to_string(),
                table_name: "temp._r_0".to_string(),
                delta_table_name: "temp._d_0".to_string(),
                next_table_name: "temp._n_0".to_string(),
                needs_delta_tables: false,
                column_count: 1,
                create_ddl: vec![
                    "CREATE TEMP TABLE temp._r_0 (c0 TEXT)".to_string(),
                    "THIS IS INVALID INDEX SQL".to_string(),
                ],
                drop_ddl: vec!["DROP TABLE IF EXISTS temp._r_0".to_string()],
            }],
            strata: Vec::new(),
            final_query: crate::graph::query::sql::CompiledSql {
                sql: "SELECT 1".to_string(),
                params: Vec::new(),
                columns: Vec::new(),
                preserves_legacy_order: false,
            },
            columns: Vec::new(),
        };
        let mut cleanup_ddls = Vec::new();
        let cancel = CancelHandle::default();
        let res = execute_staged_plan(
            &conn,
            &staged,
            RunnerConfig::default(),
            &cancel,
            Instant::now() + Duration::from_secs(5),
            &mut cleanup_ddls,
        );
        assert!(res.is_err(), "invalid second DDL must fail");
        assert!(
            cleanup_ddls.iter().any(|sql| sql.contains("_r_0")),
            "cleanup must be registered before second DDL fails: {cleanup_ddls:?}"
        );
        for drop_sql in cleanup_ddls.iter().rev() {
            conn.execute_batch(drop_sql).expect("cleanup must succeed");
        }
    }

    #[cfg(feature = "runtime")]
    #[test]
    fn cr265_arch_cleanup_never_drops_a_callers_table() {
        let conn = Connection::open_in_memory().expect("open sqlite");
        conn.execute_batch("CREATE TEMP TABLE _r_0 (mine TEXT); INSERT INTO _r_0 VALUES ('kept');")
            .expect("caller table");
        let staged = StagedRulePlan {
            needs_tag_under: false,
            needs_effective_type: false,
            rule_tables: vec![crate::graph::query::rules::RuleTableSpec {
                rule_name: "r".to_string(),
                table_name: "temp._r_0".to_string(),
                delta_table_name: "temp._d_0".to_string(),
                next_table_name: "temp._n_0".to_string(),
                needs_delta_tables: false,
                column_count: 1,
                create_ddl: vec!["CREATE TEMP TABLE _r_0 (c0 TEXT)".to_string()],
                drop_ddl: vec!["DROP TABLE IF EXISTS temp._r_0".to_string()],
            }],
            strata: Vec::new(),
            final_query: crate::graph::query::sql::CompiledSql {
                sql: "SELECT 1".to_string(),
                params: Vec::new(),
                columns: Vec::new(),
                preserves_legacy_order: false,
            },
            columns: Vec::new(),
        };
        let mut cleanup_ddls = Vec::new();
        let cancel = CancelHandle::default();
        let res = execute_staged_plan(
            &conn,
            &staged,
            RunnerConfig::default(),
            &cancel,
            Instant::now() + Duration::from_secs(5),
            &mut cleanup_ddls,
        );
        assert!(res.is_err(), "the name is taken, so the create fails");
        assert!(cleanup_ddls.is_empty(), "{cleanup_ddls:?}");
        let kept: String = conn
            .query_row("SELECT mine FROM _r_0", [], |row| row.get(0))
            .expect("caller table still there");
        assert_eq!(kept, "kept");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::projection::IndexStatus;

    #[test]
    fn rc36_cr250_047() {
        let make_run = |offset: usize, next: Option<Cursor>| CompleteQueryRun {
            request_id: RequestId(1),
            stamp: ReadStamp {
                revision: Revision {
                    library: crate::graph::LibraryId(1),
                    frontier: std::collections::BTreeSet::new(),
                    schema: 1,
                },
                status: IndexStatus::Current,
            },
            offset,
            page: QueryPage {
                page: Page {
                    rows: Vec::new(),
                    next,
                },
                truncated: false,
            },
            stats: RunStats {
                rounds: 1,
                staged_candidates: 0,
                scratch_bytes: 0,
                elapsed: Duration::ZERO,
            },
        };

        assert!(make_run(0, None).is_authoritative_full_set());
        assert!(!make_run(2, None).is_authoritative_full_set());
    }

    #[cfg(feature = "runtime")]
    #[test]
    fn rc36_cr250_048() {
        let path =
            std::env::temp_dir().join(format!("wros-rc36-cr250-048-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let stamp = ReadStamp {
            revision: Revision {
                library: crate::graph::LibraryId(1),
                frontier: std::collections::BTreeSet::new(),
                schema: 1,
            },
            status: IndexStatus::Current,
        };
        let store = ReferenceStore::default();
        if let Err(err) = PinnedSqliteQueryDb::create_from_reference(&path, &store, stamp.clone()) {
            panic!("first seed should succeed: {err:?}");
        }
        assert!(
            PinnedSqliteQueryDb::create_from_reference(&path, &store, stamp).is_err(),
            "reusing seeded db path must fail"
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
    }
}

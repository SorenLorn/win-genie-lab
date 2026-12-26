//! P2-C-P0-3 isolated UIA helper scheduler.
//!
//! The anim worker never waits for a helper: cache misses enqueue a bounded request and
//! return `target_unresolved`. A bounded worker pool (hard cap: 2 concurrent helper
//! processes) owns lazy workers that dispatch requests to short-lived one-shot helpers.
//! Each helper runs in its own KillOnJobClose Job Object so timeout termination, crash
//! reclamation and daemon-exit cleanup cannot affect other requests or leave children
//! behind. Results are only cached after request-id, helper-PID and target identity
//! validation (PID + process creation time + current tray layout).

use crate::daemon::{cache_put_lookup_result, CacheWrite};
use crate::win;
use lumen_protocol::RectI32;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use uia_helper_protocol::{
    ErrorCode, Request, Response, Status, DEFAULT_HELPER_DEADLINE_MS, REQUEST_SIZE, RESPONSE_SIZE,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetHandleInformation, GENERIC_WRITE, HANDLE, HANDLE_FLAG_INHERIT,
    HWND, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Pipes::{CreatePipe, PeekNamedPipe};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
};

/// Hard concurrency cap for active helper processes (target concurrency cap from P0-3).
const MAX_CONCURRENT_HELPERS: usize = 2;
const HELPER_HARD_TIMEOUT_MS: u32 = 2000;
const HELPER_REAP_TIMEOUT_MS: u32 = 250;
const SHUTDOWN_JOIN_TIMEOUT_MS: u64 = 500;
const WORKER_IDLE_EXIT_MS: u64 = 15_000;
const MAX_PENDING_REQUESTS: usize = 8;
const QUEUE_MAX_AGE_MS: u64 = 5_000;
const NEGATIVE_COOLDOWN_MS: u64 = 1_000;
const SPAWN_MIN_INTERVAL_MS: u64 = 100;
const SPAWN_RATE_WINDOW_MS: u64 = 10_000;
const SPAWN_RATE_MAX: usize = 20;
const FAILURE_BACKOFF_BASE_MS: u64 = 500;
const FAILURE_BACKOFF_MAX_MS: u64 = 5_000;
const CIRCUIT_OPEN_THRESHOLD: u32 = 5;
const CIRCUIT_OPEN_BASE_MS: u64 = 30_000;
const CIRCUIT_OPEN_MAX_MS: u64 = 300_000;
const LAST_NEGATIVE_MAX: usize = 64;
const HELPER_EXE_NAME: &str = "lumen-uia-helper.exe";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct TargetKey {
    hwnd_raw: u64,
    target_pid: u32,
    target_create_time: u64,
}

#[derive(Clone, Copy)]
struct PendingRequest {
    token: u64,
    hwnd_raw: u64,
    target_pid: u32,
    target_create_time: u64,
    tray_raw: u64,
    tray_rect: RectI32,
    header_rect: RectI32,
    enqueued_at_ms: u64,
}

impl PendingRequest {
    fn key(&self) -> TargetKey {
        TargetKey {
            hwnd_raw: self.hwnd_raw,
            target_pid: self.target_pid,
            target_create_time: self.target_create_time,
        }
    }
}

struct SchedulerState {
    /// True while at least one worker thread is alive (kept for shutdown callers/tests).
    started: bool,
    shutdown: bool,
    active_workers: usize,
    pending: VecDeque<PendingRequest>,
    pending_or_running: HashSet<TargetKey>,
    running_tokens: HashMap<TargetKey, u64>,
    running_jobs: HashMap<u64, usize>,
    cancelled_tokens: HashSet<u64>,
    last_negative: HashMap<TargetKey, u64>,
    last_attempt_ms: u64,
    failure_streak: u32,
    backoff_until_ms: u64,
    circuit_open_until_ms: u64,
    circuit_open_ms: u64,
    spawn_times: VecDeque<u64>,
    next_token: u64,
    next_request_id: u64,
}

impl SchedulerState {
    fn new() -> Self {
        Self {
            started: false,
            shutdown: false,
            active_workers: 0,
            pending: VecDeque::new(),
            pending_or_running: HashSet::new(),
            running_tokens: HashMap::new(),
            running_jobs: HashMap::new(),
            cancelled_tokens: HashSet::new(),
            last_negative: HashMap::new(),
            last_attempt_ms: 0,
            failure_streak: 0,
            backoff_until_ms: 0,
            circuit_open_until_ms: 0,
            circuit_open_ms: 0,
            spawn_times: VecDeque::new(),
            next_token: 1,
            next_request_id: 0,
        }
    }

    /// Mark the scheduler terminal before any cleanup/wait. Must be called under the lock.
    fn begin_shutdown(&mut self) -> (Vec<usize>, bool) {
        self.shutdown = true;
        self.pending.clear();
        self.pending_or_running.clear();
        self.running_tokens.clear();
        self.cancelled_tokens.clear();
        let jobs: Vec<usize> = self.running_jobs.values().copied().collect();
        self.running_jobs.clear();
        let was_active = self.active_workers > 0;
        (jobs, was_active)
    }
}

fn scheduler() -> &'static (Mutex<SchedulerState>, Condvar) {
    static SCHEDULER: OnceLock<(Mutex<SchedulerState>, Condvar)> = OnceLock::new();
    SCHEDULER.get_or_init(|| (Mutex::new(SchedulerState::new()), Condvar::new()))
}

/// Monotonic millisecond clock shared by the scheduler and daemon cache so TTL,
/// cooldowns, rate limits and F-2 ordering cannot be broken by wall-clock jumps.
pub(crate) fn monotonic_now_ms() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

fn rate_limited_log(tag: &'static str, message: String, interval_ms: u64) {
    static LOG_TIMES: OnceLock<Mutex<HashMap<&'static str, u64>>> = OnceLock::new();
    let lock = LOG_TIMES.get_or_init(|| Mutex::new(HashMap::new()));
    let now = monotonic_now_ms();
    let Ok(mut times) = lock.lock() else { return };
    let allowed = times
        .get(tag)
        .map(|last| now.saturating_sub(*last) >= interval_ms)
        .unwrap_or(true);
    if allowed {
        times.insert(tag, now);
        drop(times);
        println!("{tag} {message}");
    }
}

fn helper_file_name_ok(name: &str) -> bool {
    name.eq_ignore_ascii_case(HELPER_EXE_NAME)
}

fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if rest.as_bytes().get(1) == Some(&b':') {
            return PathBuf::from(rest.to_string());
        }
    }
    path
}

fn validate_helper_path(path: PathBuf) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("helper path must be absolute".into());
    }
    let canonical = std::fs::canonicalize(&path)
        .map_err(|e| format!("helper path canonicalize failed: {e}"))?;
    let meta =
        std::fs::metadata(&canonical).map_err(|e| format!("helper path metadata failed: {e}"))?;
    if !meta.is_file() {
        return Err("helper path is not a regular file".into());
    }
    let name = canonical.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if !helper_file_name_ok(name) {
        return Err(format!("unexpected helper filename: {name}"));
    }
    Ok(strip_verbatim_prefix(canonical))
}

/// Resolve the helper executable strictly next to the running daemon executable.
/// Never uses the current working directory or PATH lookup and rejects non-regular
/// files / mismatched names. Test-only override is compiled out of production builds.
pub fn helper_executable_path() -> Result<PathBuf, String> {
    #[cfg(test)]
    if let Ok(override_path) = std::env::var("LUMEN_UIA_HELPER_TEST_PATH") {
        if !override_path.is_empty() {
            return validate_helper_path(PathBuf::from(override_path));
        }
    }
    let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "current_exe has no parent directory".to_string())?;
    validate_helper_path(dir.join(HELPER_EXE_NAME))
}

fn desired_total_workers(running_count: usize, pending_len: usize) -> usize {
    running_count
        .saturating_add(pending_len)
        .min(MAX_CONCURRENT_HELPERS)
}

/// Same-target requests are merged while queued/running, keyed by window HWND AND
/// target process identity so a reused HWND from a different process is not merged.
/// A failed/negative lookup suppresses immediate re-spawn for NEGATIVE_COOLDOWN_MS.
fn is_duplicate_or_cooling(st: &SchedulerState, key: &TargetKey, now: u64) -> bool {
    st.pending_or_running.contains(key)
        || st
            .last_negative
            .get(key)
            .is_some_and(|last| now.saturating_sub(*last) < NEGATIVE_COOLDOWN_MS)
}

fn spawn_worker_locked(st: &mut SchedulerState) -> bool {
    if st.active_workers >= MAX_CONCURRENT_HELPERS {
        return false;
    }
    st.active_workers += 1;
    st.started = true;
    let worker_index = st.active_workers;
    match std::thread::Builder::new()
        .name(format!("lumen-uia-worker-{worker_index}"))
        .spawn(worker_loop)
    {
        Ok(_) => true,
        Err(_) => {
            st.active_workers = st.active_workers.saturating_sub(1);
            if st.active_workers == 0 {
                st.started = false;
            }
            false
        }
    }
}

/// Non-blocking cache-miss entry point called from `target_for` on the anim worker.
pub fn request_lookup(
    hwnd_raw: u64,
    tray_raw: u64,
    tray_rect: RectI32,
    header_rect: RectI32,
    target_pid: u32,
    target_create_time: u64,
) {
    if hwnd_raw == 0 || tray_raw == 0 || target_pid == 0 || target_create_time == 0 {
        return;
    }
    let (mutex, cv) = scheduler();
    let mut st = match mutex.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if st.shutdown {
        return;
    }
    let now = monotonic_now_ms();
    let key = TargetKey {
        hwnd_raw,
        target_pid,
        target_create_time,
    };
    if is_duplicate_or_cooling(&st, &key, now) {
        return;
    }
    if st.pending.len() >= MAX_PENDING_REQUESTS {
        drop(st);
        rate_limited_log(
            "UIA_HELPER_QUEUE_FULL",
            format!("hwnd=0x{hwnd_raw:X} pending={MAX_PENDING_REQUESTS}"),
            1000,
        );
        return;
    }
    let mut token = st.next_token;
    st.next_token = st.next_token.wrapping_add(1);
    if st.next_token == 0 {
        st.next_token = 1;
    }
    if token == 0 {
        token = 1;
    }
    st.pending_or_running.insert(key);
    st.pending.push_back(PendingRequest {
        token,
        hwnd_raw,
        target_pid,
        target_create_time,
        tray_raw,
        tray_rect,
        header_rect,
        enqueued_at_ms: now,
    });
    let desired = desired_total_workers(st.running_tokens.len(), st.pending.len());
    while st.active_workers < desired {
        if !spawn_worker_locked(&mut st) {
            break;
        }
    }
    if st.active_workers == 0 {
        if let Some(pos) = st.pending.iter().rposition(|p| p.token == token) {
            if let Some(p) = st.pending.remove(pos) {
                st.pending_or_running.remove(&p.key());
            }
        }
        drop(st);
        rate_limited_log(
            "UIA_HELPER_SPAWN_FAIL",
            format!("hwnd=0x{hwnd_raw:X} reason=worker_thread_spawn_failed"),
            1000,
        );
        return;
    }
    drop(st);
    cv.notify_all();
}

/// Cancel a queued request (removed immediately) or a running request (marked so its
/// eventual result is discarded; the helper is still reaped by its Job Object).
#[allow(dead_code)]
pub fn cancel_lookup(hwnd_raw: u64, target_pid: u32, target_create_time: u64) -> bool {
    if hwnd_raw == 0 || target_pid == 0 || target_create_time == 0 {
        return false;
    }
    let key = TargetKey {
        hwnd_raw,
        target_pid,
        target_create_time,
    };
    let (mutex, _cv) = scheduler();
    let Ok(mut st) = mutex.lock() else {
        return false;
    };
    cancel_lookup_locked(&mut st, key)
}

fn cancel_lookup_locked(st: &mut SchedulerState, key: TargetKey) -> bool {
    if st.shutdown {
        return false;
    }
    if let Some(pos) = st.pending.iter().position(|p| p.key() == key) {
        if let Some(p) = st.pending.remove(pos) {
            st.pending_or_running.remove(&p.key());
        }
        return true;
    }
    if let Some(&token) = st.running_tokens.get(&key) {
        st.cancelled_tokens.insert(token);
        return true;
    }
    false
}

/// Stop all workers and terminate active helpers. Terminal even when no worker is
/// active: no new request may start a worker after shutdown. Waits on the scheduler
/// Condvar for active workers to exit; each worker owns and closes its Job handle.
pub fn shutdown() {
    let (mutex, cv) = scheduler();
    let was_active = {
        let mut st = match mutex.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        let (jobs, active) = st.begin_shutdown();
        for job in jobs {
            unsafe {
                TerminateJobObject(job as HANDLE, 1);
            }
        }
        cv.notify_all();
        active
    };
    if was_active {
        let deadline = Instant::now() + Duration::from_millis(SHUTDOWN_JOIN_TIMEOUT_MS);
        let mut guard = match mutex.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        while guard.active_workers > 0 {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (next, _) = match cv.wait_timeout(guard, deadline - now) {
                Ok(v) => v,
                Err(_) => break,
            };
            guard = next;
        }
        cv.notify_all();
    }
}

fn prune_stale_pending(st: &mut SchedulerState, now: u64) {
    let mut kept = VecDeque::with_capacity(st.pending.len());
    while let Some(p) = st.pending.pop_front() {
        if now.saturating_sub(p.enqueued_at_ms) > QUEUE_MAX_AGE_MS {
            st.pending_or_running.remove(&p.key());
            rate_limited_log(
                "UIA_HELPER_QUEUE_DROP",
                format!("hwnd=0x{:X} reason=stale", p.hwnd_raw),
                1000,
            );
        } else {
            kept.push_back(p);
        }
    }
    st.pending = kept;
}

fn drop_front(st: &mut SchedulerState, reason: &'static str) {
    if let Some(p) = st.pending.pop_front() {
        st.pending_or_running.remove(&p.key());
        rate_limited_log(
            "UIA_HELPER_QUEUE_DROP",
            format!("hwnd=0x{:X} reason={reason}", p.hwnd_raw),
            1000,
        );
    }
}

fn create_job() -> Result<usize, String> {
    // Safety: the job handle is null-checked and closed on the failure path; the
    // `JOBOBJECT_EXTENDED_LIMIT_INFORMATION` buffer is zero-initialized and sized
    // by the struct definition.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(format!("CreateJobObjectW failed: {}", GetLastError()));
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        info.BasicLimitInformation.ActiveProcessLimit = 1;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 {
            let err = GetLastError();
            CloseHandle(job);
            return Err(format!("SetInformationJobObject failed: {err}"));
        }
        Ok(job as usize)
    }
}

struct WorkerDispatch {
    req: PendingRequest,
    request_id: u64,
    job_handle: usize,
}

struct AttrListGuard(LPPROC_THREAD_ATTRIBUTE_LIST);
impl Drop for AttrListGuard {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.0);
        }
    }
}

struct OwnedHandle(HANDLE);
impl OwnedHandle {
    fn new(h: HANDLE) -> Self {
        Self(h)
    }
    fn raw(&self) -> HANDLE {
        self.0
    }
}
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

fn worker_loop() {
    let (mutex, cv) = scheduler();
    loop {
        let dispatch = {
            let mut st = match mutex.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            loop {
                if st.shutdown {
                    st.active_workers = st.active_workers.saturating_sub(1);
                    if st.active_workers == 0 {
                        st.started = false;
                    }
                    cv.notify_all();
                    return;
                }
                let now = monotonic_now_ms();
                prune_stale_pending(&mut st, now);
                if st.pending.is_empty() {
                    let (guard, timed_out) =
                        match cv.wait_timeout(st, Duration::from_millis(WORKER_IDLE_EXIT_MS)) {
                            Ok(v) => v,
                            Err(_) => return,
                        };
                    st = guard;
                    if st.shutdown {
                        continue;
                    }
                    if timed_out.timed_out() && st.pending.is_empty() {
                        st.active_workers = st.active_workers.saturating_sub(1);
                        if st.active_workers == 0 {
                            st.started = false;
                        }
                        cv.notify_all();
                        return;
                    }
                    continue;
                }

                let front = *st.pending.front().unwrap();
                let current_tray =
                    win::find_taskbar_for_rect(front.header_rect).map(|h| h as usize as u64);
                let current_rect =
                    current_tray.and_then(|t| win::get_window_rect(t as usize as HWND));
                if current_tray != Some(front.tray_raw) || current_rect != Some(front.tray_rect) {
                    drop_front(&mut st, "layout_changed");
                    continue;
                }
                if st
                    .last_negative
                    .get(&front.key())
                    .is_some_and(|last| now.saturating_sub(*last) < NEGATIVE_COOLDOWN_MS)
                {
                    drop_front(&mut st, "negative_cooldown");
                    continue;
                }
                let app_hwnd = front.hwnd_raw as usize as HWND;
                let app_ok = win::is_window(app_hwnd)
                    && win::get_window_pid(app_hwnd) == front.target_pid
                    && win::get_process_creation_time(front.target_pid)
                        == Some(front.target_create_time);
                if !app_ok {
                    drop_front(&mut st, "target_identity_changed");
                    continue;
                }

                while let Some(&t) = st.spawn_times.front() {
                    if now.saturating_sub(t) >= SPAWN_RATE_WINDOW_MS {
                        st.spawn_times.pop_front();
                    } else {
                        break;
                    }
                }
                let rate_wait = if st.circuit_open_until_ms > now {
                    st.circuit_open_until_ms - now
                } else if st.backoff_until_ms > now {
                    st.backoff_until_ms - now
                } else if st.last_attempt_ms != 0
                    && now.saturating_sub(st.last_attempt_ms) < SPAWN_MIN_INTERVAL_MS
                {
                    SPAWN_MIN_INTERVAL_MS - now.saturating_sub(st.last_attempt_ms)
                } else if st.spawn_times.len() >= SPAWN_RATE_MAX {
                    let oldest = *st.spawn_times.front().unwrap_or(&now);
                    SPAWN_RATE_WINDOW_MS.saturating_sub(now.saturating_sub(oldest))
                } else {
                    0
                };
                if rate_wait > 0 {
                    let wait_for = rate_wait.clamp(1, 100);
                    let (guard, _) = match cv.wait_timeout(st, Duration::from_millis(wait_for)) {
                        Ok(v) => v,
                        Err(_) => return,
                    };
                    st = guard;
                    continue;
                }

                let req = match st.pending.pop_front() {
                    Some(p) => p,
                    None => continue,
                };
                let job_handle = match create_job() {
                    Ok(j) => j,
                    Err(e) => {
                        st.pending_or_running.remove(&req.key());
                        record_failure(&mut st, &req, "job_create", None, None, Some(&e), now);
                        cv.notify_all();
                        continue;
                    }
                };
                st.next_request_id = st.next_request_id.wrapping_add(1);
                if st.next_request_id == 0 {
                    st.next_request_id = 1;
                }
                let request_id = st.next_request_id;
                st.last_attempt_ms = now;
                st.spawn_times.push_back(now);
                st.running_tokens.insert(req.key(), req.token);
                st.running_jobs.insert(req.token, job_handle);
                break WorkerDispatch {
                    req,
                    request_id,
                    job_handle,
                };
            }
        };

        let outcome = run_one_helper(&dispatch.req, dispatch.request_id, dispatch.job_handle);
        {
            let mut st = match mutex.lock() {
                Ok(g) => g,
                Err(_) => {
                    unsafe {
                        CloseHandle(dispatch.job_handle as HANDLE);
                    }
                    return;
                }
            };
            let key = dispatch.req.key();
            st.running_jobs.remove(&dispatch.req.token);
            if st.running_tokens.get(&key) == Some(&dispatch.req.token) {
                st.running_tokens.remove(&key);
            }
            let cancelled = st.shutdown || st.cancelled_tokens.remove(&dispatch.req.token);
            st.pending_or_running.remove(&key);
            if cancelled {
                rate_limited_log(
                    "UIA_HELPER_CANCEL",
                    format!(
                        "hwnd=0x{:X} reason=cancelled_or_shutdown",
                        dispatch.req.hwnd_raw
                    ),
                    1000,
                );
            } else {
                apply_outcome(&mut st, &dispatch.req, outcome);
            }
            cv.notify_all();
        }
        // Each helper has its own Job handle; closing it also triggers KillOnJobClose
        // if a timed-out process could not be reaped within the bounded wait.
        unsafe {
            CloseHandle(dispatch.job_handle as HANDLE);
        }
    }
}

enum RunOutcome {
    Unique(Response),
    Negative(Response),
    Failure {
        reason: &'static str,
        exit_code: Option<u32>,
        error_code: Option<ErrorCode>,
    },
}

/// Current live taskbar/target identity snapshot, used to validate a helper
/// response before it is written to the cache.
#[derive(Clone, Copy)]
struct LiveIdentity {
    tray: Option<u64>,
    rect: Option<RectI32>,
    tray_pid: Option<u32>,
    app_is_window: bool,
    app_pid: u32,
    app_create_time: Option<u64>,
}

fn response_identity_matches(req: &PendingRequest, resp: &Response, live: &LiveIdentity) -> bool {
    let layout_ok = live.tray == Some(req.tray_raw)
        && live.rect == Some(req.tray_rect)
        && live.tray_pid == Some(resp.tray_pid)
        && resp.tray_hwnd == req.tray_raw
        && resp.tray_rect == req.tray_rect;
    let response_identity_ok = resp.app_hwnd == req.hwnd_raw
        && resp.app_pid == req.target_pid
        && resp.app_create_time == req.target_create_time;
    let app_ok = live.app_is_window
        && live.app_pid == req.target_pid
        && live.app_create_time == Some(req.target_create_time);
    layout_ok && response_identity_ok && app_ok
}

fn apply_outcome(st: &mut SchedulerState, req: &PendingRequest, outcome: RunOutcome) {
    let now = monotonic_now_ms();
    match outcome {
        RunOutcome::Unique(resp) => {
            // Healthy helper response resets failure/backoff/circuit state.
            st.failure_streak = 0;
            st.backoff_until_ms = 0;
            st.circuit_open_until_ms = 0;
            st.circuit_open_ms = 0;

            // Validate current taskbar layout and target identity before writing the cache.
            let current_tray =
                win::find_taskbar_for_rect(req.header_rect).map(|h| h as usize as u64);
            let current_rect = current_tray.and_then(|t| win::get_window_rect(t as usize as HWND));
            let current_tray_pid = current_tray.and_then(|t| {
                let pid = win::get_window_pid(t as usize as HWND);
                (pid != 0).then_some(pid)
            });
            let app_hwnd = req.hwnd_raw as usize as HWND;
            let app_pid_now = win::get_window_pid(app_hwnd);
            let app_create_time_now = if app_pid_now == 0 {
                None
            } else {
                win::get_process_creation_time(app_pid_now)
            };
            let identity_ok = response_identity_matches(
                req,
                &resp,
                &LiveIdentity {
                    tray: current_tray,
                    rect: current_rect,
                    tray_pid: current_tray_pid,
                    app_is_window: win::is_window(app_hwnd),
                    app_pid: app_pid_now,
                    app_create_time: app_create_time_now,
                },
            );
            if identity_ok {
                let inserted = cache_put_lookup_result(
                    CacheWrite {
                        hwnd: req.hwnd_raw as isize,
                        x: resp.target_x,
                        pid: req.target_pid,
                        create_time: req.target_create_time,
                        taskbar_hwnd: req.tray_raw as isize,
                        taskbar_rect: req.tray_rect,
                    },
                    req.enqueued_at_ms,
                    now,
                );
                if inserted {
                    println!(
                        "UIA_RESOLVED hwnd=0x{:X} target_x={} outcome={} via={:?} elapsed_ms={:.2}",
                        req.hwnd_raw,
                        resp.target_x,
                        resp.status.outcome_str(),
                        resp.via.as_opt_str(),
                        resp.elapsed_ms as f64
                    );
                } else {
                    rate_limited_log(
                        "UIA_HELPER_STALE",
                        format!("hwnd=0x{:X} reason=cache_newer", req.hwnd_raw),
                        1000,
                    );
                }
            } else {
                rate_limited_log(
                    "UIA_HELPER_STALE",
                    format!(
                        "hwnd=0x{:X} reason=layout_or_target_identity_changed",
                        req.hwnd_raw
                    ),
                    1000,
                );
            }
            st.last_negative.remove(&req.key());
        }
        RunOutcome::Negative(resp) => {
            st.failure_streak = 0;
            st.backoff_until_ms = 0;
            st.circuit_open_until_ms = 0;
            st.circuit_open_ms = 0;
            let key = req.key();
            st.last_negative.insert(key, now);
            if st.last_negative.len() > LAST_NEGATIVE_MAX {
                if let Some(oldest) = st
                    .last_negative
                    .iter()
                    .min_by_key(|(_, at)| **at)
                    .map(|(k, _)| *k)
                {
                    st.last_negative.remove(&oldest);
                }
            }
            println!(
                "UIA_EMPTY hwnd=0x{:X} outcome={} via={:?} elapsed_ms={:.2} err=Some(\"{}\")",
                req.hwnd_raw,
                resp.status.outcome_str(),
                resp.via.as_opt_str(),
                resp.elapsed_ms as f64,
                resp.error_code.as_str()
            );
        }
        RunOutcome::Failure {
            reason,
            exit_code,
            error_code,
        } => {
            let key = req.key();
            st.last_negative.insert(key, now);
            if st.last_negative.len() > LAST_NEGATIVE_MAX {
                if let Some(oldest) = st
                    .last_negative
                    .iter()
                    .min_by_key(|(_, at)| **at)
                    .map(|(k, _)| *k)
                {
                    st.last_negative.remove(&oldest);
                }
            }
            record_failure(st, req, reason, exit_code, error_code, None, now);
        }
    }
}

fn record_failure(
    st: &mut SchedulerState,
    req: &PendingRequest,
    reason: &'static str,
    exit_code: Option<u32>,
    error_code: Option<ErrorCode>,
    detail: Option<&str>,
    now: u64,
) {
    st.failure_streak = st.failure_streak.saturating_add(1);
    let shift = st.failure_streak.saturating_sub(1).min(16);
    let backoff = FAILURE_BACKOFF_BASE_MS
        .saturating_mul(1u64 << shift)
        .min(FAILURE_BACKOFF_MAX_MS);
    st.backoff_until_ms = now.saturating_add(backoff);
    if st.failure_streak >= CIRCUIT_OPEN_THRESHOLD {
        let open = if st.circuit_open_ms == 0 {
            CIRCUIT_OPEN_BASE_MS
        } else {
            st.circuit_open_ms
                .saturating_mul(2)
                .min(CIRCUIT_OPEN_MAX_MS)
        };
        st.circuit_open_ms = open;
        st.circuit_open_until_ms = now.saturating_add(open);
    }
    let mut message = format!(
        "hwnd=0x{:X} reason={reason} streak={} exit={:?} error_code={:?} backoff_ms={}",
        req.hwnd_raw, st.failure_streak, exit_code, error_code, backoff
    );
    if let Some(d) = detail {
        message.push_str(&format!(" detail={d}"));
    }
    rate_limited_log("UIA_HELPER_FAIL", message, 1000);
}

fn run_one_helper(req: &PendingRequest, request_id: u64, job_handle: usize) -> RunOutcome {
    if job_handle == 0 {
        return RunOutcome::Failure {
            reason: "job_unavailable",
            exit_code: None,
            error_code: None,
        };
    }
    let helper_path = match helper_executable_path() {
        Ok(p) => p,
        Err(_) => {
            return RunOutcome::Failure {
                reason: "helper_missing",
                exit_code: None,
                error_code: None,
            };
        }
    };
    if !helper_path.is_file() {
        return RunOutcome::Failure {
            reason: "helper_missing",
            exit_code: None,
            error_code: None,
        };
    }
    let request = Request::new(
        request_id,
        req.tray_raw,
        req.hwnd_raw,
        req.target_pid,
        req.target_create_time,
        DEFAULT_HELPER_DEADLINE_MS,
    );
    let raw = run_helper_process(&helper_path, job_handle, &request);
    raw.into_outcome(&request)
}

struct RawOutcome {
    timed_out: bool,
    exit_code: Option<u32>,
    response_bytes: Vec<u8>,
    spawn_error: Option<&'static str>,
    helper_pid: Option<u32>,
    termination_confirmed: bool,
}

impl RawOutcome {
    fn failure(reason: &'static str) -> Self {
        Self {
            timed_out: false,
            exit_code: None,
            response_bytes: Vec::new(),
            spawn_error: Some(reason),
            helper_pid: None,
            termination_confirmed: true,
        }
    }

    fn into_outcome(self, request: &Request) -> RunOutcome {
        if let Some(reason) = self.spawn_error {
            return RunOutcome::Failure {
                reason,
                exit_code: None,
                error_code: None,
            };
        }
        let response = if self.response_bytes.len() == RESPONSE_SIZE {
            Response::decode(&self.response_bytes).ok()
        } else {
            None
        };
        if self.timed_out {
            return RunOutcome::Failure {
                reason: if self.termination_confirmed {
                    "timeout"
                } else {
                    "timeout_unconfirmed"
                },
                exit_code: self.exit_code,
                error_code: response.map(|r| r.error_code),
            };
        }
        if self.exit_code != Some(0) {
            return RunOutcome::Failure {
                reason: "exit_nonzero",
                exit_code: self.exit_code,
                error_code: response.map(|r| r.error_code),
            };
        }
        if self.response_bytes.len() != RESPONSE_SIZE {
            return RunOutcome::Failure {
                reason: "protocol_length",
                exit_code: self.exit_code,
                error_code: None,
            };
        }
        let Some(resp) = response else {
            return RunOutcome::Failure {
                reason: "protocol_decode",
                exit_code: self.exit_code,
                error_code: None,
            };
        };
        if resp.validate_for(request).is_err() {
            return RunOutcome::Failure {
                reason: "protocol_validation",
                exit_code: self.exit_code,
                error_code: Some(resp.error_code),
            };
        }
        if let Some(expected_pid) = self.helper_pid {
            if resp.helper_pid != expected_pid {
                return RunOutcome::Failure {
                    reason: "protocol_validation",
                    exit_code: self.exit_code,
                    error_code: Some(resp.error_code),
                };
            }
        }
        match resp.status {
            Status::Unique => RunOutcome::Unique(resp),
            Status::Ambiguous | Status::Unresolved => RunOutcome::Negative(resp),
            Status::HelperError => RunOutcome::Failure {
                reason: "helper_error",
                exit_code: self.exit_code,
                error_code: Some(resp.error_code),
            },
            Status::InvalidRequest => RunOutcome::Failure {
                reason: "invalid_request",
                exit_code: self.exit_code,
                error_code: Some(resp.error_code),
            },
        }
    }
}

fn run_helper_process(helper_path: &Path, job_handle: usize, request: &Request) -> RawOutcome {
    if job_handle == 0 {
        return RawOutcome::failure("job_unavailable");
    }
    // Monotonic hard deadline starts before process creation so CreateProcess/Job setup
    // time is included in the helper's 2000ms budget.
    let hard_deadline = Instant::now() + Duration::from_millis(HELPER_HARD_TIMEOUT_MS as u64);
    let request_bytes = request.encode();
    let exe_wide = win::to_wide(&helper_path.to_string_lossy());
    let mut cmd_wide = win::to_wide(&format!("\"{}\"", helper_path.to_string_lossy()));
    let dir_wide = helper_path
        .parent()
        .map(|p| win::to_wide(&p.to_string_lossy()))
        .unwrap_or_default();
    let nul_wide = win::to_wide("NUL");

    // Safety: all pipe/NUL handles are null-checked and wrapped in `OwnedHandle`
    // (closed on drop); the attribute list buffer outlives `CreateProcessW` via
    // `AttrListGuard`; the inherited handle list contains only the three validated
    // child-side handles.
    unsafe {
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 1,
        };
        let mut stdin_read_raw: HANDLE = std::ptr::null_mut();
        let mut stdin_write_raw: HANDLE = std::ptr::null_mut();
        let mut stdout_read_raw: HANDLE = std::ptr::null_mut();
        let mut stdout_write_raw: HANDLE = std::ptr::null_mut();
        if CreatePipe(&mut stdin_read_raw, &mut stdin_write_raw, &sa, 0) == 0 {
            return RawOutcome::failure("pipe_stdin");
        }
        let stdin_read = OwnedHandle::new(stdin_read_raw);
        let stdin_write = OwnedHandle::new(stdin_write_raw);
        if CreatePipe(&mut stdout_read_raw, &mut stdout_write_raw, &sa, 0) == 0 {
            return RawOutcome::failure("pipe_stdout");
        }
        let stdout_read = OwnedHandle::new(stdout_read_raw);
        let stdout_write = OwnedHandle::new(stdout_write_raw);
        let nul_raw = CreateFileW(
            nul_wide.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            &sa,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if nul_raw.is_null() || nul_raw == INVALID_HANDLE_VALUE {
            return RawOutcome::failure("nul_handle");
        }
        let nul = OwnedHandle::new(nul_raw);
        if SetHandleInformation(stdin_write.raw(), HANDLE_FLAG_INHERIT, 0) == 0
            || SetHandleInformation(stdout_read.raw(), HANDLE_FLAG_INHERIT, 0) == 0
        {
            return RawOutcome::failure("pipe_inherit");
        }

        let mut attr_size: usize = 0;
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut attr_size);
        if attr_size == 0 {
            return RawOutcome::failure("attr_list_size");
        }
        let words = (attr_size + std::mem::size_of::<usize>() - 1) / std::mem::size_of::<usize>();
        let mut attr_buf = vec![0usize; words.max(1)];
        let attr_list = attr_buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if InitializeProcThreadAttributeList(attr_list, 1, 0, &mut attr_size) == 0 {
            return RawOutcome::failure("attr_list_init");
        }
        let _attr_guard = AttrListGuard(attr_list);
        let mut inherit_handles = [stdin_read.raw(), stdout_write.raw(), nul.raw()];
        inherit_handles.sort_by_key(|h| *h as usize);
        let attr_ok = UpdateProcThreadAttribute(
            attr_list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            inherit_handles.as_ptr() as *const c_void,
            std::mem::size_of::<[HANDLE; 3]>(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        if attr_ok == 0 {
            return RawOutcome::failure("attr_list_update");
        }

        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = stdin_read.raw();
        si.StartupInfo.hStdOutput = stdout_write.raw();
        si.StartupInfo.hStdError = nul.raw();
        si.lpAttributeList = attr_list;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let flags = CREATE_SUSPENDED
            | CREATE_NO_WINDOW
            | EXTENDED_STARTUPINFO_PRESENT
            | CREATE_UNICODE_ENVIRONMENT;
        let created = CreateProcessW(
            exe_wide.as_ptr(),
            cmd_wide.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            flags,
            std::ptr::null(),
            if dir_wide.is_empty() {
                std::ptr::null()
            } else {
                dir_wide.as_ptr()
            },
            &si.StartupInfo as *const STARTUPINFOW,
            &mut pi,
        );
        if created == 0 {
            return RawOutcome::failure("create_process");
        }
        let thread_handle = OwnedHandle::new(pi.hThread);
        let process_handle = OwnedHandle::new(pi.hProcess);
        // Child-side ends are only needed by the helper process from this point on.
        drop(stdin_read);
        drop(stdout_write);
        drop(nul);

        let job_ok = AssignProcessToJobObject(job_handle as HANDLE, process_handle.raw()) != 0;
        if !job_ok {
            TerminateProcess(process_handle.raw(), 99);
            let _ = WaitForSingleObject(process_handle.raw(), HELPER_REAP_TIMEOUT_MS);
            return RawOutcome::failure("job_assign");
        }
        if ResumeThread(thread_handle.raw()) == u32::MAX {
            TerminateProcess(process_handle.raw(), 98);
            let _ = WaitForSingleObject(process_handle.raw(), HELPER_REAP_TIMEOUT_MS);
            return RawOutcome::failure("resume_thread");
        }
        drop(thread_handle);

        let mut write_ok = true;
        let mut written_total = 0usize;
        while written_total < request_bytes.len() {
            let mut written = 0u32;
            let ok = WriteFile(
                stdin_write.raw(),
                request_bytes[written_total..].as_ptr(),
                (request_bytes.len() - written_total) as u32,
                &mut written,
                std::ptr::null_mut(),
            );
            if ok == 0 || written == 0 {
                write_ok = false;
                break;
            }
            written_total += written as usize;
        }
        drop(stdin_write);
        if !write_ok || written_total != REQUEST_SIZE {
            TerminateProcess(process_handle.raw(), 97);
            let _ = WaitForSingleObject(process_handle.raw(), HELPER_REAP_TIMEOUT_MS);
            return RawOutcome::failure("write_request");
        }

        let remaining = hard_deadline.saturating_duration_since(Instant::now());
        let wait_ms = remaining.as_millis().min(u32::MAX as u128) as u32;
        let wait = WaitForSingleObject(process_handle.raw(), wait_ms);
        let mut timed_out = false;
        let mut exit_code = None;
        let mut termination_confirmed = true;
        if wait == WAIT_OBJECT_0 {
            let mut code = 0u32;
            if GetExitCodeProcess(process_handle.raw(), &mut code) != 0 {
                exit_code = Some(code);
            }
        } else {
            timed_out = true;
            // Per-helper Job: terminating it cannot kill another concurrent request.
            let job_terminated = TerminateJobObject(job_handle as HANDLE, 0xDEAD) != 0;
            if !job_terminated {
                let _ = TerminateProcess(process_handle.raw(), 0xDEAD);
            }
            let mut reap = WaitForSingleObject(process_handle.raw(), HELPER_REAP_TIMEOUT_MS);
            if reap != WAIT_OBJECT_0 {
                let _ = TerminateProcess(process_handle.raw(), 0xDEAD);
                reap = WaitForSingleObject(process_handle.raw(), HELPER_REAP_TIMEOUT_MS);
            }
            if reap == WAIT_OBJECT_0 {
                let mut code = 0u32;
                if GetExitCodeProcess(process_handle.raw(), &mut code) != 0 {
                    exit_code = Some(code);
                }
            } else {
                termination_confirmed = false;
                exit_code = None;
            }
        }
        let response_bytes = read_pipe_bounded(stdout_read.raw(), RESPONSE_SIZE + 1);
        RawOutcome {
            timed_out,
            exit_code,
            response_bytes,
            spawn_error: None,
            helper_pid: Some(pi.dwProcessId),
            termination_confirmed,
        }
    }
}

fn read_pipe_bounded(handle: HANDLE, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(max_bytes);
    let mut buf = [0u8; RESPONSE_SIZE + 1];
    let limit = max_bytes.min(buf.len());
    // Safety: `handle` is a valid stdout read handle owned by this process; the
    // read is bounded by `limit` and the buffer size.
    unsafe {
        loop {
            let mut avail: u32 = 0;
            let peek = PeekNamedPipe(
                handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut avail,
                std::ptr::null_mut(),
            );
            if peek == 0 || avail == 0 {
                break;
            }
            let want = (limit - out.len()).min(avail as usize);
            if want == 0 {
                break;
            }
            let mut got = 0u32;
            let read = ReadFile(
                handle,
                buf.as_mut_ptr(),
                want as u32,
                &mut got,
                std::ptr::null_mut(),
            );
            if read == 0 || got == 0 {
                break;
            }
            out.extend_from_slice(&buf[..got as usize]);
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use uia_helper_protocol::{Via, PROTOCOL_VERSION};

    const TEST_PID: u32 = 1234;
    const TEST_CREATE_TIME: u64 = 0x1122_3344_5566_7788;

    fn sample_request() -> Request {
        Request::new(
            5,
            0x100,
            0x200,
            TEST_PID,
            TEST_CREATE_TIME,
            DEFAULT_HELPER_DEADLINE_MS,
        )
    }

    fn sample_response(request: &Request) -> Response {
        Response {
            request_id: request.request_id,
            status: Status::Unique,
            via: Via::AppId,
            target_x: 561,
            monitor_right: 1920,
            tray_hwnd: request.tray_hwnd,
            tray_rect: RectI32::new(0, 1032, 1920, 1080),
            app_hwnd: request.app_hwnd,
            app_pid: request.target_pid,
            tray_pid: 4321,
            helper_pid: 999,
            elapsed_ms: 100,
            candidate_count: 20,
            app_button_count: 15,
            error_code: ErrorCode::None,
            app_create_time: request.target_create_time,
            button_rect: RectI32::new(539, 1032, 583, 1080),
            monitor_rect: RectI32::new(0, 0, 1920, 1080),
        }
    }

    fn sample_pending(hwnd_raw: u64, enqueued_at_ms: u64) -> PendingRequest {
        PendingRequest {
            token: 1,
            hwnd_raw,
            target_pid: TEST_PID,
            target_create_time: TEST_CREATE_TIME,
            tray_raw: 0x100,
            tray_rect: RectI32::new(0, 1032, 1920, 1080),
            header_rect: RectI32::new(100, 100, 400, 300),
            enqueued_at_ms,
        }
    }

    fn raw(response: Option<Response>, exit_code: Option<u32>) -> RawOutcome {
        RawOutcome {
            timed_out: false,
            exit_code,
            response_bytes: response.map(|r| r.encode().to_vec()).unwrap_or_default(),
            spawn_error: None,
            helper_pid: Some(999),
            termination_confirmed: true,
        }
    }

    /// Redirects the helper path to the built test helper for integration tests.
    fn helper_path() -> &'static str {
        option_env!("CARGO_BIN_EXE_lumen-uia-helper").unwrap_or("lumen-uia-helper")
    }

    #[test]
    fn protocol_constants_match_design() {
        assert_eq!(PROTOCOL_VERSION, 2);
        assert_eq!(REQUEST_SIZE, 56);
        assert_eq!(RESPONSE_SIZE, 136);
        assert_eq!(DEFAULT_HELPER_DEADLINE_MS, 1500);
        assert!(!helper_path().is_empty());
    }

    #[test]
    fn raw_outcome_classifies_protocol_and_timeout_failures() {
        let request = sample_request();
        let resp = sample_response(&request);
        assert!(matches!(
            raw(Some(resp), Some(0)).into_outcome(&request),
            RunOutcome::Unique(_)
        ));

        let timeout = RawOutcome {
            timed_out: true,
            exit_code: Some(0xDEAD),
            response_bytes: Vec::new(),
            spawn_error: None,
            helper_pid: Some(999),
            termination_confirmed: true,
        };
        assert!(matches!(
            timeout.into_outcome(&request),
            RunOutcome::Failure {
                reason: "timeout",
                ..
            }
        ));
        let unconfirmed = RawOutcome {
            timed_out: true,
            exit_code: None,
            response_bytes: Vec::new(),
            spawn_error: None,
            helper_pid: Some(999),
            termination_confirmed: false,
        };
        assert!(matches!(
            unconfirmed.into_outcome(&request),
            RunOutcome::Failure {
                reason: "timeout_unconfirmed",
                ..
            }
        ));

        assert!(matches!(
            raw(Some(resp), Some(7)).into_outcome(&request),
            RunOutcome::Failure {
                reason: "exit_nonzero",
                ..
            }
        ));

        let short = RawOutcome {
            timed_out: false,
            exit_code: Some(0),
            response_bytes: vec![0u8; 10],
            spawn_error: None,
            helper_pid: Some(999),
            termination_confirmed: true,
        };
        assert!(matches!(
            short.into_outcome(&request),
            RunOutcome::Failure {
                reason: "protocol_length",
                ..
            }
        ));

        let bad_magic = RawOutcome {
            timed_out: false,
            exit_code: Some(0),
            response_bytes: vec![0u8; RESPONSE_SIZE],
            spawn_error: None,
            helper_pid: Some(999),
            termination_confirmed: true,
        };
        assert!(matches!(
            bad_magic.into_outcome(&request),
            RunOutcome::Failure {
                reason: "protocol_decode",
                ..
            }
        ));

        let mut wrong_request = resp;
        wrong_request.request_id += 1;
        let mismatch = RawOutcome {
            timed_out: false,
            exit_code: Some(0),
            response_bytes: wrong_request.encode().to_vec(),
            spawn_error: None,
            helper_pid: Some(999),
            termination_confirmed: true,
        };
        assert!(matches!(
            mismatch.into_outcome(&request),
            RunOutcome::Failure {
                reason: "protocol_validation",
                ..
            }
        ));

        // A response claiming a different helper PID must be rejected.
        let mut wrong_pid = resp;
        wrong_pid.helper_pid += 1;
        let pid_mismatch = RawOutcome {
            timed_out: false,
            exit_code: Some(0),
            response_bytes: wrong_pid.encode().to_vec(),
            spawn_error: None,
            helper_pid: Some(999),
            termination_confirmed: true,
        };
        assert!(matches!(
            pid_mismatch.into_outcome(&request),
            RunOutcome::Failure {
                reason: "protocol_validation",
                ..
            }
        ));

        // A response with wrong target identity must be rejected.
        let mut wrong_target_pid = resp;
        wrong_target_pid.app_pid += 1;
        let target_pid_mismatch = RawOutcome {
            timed_out: false,
            exit_code: Some(0),
            response_bytes: wrong_target_pid.encode().to_vec(),
            spawn_error: None,
            helper_pid: Some(999),
            termination_confirmed: true,
        };
        assert!(matches!(
            target_pid_mismatch.into_outcome(&request),
            RunOutcome::Failure {
                reason: "protocol_validation",
                ..
            }
        ));
        let mut wrong_create_time = resp;
        wrong_create_time.app_create_time += 1;
        let create_mismatch = RawOutcome {
            timed_out: false,
            exit_code: Some(0),
            response_bytes: wrong_create_time.encode().to_vec(),
            spawn_error: None,
            helper_pid: Some(999),
            termination_confirmed: true,
        };
        assert!(matches!(
            create_mismatch.into_outcome(&request),
            RunOutcome::Failure {
                reason: "protocol_validation",
                ..
            }
        ));

        // Invalid button geometry in a Unique response is rejected by protocol validation.
        let mut bad_rect = resp;
        bad_rect.button_rect = RectI32::new(539, 1032, 583, 1032);
        let bad_rect_outcome = RawOutcome {
            timed_out: false,
            exit_code: Some(0),
            response_bytes: bad_rect.encode().to_vec(),
            spawn_error: None,
            helper_pid: Some(999),
            termination_confirmed: true,
        };
        assert!(matches!(
            bad_rect_outcome.into_outcome(&request),
            RunOutcome::Failure {
                reason: "protocol_validation",
                ..
            }
        ));

        // Overlong stdout (137 bytes) is rejected rather than truncated.
        let mut overlong = resp.encode().to_vec();
        overlong.push(0);
        let overlong = RawOutcome {
            timed_out: false,
            exit_code: Some(0),
            response_bytes: overlong,
            spawn_error: None,
            helper_pid: Some(999),
            termination_confirmed: true,
        };
        assert!(matches!(
            overlong.into_outcome(&request),
            RunOutcome::Failure {
                reason: "protocol_length",
                ..
            }
        ));

        let spawn_fail = RawOutcome::failure("create_process");
        assert!(matches!(
            spawn_fail.into_outcome(&request),
            RunOutcome::Failure {
                reason: "create_process",
                ..
            }
        ));
    }

    #[test]
    fn failure_backoff_and_circuit_breaker_are_bounded() {
        let req = sample_pending(0x200, 1_000);
        let mut st = SchedulerState::new();
        let mut now = 10_000u64;
        for i in 1..=5u32 {
            record_failure(&mut st, &req, "timeout", None, None, None, now);
            assert_eq!(st.failure_streak, i);
            assert!(st.backoff_until_ms - now <= FAILURE_BACKOFF_MAX_MS);
            now += 10_000;
        }
        assert!(st.circuit_open_until_ms > now - 10_000);
        assert_eq!(st.circuit_open_ms, CIRCUIT_OPEN_BASE_MS);

        for _ in 0..10 {
            record_failure(&mut st, &req, "timeout", None, None, None, now);
            now += 10_000;
        }
        assert!(st.backoff_until_ms - (now - 10_000) <= FAILURE_BACKOFF_MAX_MS);
        assert!(st.circuit_open_ms <= CIRCUIT_OPEN_MAX_MS);
        assert!(st.circuit_open_ms >= CIRCUIT_OPEN_BASE_MS);

        let mut response = sample_response(&Request::new(
            1,
            0x100,
            0x200,
            TEST_PID,
            TEST_CREATE_TIME,
            DEFAULT_HELPER_DEADLINE_MS,
        ));
        response.request_id = 1;
        response.status = Status::Unresolved;
        response.via = Via::None;
        response.target_x = 0;
        response.button_rect = RectI32::default();
        response.error_code = ErrorCode::NoTaskbarButtonMatches;
        apply_outcome(&mut st, &req, RunOutcome::Negative(response));
        assert_eq!(st.failure_streak, 0);
        assert_eq!(st.backoff_until_ms, 0);
        assert_eq!(st.circuit_open_until_ms, 0);
        assert!(st.last_negative.contains_key(&req.key()));
    }

    #[test]
    fn dedup_and_negative_cooldown_predicate() {
        let mut st = SchedulerState::new();
        let key_same = TargetKey {
            hwnd_raw: 0x200,
            target_pid: TEST_PID,
            target_create_time: TEST_CREATE_TIME,
        };
        let key_new_pid = TargetKey {
            hwnd_raw: 0x200,
            target_pid: TEST_PID + 1,
            target_create_time: TEST_CREATE_TIME,
        };
        assert!(!is_duplicate_or_cooling(&st, &key_same, 1_000));
        st.pending_or_running.insert(key_same);
        assert!(is_duplicate_or_cooling(&st, &key_same, 1_000));
        // Reused HWND from a different process identity must not be merged/cooled.
        assert!(!is_duplicate_or_cooling(&st, &key_new_pid, 1_000));
        st.pending_or_running.remove(&key_same);
        st.last_negative.insert(key_same, 1_000);
        assert!(is_duplicate_or_cooling(&st, &key_same, 1_999));
        assert!(!is_duplicate_or_cooling(&st, &key_same, 2_000));
        assert!(!is_duplicate_or_cooling(&st, &key_new_pid, 1_001));
    }

    #[test]
    fn desired_workers_capped_at_two() {
        assert_eq!(desired_total_workers(0, 0), 0);
        assert_eq!(desired_total_workers(0, 1), 1);
        assert_eq!(desired_total_workers(1, 0), 1);
        assert_eq!(desired_total_workers(1, 1), 2);
        assert_eq!(desired_total_workers(0, 2), 2);
        assert_eq!(desired_total_workers(2, 1), 2);
        assert_eq!(desired_total_workers(0, 8), 2);
    }

    #[test]
    fn cancel_lookup_removes_pending_or_marks_running() {
        let mut st = SchedulerState::new();
        let req = sample_pending(0x200, 1_000);
        st.pending.push_back(req);
        st.pending_or_running.insert(req.key());
        assert!(cancel_lookup_locked(&mut st, req.key()));
        assert!(st.pending.is_empty());
        assert!(!st.pending_or_running.contains(&req.key()));

        let mut running = sample_pending(0x201, 2_000);
        running.token = 77;
        st.pending_or_running.insert(running.key());
        st.running_tokens.insert(running.key(), 77);
        assert!(cancel_lookup_locked(&mut st, running.key()));
        assert!(st.cancelled_tokens.contains(&77));
        assert!(st.pending_or_running.contains(&running.key()));
        assert!(!cancel_lookup_locked(
            &mut st,
            TargetKey {
                hwnd_raw: 0x999,
                target_pid: TEST_PID,
                target_create_time: TEST_CREATE_TIME,
            }
        ));
    }

    #[test]
    fn begin_shutdown_is_terminal_and_clears_state() {
        let mut st = SchedulerState::new();
        st.started = true;
        st.active_workers = 1;
        let mut pending = sample_pending(0x200, 1_000);
        pending.token = 21;
        st.pending.push_back(pending);
        st.pending_or_running.insert(pending.key());
        st.running_tokens.insert(
            TargetKey {
                hwnd_raw: 0x300,
                target_pid: TEST_PID,
                target_create_time: TEST_CREATE_TIME,
            },
            22,
        );
        st.running_jobs.insert(22, 0x1234);
        st.cancelled_tokens.insert(22);

        let (jobs, was_started) = st.begin_shutdown();
        assert_eq!(jobs, vec![0x1234]);
        assert!(was_started);
        assert!(
            st.shutdown,
            "shutdown must be terminal even when not started"
        );
        assert!(st.pending.is_empty());
        assert!(st.pending_or_running.is_empty());
        assert!(st.running_tokens.is_empty());
        assert!(st.running_jobs.is_empty());
        assert!(st.cancelled_tokens.is_empty());
        // Worker count is decremented by exiting workers, not by begin_shutdown.
        assert_eq!(st.active_workers, 1);
    }

    #[test]
    fn request_lookup_is_ignored_after_shutdown() {
        let (mutex, _) = scheduler();
        {
            let mut st = mutex.lock().unwrap();
            *st = SchedulerState::new();
        }
        shutdown();
        let rect = RectI32::new(0, 1032, 1920, 1080);
        request_lookup(
            0x7777,
            0x7778,
            rect,
            RectI32::new(100, 100, 400, 300),
            1234,
            TEST_CREATE_TIME,
        );
        {
            let st = mutex.lock().unwrap();
            assert!(st.shutdown);
            assert!(!st.started);
            assert_eq!(st.active_workers, 0);
            assert!(st.pending.is_empty());
        }
        if let Ok(mut st) = mutex.lock() {
            *st = SchedulerState::new();
        }
    }

    #[test]
    fn stale_queue_front_is_dropped_and_fresh_kept() {
        let mut st = SchedulerState::new();
        let stale = sample_pending(0x201, 1_000);
        let fresh = sample_pending(0x202, 11_000);
        st.pending.push_back(stale);
        st.pending.push_back(fresh);
        st.pending_or_running.insert(stale.key());
        st.pending_or_running.insert(fresh.key());
        prune_stale_pending(&mut st, 10_000 + QUEUE_MAX_AGE_MS + 1);
        assert_eq!(st.pending.len(), 1);
        assert_eq!(st.pending.front().unwrap().hwnd_raw, 0x202);
        assert!(!st.pending_or_running.contains(&stale.key()));
        assert!(st.pending_or_running.contains(&fresh.key()));
    }

    #[test]
    fn response_identity_matches_checks_tray_and_app() {
        let req = sample_pending(0x200, 1_000);
        let resp = sample_response(&sample_request());
        let good = LiveIdentity {
            tray: Some(req.tray_raw),
            rect: Some(req.tray_rect),
            tray_pid: Some(resp.tray_pid),
            app_is_window: true,
            app_pid: req.target_pid,
            app_create_time: Some(req.target_create_time),
        };
        assert!(response_identity_matches(&req, &resp, &good));
        // Tray HWND, rect, PID, app window/PID/create time mismatch must reject cache write.
        assert!(!response_identity_matches(
            &req,
            &resp,
            &LiveIdentity {
                tray: Some(0x999),
                ..good
            }
        ));
        assert!(!response_identity_matches(
            &req,
            &resp,
            &LiveIdentity {
                rect: Some(RectI32::new(0, 1000, 1920, 1048)),
                ..good
            }
        ));
        assert!(!response_identity_matches(
            &req,
            &resp,
            &LiveIdentity {
                tray_pid: Some(resp.tray_pid + 1),
                ..good
            }
        ));
        assert!(!response_identity_matches(
            &req,
            &resp,
            &LiveIdentity {
                app_pid: req.target_pid + 1,
                ..good
            }
        ));
        assert!(!response_identity_matches(
            &req,
            &resp,
            &LiveIdentity {
                app_create_time: Some(req.target_create_time + 1),
                ..good
            }
        ));
        assert!(!response_identity_matches(
            &req,
            &resp,
            &LiveIdentity {
                app_is_window: false,
                ..good
            }
        ));

        let mut resp_wrong_identity = resp;
        resp_wrong_identity.app_pid += 1;
        assert!(!response_identity_matches(
            &req,
            &resp_wrong_identity,
            &good
        ));
    }

    #[test]
    fn helper_filename_is_exact() {
        assert!(helper_file_name_ok("lumen-uia-helper.exe"));
        assert!(helper_file_name_ok("LUMEN-UIA-HELPER.EXE"));
        assert!(!helper_file_name_ok("other.exe"));
        assert!(!helper_file_name_ok("lumen-uia-helper.exe.bak"));
    }
}

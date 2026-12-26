//! P2-C-P0-2 daemon-side helper controller prototype.
//! NOT part of the product build. Emulates the daemon's non-UIA architecture:
//! hidden message window + worker thread, cache/inflight, helper process manager.
//! Never initializes COM or loads UIA runtime DLLs in this process.
#![allow(non_snake_case)]

use p2c0_2_uia_helper_spike::protocol::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, SetInformationJobObject, TerminateJobObject,
    JobObjectExtendedLimitInformation, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Pipes::PeekNamedPipe;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW, GetMessageW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsWindow, PostQuitMessage, RegisterClassW,
    TranslateMessage, MSG, WNDCLASSW, WM_CLOSE, WM_COPYDATA, WM_DESTROY, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

const DAEMON_CLASS: &str = "LumenDockHelperSpikeWnd";
const DAEMON_TITLE: &str = "LumenDockHelperSpike";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const UIA_CACHE_MAX: usize = 64;

static START: OnceLock<Instant> = OnceLock::new();
static OUT_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static CMD_TX: OnceLock<Mutex<mpsc::Sender<String>>> = OnceLock::new();

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn sanitize(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| if c.is_whitespace() || c == '|' { '_' } else { c })
        .collect();
    if out.is_empty() { "-".into() } else { out }
}

fn emit(line: &str) {
    let lock = OUT_LOCK.get_or_init(|| Mutex::new(()));
    let _g = lock.lock().unwrap();
    let t = START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0;
    println!("EVENT t_ms={t:.1} {line}");
    let _ = std::io::stdout().flush();
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Oneshot,
    Reuse,
    Persistent,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Oneshot => "oneshot",
            Mode::Reuse => "reuse",
            Mode::Persistent => "persistent",
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    None,
    Hang(u64),
    Crash,
    Invalid,
    WrongReq,
    Stale(u64),
}

impl Fault {
    fn as_str(&self) -> &'static str {
        match self {
            Fault::None => "none",
            Fault::Hang(_) => "hang",
            Fault::Crash => "crash",
            Fault::Invalid => "invalid_response",
            Fault::WrongReq => "wrong_request_id",
            Fault::Stale(_) => "stale_delayed",
        }
    }
}

#[derive(Clone, Debug)]
struct Config {
    helper_path: String,
    mode: Mode,
    timeout_ms: u64,
    idle_ms: u64,
    max_requests: u64,
    max_lifetime_ms: u64,
    max_concurrent: usize,
    max_idle: usize,
    no_cache: bool,
    cache_ttl_ms: u64,
    hang_ms: u64,
    stale_delay_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            helper_path: String::new(),
            mode: Mode::Oneshot,
            timeout_ms: 800,
            idle_ms: 0,
            max_requests: 1,
            max_lifetime_ms: 0,
            max_concurrent: 2,
            max_idle: 2,
            no_cache: false,
            cache_ttl_ms: 60_000,
            hang_ms: 5_000,
            stale_delay_ms: 2_000,
        }
    }
}

fn parse_args() -> Config {
    let mut c = Config::default();
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--helper" => {
                i += 1;
                c.helper_path = args.get(i).cloned().unwrap_or_default();
            }
            "--mode" => {
                i += 1;
                c.mode = match args.get(i).map(|s| s.as_str()) {
                    Some("reuse") => Mode::Reuse,
                    Some("persistent") => Mode::Persistent,
                    _ => Mode::Oneshot,
                };
            }
            "--timeout-ms" => {
                i += 1;
                c.timeout_ms = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(800);
            }
            "--idle-ms" => {
                i += 1;
                c.idle_ms = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            "--max-requests" => {
                i += 1;
                c.max_requests = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(1);
            }
            "--max-lifetime-ms" => {
                i += 1;
                c.max_lifetime_ms = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            "--max-concurrent" => {
                i += 1;
                c.max_concurrent = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(2).max(1);
            }
            "--max-idle" => {
                i += 1;
                c.max_idle = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(2);
            }
            "--no-cache" => c.no_cache = true,
            "--cache-ttl-ms" => {
                i += 1;
                c.cache_ttl_ms = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(60_000);
            }
            "--hang-ms" => {
                i += 1;
                c.hang_ms = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(5_000);
            }
            "--stale-delay-ms" => {
                i += 1;
                c.stale_delay_ms = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(2_000);
            }
            _ => {}
        }
        i += 1;
    }
    c
}

#[derive(Clone, Copy, Debug)]
struct CacheEntry {
    x: i32,
    pid: u32,
    taskbar_hwnd: isize,
    taskbar_rect: Rect,
    at_ms: u64,
    request_id: u64,
}

struct Cache {
    entries: HashMap<isize, CacheEntry>,
    ttl_ms: u64,
    disabled: bool,
}

impl Cache {
    fn new(ttl_ms: u64, disabled: bool) -> Self {
        Self {
            entries: HashMap::new(),
            ttl_ms,
            disabled,
        }
    }
    fn get(&mut self, hwnd: isize, pid: u32, tb_hwnd: isize, tb_rect: Rect, now: u64) -> Option<CacheEntry> {
        if self.disabled {
            return None;
        }
        let e = *self.entries.get(&hwnd)?;
        if e.pid == pid
            && e.taskbar_hwnd == tb_hwnd
            && e.taskbar_rect == tb_rect
            && now.saturating_sub(e.at_ms) <= self.ttl_ms
        {
            Some(e)
        } else {
            self.entries.remove(&hwnd);
            None
        }
    }
    fn put(&mut self, hwnd: isize, entry: CacheEntry) {
        if self.disabled {
            return;
        }
        if !self.entries.contains_key(&hwnd) && self.entries.len() >= UIA_CACHE_MAX {
            if let Some(oldest) = self.entries.iter().min_by_key(|(_, e)| e.at_ms).map(|(k, _)| *k) {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(hwnd, entry);
    }
}

fn read_window_title(hwnd: HWND) -> String {
    let mut buf = vec![0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn read_process_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn window_identity(hwnd_raw: u64, pid: u32) -> Result<(String, String), String> {
    if hwnd_raw == 0 {
        return Err("target_hwnd_zero".into());
    }
    let hwnd = hwnd_raw as HWND;
    if unsafe { IsWindow(hwnd) } == 0 {
        return Err("target_hwnd_destroyed".into());
    }
    let mut live_pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut live_pid); }
    if live_pid != pid {
        return Err(format!("target_pid_mismatch live={live_pid} req={pid}"));
    }
    let title = read_window_title(hwnd);
    let exe = read_process_path(pid).ok_or("process_path_unavailable")?;
    Ok((title, exe))
}

fn taskbar_layout() -> Option<(isize, Rect)> {
    unsafe {
        let cls = wide("Shell_TrayWnd");
        let h = FindWindowW(cls.as_ptr(), std::ptr::null());
        if h.is_null() {
            return None;
        }
        let mut rc: RECT = std::mem::zeroed();
        if GetWindowRect(h, &mut rc) == 0 {
            return None;
        }
        Some((
            h as isize,
            Rect { left: rc.left, top: rc.top, right: rc.right, bottom: rc.bottom },
        ))
    }
}

struct HelperProc {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    pid: u32,
    spawn_ms: f64,
    requests_done: u32,
}

struct PoolState {
    idle: Vec<HelperProc>,
    live: usize,
    spawned_total: usize,
    exited_total: usize,
    killed_total: usize,
    max_live_seen: usize,
    next_fault: Fault,
    shutdown: bool,
}

struct Pool {
    cfg: Config,
    state: Mutex<PoolState>,
    cv: Condvar,
    job: usize,
}

impl Pool {
    fn new(cfg: Config) -> Arc<Self> {
        let job = create_job();
        Arc::new(Self {
            cfg,
            state: Mutex::new(PoolState {
                idle: Vec::new(),
                live: 0,
                spawned_total: 0,
                exited_total: 0,
                killed_total: 0,
                max_live_seen: 0,
                next_fault: Fault::None,
                shutdown: false,
            }),
            cv: Condvar::new(),
            job,
        })
    }

    fn spawn_helper(&self, fault: Fault) -> Result<HelperProc, String> {
        if self.cfg.helper_path.is_empty() {
            return Err("missing --helper path".into());
        }
        let mut cmd = Command::new(&self.cfg.helper_path);
        cmd.arg("--idle-ms").arg(self.cfg.idle_ms.to_string());
        cmd.arg("--max-requests").arg(self.cfg.max_requests.to_string());
        if self.cfg.max_lifetime_ms > 0 {
            cmd.arg("--max-lifetime-ms").arg(self.cfg.max_lifetime_ms.to_string());
        }
        match &fault {
            Fault::Hang(ms) => {
                cmd.arg("--test-hang-ms").arg(ms.to_string());
            }
            Fault::Crash => {
                cmd.arg("--test-crash-after-read");
            }
            Fault::Invalid => {
                cmd.arg("--test-invalid-response");
            }
            Fault::WrongReq => {
                cmd.arg("--test-wrong-request-id");
            }
            Fault::Stale(ms) => {
                cmd.arg("--test-delay-ms").arg(ms.to_string());
            }
            Fault::None => {}
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let t0 = Instant::now();
        let mut child = cmd.spawn().map_err(|e| format!("spawn: {e}"))?;
        let spawn_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let pid = child.id();
        if self.job != 0 {
            let ok = unsafe {
                AssignProcessToJobObject(self.job as HANDLE, child.as_raw_handle() as HANDLE)
            };
            if ok == 0 {
                emit(&format!("JOB_ASSIGN_FAILED pid={pid} err={}", unsafe { GetLastError() }));
            }
        }
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        Ok(HelperProc {
            child,
            stdin,
            stdout,
            pid,
            spawn_ms,
            requests_done: 0,
        })
    }

    fn acquire(&self, deadline: Instant) -> Result<(HelperProc, bool), String> {
        let mut st = self.state.lock().unwrap();
        loop {
            if st.shutdown {
                return Err("shutdown".into());
            }
            while let Some(mut h) = st.idle.pop() {
                match h.child.try_wait() {
                    Ok(Some(status)) => {
                        st.live = st.live.saturating_sub(1);
                        st.exited_total += 1;
                        emit(&format!(
                            "HELPER_EXIT pid={} exit_code={:?} reason=idle_timeout",
                            h.pid,
                            status.code()
                        ));
                    }
                    Ok(None) => {
                        return Ok((h, false));
                    }
                    Err(_) => {
                        st.live = st.live.saturating_sub(1);
                    }
                }
            }
            if st.live < self.cfg.max_concurrent {
                st.live += 1;
                if st.live > st.max_live_seen {
                    st.max_live_seen = st.live;
                }
                let fault = std::mem::replace(&mut st.next_fault, Fault::None);
                drop(st);
                let res = self.spawn_helper(fault);
                let mut st = self.state.lock().unwrap();
                match res {
                    Ok(h) => {
                        st.spawned_total += 1;
                        emit(&format!(
                            "HELPER_SPAWN pid={} spawn_ms={:.3} live={} spawned_total={} mode={} fault={}",
                            h.pid,
                            h.spawn_ms,
                            st.live,
                            st.spawned_total,
                            self.cfg.mode.as_str(),
                            fault.as_str()
                        ));
                        return Ok((h, true));
                    }
                    Err(e) => {
                        st.live = st.live.saturating_sub(1);
                        self.cv.notify_all();
                        return Err(format!("spawn_failed: {e}"));
                    }
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return Err("timeout_waiting_slot".into());
            }
            let wait = deadline.saturating_duration_since(now).min(Duration::from_millis(25));
            let (new_st, _) = self.cv.wait_timeout(st, wait).unwrap();
            st = new_st;
        }
    }

    fn release(&self, mut h: HelperProc, keep: bool, reason: &str) {
        // Fast path: return a healthy helper to the idle pool.
        if keep && !matches!(self.cfg.mode, Mode::Oneshot) {
            let mut st = self.state.lock().unwrap();
            if !st.shutdown {
                match h.child.try_wait() {
                    Ok(None) => {
                        if st.idle.len() < self.cfg.max_idle {
                            st.idle.push(h);
                            self.cv.notify_one();
                            return;
                        }
                    }
                    Ok(Some(status)) => {
                        st.live = st.live.saturating_sub(1);
                        st.exited_total += 1;
                        emit(&format!(
                            "HELPER_EXIT pid={} exit_code={:?} reason=helper_self_exit",
                            h.pid,
                            status.code()
                        ));
                        self.cv.notify_all();
                        return;
                    }
                    Err(_) => {}
                }
            }
        }

        // Terminate path. For a one-shot helper, give it a brief grace period to self-exit.
        if matches!(self.cfg.mode, Mode::Oneshot) && keep {
            let deadline = Instant::now() + Duration::from_millis(250);
            loop {
                match h.child.try_wait() {
                    Ok(Some(status)) => {
                        let mut st = self.state.lock().unwrap();
                        st.live = st.live.saturating_sub(1);
                        st.exited_total += 1;
                        emit(&format!(
                            "HELPER_EXIT pid={} exit_code={:?} reason=normal_exit",
                            h.pid,
                            status.code()
                        ));
                        self.cv.notify_all();
                        return;
                    }
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            break;
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        }

        let was_running = matches!(h.child.try_wait(), Ok(None));
        let mut killed = false;
        if was_running {
            let _ = h.child.kill();
            killed = true;
        }
        let status = h.child.wait().ok();
        let mut st = self.state.lock().unwrap();
        st.live = st.live.saturating_sub(1);
        if killed {
            st.killed_total += 1;
            emit(&format!(
                "HELPER_EXIT pid={} exit_code={:?} reason=killed({})",
                h.pid,
                status.and_then(|s| s.code()),
                reason
            ));
        } else {
            st.exited_total += 1;
            emit(&format!(
                "HELPER_EXIT pid={} exit_code={:?} reason=exit({})",
                h.pid,
                status.and_then(|s| s.code()),
                reason
            ));
        }
        self.cv.notify_all();
    }

    fn reap_idle(&self) {
        let mut st = self.state.lock().unwrap();
        let mut keep = Vec::new();
        let mut exited = Vec::new();
        let mut live_dec = 0usize;
        let mut exited_inc = 0usize;
        for mut h in st.idle.drain(..) {
            match h.child.try_wait() {
                Ok(Some(status)) => {
                    live_dec += 1;
                    exited_inc += 1;
                    exited.push((h.pid, status.code()));
                }
                Ok(None) => keep.push(h),
                Err(_) => {
                    live_dec += 1;
                }
            }
        }
        st.idle = keep;
        st.live = st.live.saturating_sub(live_dec);
        st.exited_total += exited_inc;
        if !exited.is_empty() {
            self.cv.notify_all();
        }
        drop(st);
        for (pid, code) in exited {
            emit(&format!(
                "HELPER_EXIT pid={} exit_code={:?} reason=idle_timeout",
                pid, code
            ));
        }
    }

    fn set_fault(&self, f: Fault) {
        let mut st = self.state.lock().unwrap();
        st.next_fault = f;
        drop(st);
        emit(&format!("FAULT_SET fault={}", self.cfg.mode.as_str()));
    }

    fn stats(&self) -> String {
        let st = self.state.lock().unwrap();
        format!(
            "idle={} live={} spawned_total={} exited_total={} killed_total={} max_live_seen={} mode={}",
            st.idle.len(),
            st.live,
            st.spawned_total,
            st.exited_total,
            st.killed_total,
            st.max_live_seen,
            self.cfg.mode.as_str()
        )
    }

    fn shutdown(&self) {
        let mut st = self.state.lock().unwrap();
        st.shutdown = true;
        let idle = std::mem::take(&mut st.idle);
        drop(st);
        for mut h in idle {
            if matches!(h.child.try_wait(), Ok(None)) {
                let _ = h.child.kill();
            }
            let _ = h.child.wait();
        }
        if self.job != 0 {
            unsafe {
                TerminateJobObject(self.job as HANDLE, 1);
            }
        }
        emit(&format!("POOL_SHUTDOWN {}", self.stats()));
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        if self.job != 0 {
            unsafe {
                CloseHandle(self.job as HANDLE);
            }
        }
    }
}

fn create_job() -> usize {
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            emit(&format!("JOB_CREATE_FAILED err={}", GetLastError()));
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 {
            emit(&format!("JOB_SETINFO_FAILED err={}", GetLastError()));
        }
        job as usize
    }
}

enum FrameRead {
    Ok(Response),
    Timeout,
    Closed(Option<i32>, &'static str),
    Invalid(String),
}

fn read_exact_pipe(
    stdout: &mut ChildStdout,
    child: &mut Child,
    buf: &mut [u8],
    deadline: Instant,
) -> Result<(), FrameRead> {
    let handle = stdout.as_raw_handle() as HANDLE;
    let mut got = 0usize;
    while got < buf.len() {
        let mut avail: u32 = 0;
        let ok = unsafe {
            PeekNamedPipe(
                handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut avail,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            match child.try_wait() {
                Ok(Some(status)) => return Err(FrameRead::Closed(status.code(), "pipe_closed")),
                _ => return Err(FrameRead::Closed(None, "pipe_closed")),
            }
        }
        if avail > 0 {
            let want = (buf.len() - got).min(avail as usize);
            match stdout.read(&mut buf[got..got + want]) {
                Ok(0) => {
                    let code = child.try_wait().ok().flatten().and_then(|s| s.code());
                    return Err(FrameRead::Closed(code, "eof"));
                }
                Ok(n) => {
                    got += n;
                    continue;
                }
                Err(_) => {
                    let code = child.try_wait().ok().flatten().and_then(|s| s.code());
                    return Err(FrameRead::Closed(code, "read_error"));
                }
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => return Err(FrameRead::Closed(status.code(), "exited_no_data")),
            Err(_) => {}
            Ok(None) => {}
        }
        if Instant::now() >= deadline {
            return Err(FrameRead::Timeout);
        }
        thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

fn read_response_frame(h: &mut HelperProc, deadline: Instant) -> FrameRead {
    let mut header = [0u8; HEADER_SIZE];
    if let Err(e) = read_exact_pipe(&mut h.stdout, &mut h.child, &mut header, deadline) {
        return e;
    }
    let fh = match decode_header(&header) {
        Ok(fh) => fh,
        Err(e) => return FrameRead::Invalid(format!("bad_header:{e}")),
    };
    if fh.msg_type != MSG_RESPONSE {
        return FrameRead::Invalid(format!("msg_type:{}", fh.msg_type));
    }
    if fh.payload_len > MAX_RESPONSE_PAYLOAD {
        return FrameRead::Invalid(format!("payload_too_large:{}", fh.payload_len));
    }
    let mut payload = vec![0u8; fh.payload_len];
    if let Err(e) = read_exact_pipe(&mut h.stdout, &mut h.child, &mut payload, deadline) {
        return e;
    }
    match decode_response(&payload) {
        Ok(r) => FrameRead::Ok(r),
        Err(e) => FrameRead::Invalid(format!("decode:{e}")),
    }
}

struct Completion {
    key: (isize, u32),
    req_id: u64,
    hwnd_raw: u64,
    pid: u32,
    status: Status,
    via: Via,
    target_x: i32,
    rect: Rect,
    resp_hwnd: u64,
    resp_pid: u32,
    helper_pid: u32,
    new_helper: bool,
    spawn_ms: f64,
    roundtrip_ms: f64,
    total_ms: f64,
    uia_init_us: u32,
    query_us: u32,
    helper_total_us: u32,
    startup_us: u32,
    helper_handles: u32,
    helper_threads: u32,
    helper_private: u64,
    helper_ws: u64,
    helper_modules: u32,
    uia_auto: String,
    uia_mgr: String,
    target_name: String,
    target_aid: String,
    error: String,
    cacheable: bool,
    fault: String,
}

fn validate_unique(
    req: &Request,
    resp: &Response,
) -> Result<(), String> {
    if resp.status != Some(Status::Unique) {
        return Ok(());
    }
    let r = resp.rect;
    if r.right <= r.left || r.bottom <= r.top {
        return Err("empty_or_inverted_rect".into());
    }
    if r.width() > 4096 || r.height() > 4096 {
        return Err("oversized_rect".into());
    }
    if resp.target_x != r.center_x() {
        return Err("target_x_not_center".into());
    }
    if resp.target_hwnd != req.target_hwnd || resp.target_pid != req.target_pid {
        return Err("target_identity_mismatch".into());
    }
    // The target window must still exist with the same pid/title/exe as at request time.
    let (title, exe) = window_identity(req.target_hwnd, req.target_pid)?;
    if title != req.title || exe != req.exe_path {
        return Err("window_identity_changed".into());
    }
    Ok(())
}

fn run_task(
    pool: Arc<Pool>,
    req: Request,
    timeout_ms: u64,
    fault_label: &'static str,
    done_tx: mpsc::Sender<Completion>,
) {
    let t_start = Instant::now();
    let deadline = t_start + Duration::from_millis(timeout_ms);
    let key = (req.target_hwnd as isize, req.target_pid);

    let (mut h, new_helper) = match pool.acquire(deadline) {
        Ok(v) => v,
        Err(e) => {
            let status = if e.contains("timeout_waiting_slot") { Status::Timeout } else { Status::Error };
            emit(&format!(
                "TASK_ERROR req={} hwnd=0x{:X} error={}",
                req.request_id,
                req.target_hwnd,
                sanitize(&e)
            ));
            let _ = done_tx.send(Completion {
                key,
                req_id: req.request_id,
                hwnd_raw: req.target_hwnd,
                pid: req.target_pid,
                status,
                via: Via::None,
                target_x: 0,
                rect: Rect::default(),
                resp_hwnd: 0,
                resp_pid: 0,
                helper_pid: 0,
                new_helper: false,
                spawn_ms: 0.0,
                roundtrip_ms: 0.0,
                total_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                uia_init_us: 0,
                query_us: 0,
                helper_total_us: 0,
                startup_us: 0,
                helper_handles: 0,
                helper_threads: 0,
                helper_private: 0,
                helper_ws: 0,
                helper_modules: 0,
                uia_auto: String::new(),
                uia_mgr: String::new(),
                target_name: String::new(),
                target_aid: String::new(),
                error: e,
                cacheable: false,
                fault: fault_label.to_string(),
            });
            return;
        }
    };
    let helper_pid = h.pid;
    let spawn_ms = if new_helper { h.spawn_ms } else { 0.0 };

    let frame = match encode_request(&req) {
        Ok(f) => f,
        Err(e) => {
            pool.release(h, false, "encode_error");
            let _ = done_tx.send(Completion {
                key,
                req_id: req.request_id,
                hwnd_raw: req.target_hwnd,
                pid: req.target_pid,
                status: Status::Error,
                via: Via::None,
                target_x: 0,
                rect: Rect::default(),
                resp_hwnd: 0,
                resp_pid: 0,
                helper_pid,
                new_helper,
                spawn_ms,
                roundtrip_ms: 0.0,
                total_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                uia_init_us: 0,
                query_us: 0,
                helper_total_us: 0,
                startup_us: 0,
                helper_handles: 0,
                helper_threads: 0,
                helper_private: 0,
                helper_ws: 0,
                helper_modules: 0,
                uia_auto: String::new(),
                uia_mgr: String::new(),
                target_name: String::new(),
                target_aid: String::new(),
                error: format!("encode_request:{e}"),
                cacheable: false,
                fault: fault_label.to_string(),
            });
            return;
        }
    };
    let t_round = Instant::now();
    if let Err(e) = h.stdin.write_all(&frame).and_then(|_| h.stdin.flush()) {
        let code = h.child.try_wait().ok().flatten().and_then(|s| s.code());
        emit(&format!(
            "HELPER_ABNORMAL req={} helper_pid={} exit_code={:?} stage=write error={}",
            req.request_id,
            helper_pid,
            code,
            sanitize(&e.to_string())
        ));
        pool.release(h, false, "write_failed");
        let _ = done_tx.send(Completion {
            key,
            req_id: req.request_id,
            hwnd_raw: req.target_hwnd,
            pid: req.target_pid,
            status: Status::Error,
            via: Via::None,
            target_x: 0,
            rect: Rect::default(),
            resp_hwnd: 0,
            resp_pid: 0,
            helper_pid,
            new_helper,
            spawn_ms,
            roundtrip_ms: t_round.elapsed().as_secs_f64() * 1000.0,
            total_ms: t_start.elapsed().as_secs_f64() * 1000.0,
            uia_init_us: 0,
            query_us: 0,
            helper_total_us: 0,
            startup_us: 0,
            helper_handles: 0,
            helper_threads: 0,
            helper_private: 0,
            helper_ws: 0,
            helper_modules: 0,
            uia_auto: String::new(),
            uia_mgr: String::new(),
            target_name: String::new(),
            target_aid: String::new(),
            error: format!("write_failed:{e}"),
            cacheable: false,
            fault: fault_label.to_string(),
        });
        return;
    }

    let read_res = read_response_frame(&mut h, deadline);
    let roundtrip_ms = t_round.elapsed().as_secs_f64() * 1000.0;

    match read_res {
        FrameRead::Ok(resp) => {
            // Strict request/identity binding: never apply a response for another request/window.
            if resp.request_id != req.request_id {
                emit(&format!(
                    "HELPER_INVALID req={} helper_pid={} reason=stale_or_mismatched_request_id resp_req={}",
                    req.request_id, helper_pid, resp.request_id
                ));
                if matches!(h.child.try_wait(), Ok(None)) {
                    let _ = h.child.kill();
                }
                pool.release(h, false, "mismatched_request_id");
                let _ = done_tx.send(Completion {
                    key,
                    req_id: req.request_id,
                    hwnd_raw: req.target_hwnd,
                    pid: req.target_pid,
                    status: Status::Error,
                    via: Via::None,
                    target_x: 0,
                    rect: Rect::default(),
                    resp_hwnd: resp.target_hwnd,
                    resp_pid: resp.target_pid,
                    helper_pid,
                    new_helper,
                    spawn_ms,
                    roundtrip_ms,
                    total_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                    uia_init_us: resp.uia_init_us,
                    query_us: resp.query_us,
                    helper_total_us: resp.total_us,
                    startup_us: resp.startup_to_request_us,
                    helper_handles: resp.self_handles,
                    helper_threads: resp.self_threads,
                    helper_private: resp.self_private_bytes,
                    helper_ws: resp.self_working_set,
                    helper_modules: resp.module_count,
                    uia_auto: resp.uia_automation_path,
                    uia_mgr: resp.uia_manager_path,
                    target_name: resp.target_name,
                    target_aid: resp.target_aid,
                    error: "stale_or_mismatched_request_id".into(),
                    cacheable: false,
                    fault: fault_label.to_string(),
                });
                return;
            }
            let status = resp.status.unwrap_or(Status::Error);
            if let Err(e) = validate_unique(&req, &resp) {
                emit(&format!(
                    "HELPER_INVALID req={} helper_pid={} reason={}",
                    req.request_id,
                    helper_pid,
                    sanitize(&e)
                ));
                if matches!(h.child.try_wait(), Ok(None)) {
                    let _ = h.child.kill();
                }
                pool.release(h, false, "invalid_unique_payload");
                let _ = done_tx.send(Completion {
                    key,
                    req_id: req.request_id,
                    hwnd_raw: req.target_hwnd,
                    pid: req.target_pid,
                    status: Status::Error,
                    via: Via::None,
                    target_x: 0,
                    rect: Rect::default(),
                    resp_hwnd: resp.target_hwnd,
                    resp_pid: resp.target_pid,
                    helper_pid,
                    new_helper,
                    spawn_ms,
                    roundtrip_ms,
                    total_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                    uia_init_us: resp.uia_init_us,
                    query_us: resp.query_us,
                    helper_total_us: resp.total_us,
                    startup_us: resp.startup_to_request_us,
                    helper_handles: resp.self_handles,
                    helper_threads: resp.self_threads,
                    helper_private: resp.self_private_bytes,
                    helper_ws: resp.self_working_set,
                    helper_modules: resp.module_count,
                    uia_auto: resp.uia_automation_path,
                    uia_mgr: resp.uia_manager_path,
                    target_name: resp.target_name,
                    target_aid: resp.target_aid,
                    error: format!("invalid_response:{e}"),
                    cacheable: false,
                    fault: fault_label.to_string(),
                });
                return;
            }

            emit(&format!(
                "HELPER_RESPONSE req={} helper_pid={} status={} via={} target_x={} rect={},{},{},{} uia_init_us={} query_us={} helper_total_us={} startup_us={} helper_handles={} helper_threads={} helper_private={} helper_ws={} helper_pws={} helper_modules={} new_helper={} spawn_ms={:.3} roundtrip_ms={:.3} uia_auto={} uia_mgr={}",
                req.request_id,
                helper_pid,
                status.as_str(),
                resp.via.as_str(),
                resp.target_x,
                resp.rect.left, resp.rect.top, resp.rect.right, resp.rect.bottom,
                resp.uia_init_us,
                resp.query_us,
                resp.total_us,
                resp.startup_to_request_us,
                resp.self_handles,
                resp.self_threads,
                resp.self_private_bytes,
                resp.self_working_set,
                resp.self_private_ws_bytes,
                resp.module_count,
                new_helper,
                spawn_ms,
                roundtrip_ms,
                sanitize(&resp.uia_automation_path),
                sanitize(&resp.uia_manager_path),
            ));

            let cacheable = status == Status::Unique;
            let error = resp.error.clone();
            let target_x = if status == Status::Unique { resp.target_x } else { 0 };
            let rect = if status == Status::Unique { resp.rect } else { Rect::default() };
            let via = resp.via;
            let resp_hwnd = resp.target_hwnd;
            let resp_pid = resp.target_pid;
            let target_name = resp.target_name.clone();
            let target_aid = resp.target_aid.clone();
            let uia_init_us = resp.uia_init_us;
            let query_us = resp.query_us;
            let helper_total_us = resp.total_us;
            let startup_us = resp.startup_to_request_us;
            let helper_handles = resp.self_handles;
            let helper_threads = resp.self_threads;
            let helper_private = resp.self_private_bytes;
            let helper_ws = resp.self_working_set;
            let helper_modules = resp.module_count;
            let uia_auto = resp.uia_automation_path;
            let uia_mgr = resp.uia_manager_path;

            // Healthy structured response: reuse helper if configured, otherwise exit/kill it.
            pool.release(h, true, "after_response");
            let _ = done_tx.send(Completion {
                key,
                req_id: req.request_id,
                hwnd_raw: req.target_hwnd,
                pid: req.target_pid,
                status,
                via,
                target_x,
                rect,
                resp_hwnd,
                resp_pid,
                helper_pid,
                new_helper,
                spawn_ms,
                roundtrip_ms,
                total_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                uia_init_us,
                query_us,
                helper_total_us,
                startup_us,
                helper_handles,
                helper_threads,
                helper_private,
                helper_ws,
                helper_modules,
                uia_auto,
                uia_mgr,
                target_name,
                target_aid,
                error,
                cacheable,
                fault: fault_label.to_string(),
            });
        }
        FrameRead::Timeout => {
            let tk = Instant::now();
            let _ = h.child.kill();
            let status = h.child.wait().ok();
            let kill_ms = tk.elapsed().as_secs_f64() * 1000.0;
            emit(&format!(
                "HELPER_TIMEOUT req={} helper_pid={} timeout_ms={} killed=true kill_ms={:.3} exit_code={:?}",
                req.request_id,
                helper_pid,
                timeout_ms,
                kill_ms,
                status.and_then(|s| s.code())
            ));
            pool.release(h, false, "timeout");
            let _ = done_tx.send(Completion {
                key,
                req_id: req.request_id,
                hwnd_raw: req.target_hwnd,
                pid: req.target_pid,
                status: Status::Timeout,
                via: Via::None,
                target_x: 0,
                rect: Rect::default(),
                resp_hwnd: 0,
                resp_pid: 0,
                helper_pid,
                new_helper,
                spawn_ms,
                roundtrip_ms,
                total_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                uia_init_us: 0,
                query_us: 0,
                helper_total_us: 0,
                startup_us: 0,
                helper_handles: 0,
                helper_threads: 0,
                helper_private: 0,
                helper_ws: 0,
                helper_modules: 0,
                uia_auto: String::new(),
                uia_mgr: String::new(),
                target_name: String::new(),
                target_aid: String::new(),
                error: format!("helper_timeout_{timeout_ms}ms"),
                cacheable: false,
                fault: fault_label.to_string(),
            });
        }
        FrameRead::Closed(code, stage) => {
            emit(&format!(
                "HELPER_ABNORMAL req={} helper_pid={} exit_code={:?} stage={}",
                req.request_id, helper_pid, code, stage
            ));
            pool.release(h, false, "abnormal_exit");
            let _ = done_tx.send(Completion {
                key,
                req_id: req.request_id,
                hwnd_raw: req.target_hwnd,
                pid: req.target_pid,
                status: Status::Error,
                via: Via::None,
                target_x: 0,
                rect: Rect::default(),
                resp_hwnd: 0,
                resp_pid: 0,
                helper_pid,
                new_helper,
                spawn_ms,
                roundtrip_ms,
                total_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                uia_init_us: 0,
                query_us: 0,
                helper_total_us: 0,
                startup_us: 0,
                helper_handles: 0,
                helper_threads: 0,
                helper_private: 0,
                helper_ws: 0,
                helper_modules: 0,
                uia_auto: String::new(),
                uia_mgr: String::new(),
                target_name: String::new(),
                target_aid: String::new(),
                error: format!("helper_exited code={code:?} stage={stage}"),
                cacheable: false,
                fault: fault_label.to_string(),
            });
        }
        FrameRead::Invalid(reason) => {
            emit(&format!(
                "HELPER_INVALID req={} helper_pid={} reason={}",
                req.request_id,
                helper_pid,
                sanitize(&reason)
            ));
            if matches!(h.child.try_wait(), Ok(None)) {
                let _ = h.child.kill();
            }
            pool.release(h, false, "invalid_response");
            let _ = done_tx.send(Completion {
                key,
                req_id: req.request_id,
                hwnd_raw: req.target_hwnd,
                pid: req.target_pid,
                status: Status::Error,
                via: Via::None,
                target_x: 0,
                rect: Rect::default(),
                resp_hwnd: 0,
                resp_pid: 0,
                helper_pid,
                new_helper,
                spawn_ms,
                roundtrip_ms,
                total_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                uia_init_us: 0,
                query_us: 0,
                helper_total_us: 0,
                startup_us: 0,
                helper_handles: 0,
                helper_threads: 0,
                helper_private: 0,
                helper_ws: 0,
                helper_modules: 0,
                uia_auto: String::new(),
                uia_mgr: String::new(),
                target_name: String::new(),
                target_aid: String::new(),
                error: format!("invalid_response:{reason}"),
                cacheable: false,
                fault: fault_label.to_string(),
            });
        }
    }
}

fn handle_query(
    cmd: &str,
    pool: &Arc<Pool>,
    cache: &mut Cache,
    inflight: &mut HashMap<(isize, u32), Vec<u64>>,
    done_tx: &mpsc::Sender<Completion>,
) {
    let parts: Vec<&str> = cmd.split_whitespace().collect();
    if parts.len() < 4 {
        emit("QUERY_PARSE_ERROR");
        return;
    }
    let req_id: u64 = parts[1].parse().unwrap_or(0);
    let hwnd_raw: u64 = if let Some(h) = parts[2].strip_prefix("0x").or_else(|| parts[2].strip_prefix("0X")) {
        u64::from_str_radix(h, 16).unwrap_or(0)
    } else {
        parts[2].parse().unwrap_or(0)
    };
    let pid: u32 = parts[3].parse().unwrap_or(0);
    emit(&format!("QUERY_RECV req={req_id} hwnd=0x{hwnd_raw:X} pid={pid}"));

    let (title, exe) = match window_identity(hwnd_raw, pid) {
        Ok(v) => v,
        Err(e) => {
            emit(&format!(
                "RESULT req={req_id} hwnd=0x{hwnd_raw:X} pid={pid} status=Error via=none target_x=0 rect=0,0,0,0 req_hwnd=0 req_pid=0 helper_pid=0 deduped=false cached=false new_helper=false spawn_ms=0.000 roundtrip_ms=0.000 total_ms=0.000 uia_init_us=0 query_us=0 helper_total_us=0 startup_us=0 helper_handles=0 helper_threads=0 helper_private=0 helper_ws=0 helper_modules=0 error={}",
                sanitize(&e)
            ));
            return;
        }
    };

    let key = (hwnd_raw as isize, pid);
    if !cache.disabled {
        if let Some((tb_hwnd, tb_rect)) = taskbar_layout() {
            let now = now_ms();
            if let Some(e) = cache.get(hwnd_raw as isize, pid, tb_hwnd, tb_rect, now) {
                emit(&format!(
                    "CACHE_HIT req={req_id} hwnd=0x{hwnd_raw:X} target_x={} cached_from_req={}",
                    e.x, e.request_id
                ));
                emit(&format!(
                    "RESULT req={req_id} hwnd=0x{hwnd_raw:X} pid={pid} status=Unique via=cache target_x={} rect=0,0,0,0 req_hwnd={hwnd_raw} req_pid={pid} helper_pid=0 deduped=false cached=true new_helper=false spawn_ms=0.000 roundtrip_ms=0.000 total_ms=0.000 uia_init_us=0 query_us=0 helper_total_us=0 startup_us=0 helper_handles=0 helper_threads=0 helper_private=0 helper_ws=0 helper_modules=0 error=-",
                    e.x
                ));
                return;
            }
        }
    }

    if let Some(waiters) = inflight.get_mut(&key) {
        let primary = waiters[0];
        waiters.push(req_id);
        emit(&format!(
            "DEDUPE_JOIN req={req_id} hwnd=0x{hwnd_raw:X} pid={pid} joined_req={primary}"
        ));
        return;
    }
    inflight.insert(key, vec![req_id]);

    let req = Request {
        request_id: req_id,
        target_hwnd: hwnd_raw,
        target_pid: pid,
        flags: 0,
        title,
        exe_path: exe,
        app_id: String::new(),
    };
    let pool_clone = Arc::clone(pool);
    let tx = done_tx.clone();
    let timeout_ms = pool.cfg.timeout_ms;
    let builder = thread::Builder::new().name(format!("helper-req-{req_id}"));
    match builder.spawn(move || run_task(pool_clone, req, timeout_ms, "see_spawn_event", tx)) {
        Ok(_) => {}
        Err(e) => {
            inflight.remove(&key);
            emit(&format!(
                "TASK_SPAWN_FAILED req={req_id} error={}",
                sanitize(&e.to_string())
            ));
        }
    }
}

fn handle_completion(
    c: Completion,
    cache: &mut Cache,
    inflight: &mut HashMap<(isize, u32), Vec<u64>>,
    no_cache: bool,
) {
    let waiters = inflight.remove(&c.key).unwrap_or_else(|| vec![c.req_id]);
    if c.cacheable && c.status == Status::Unique && !no_cache {
        if let Some((tb_hwnd, tb_rect)) = taskbar_layout() {
            cache.put(
                c.hwnd_raw as isize,
                CacheEntry {
                    x: c.target_x,
                    pid: c.pid,
                    taskbar_hwnd: tb_hwnd,
                    taskbar_rect: tb_rect,
                    at_ms: now_ms(),
                    request_id: c.req_id,
                },
            );
        }
    }
    for (i, waiter) in waiters.iter().enumerate() {
        let deduped = i > 0;
        emit(&format!(
            "RESULT req={} hwnd=0x{:X} pid={} status={} via={} target_x={} rect={},{},{},{} req_hwnd={} req_pid={} helper_pid={} deduped={} cached=false new_helper={} spawn_ms={:.3} roundtrip_ms={:.3} total_ms={:.3} uia_init_us={} query_us={} helper_total_us={} startup_us={} helper_handles={} helper_threads={} helper_private={} helper_ws={} helper_modules={} error={}",
            waiter,
            c.hwnd_raw,
            c.pid,
            c.status.as_str(),
            c.via.as_str(),
            c.target_x,
            c.rect.left, c.rect.top, c.rect.right, c.rect.bottom,
            c.resp_hwnd,
            c.resp_pid,
            c.helper_pid,
            deduped,
            c.new_helper,
            c.spawn_ms,
            c.roundtrip_ms,
            c.total_ms,
            c.uia_init_us,
            c.query_us,
            c.helper_total_us,
            c.startup_us,
            c.helper_handles,
            c.helper_threads,
            c.helper_private,
            c.helper_ws,
            c.helper_modules,
            sanitize(&c.error),
        ));
    }
}

fn worker_loop(rx: mpsc::Receiver<String>, pool: Arc<Pool>) {
    let mut cache = Cache::new(pool.cfg.cache_ttl_ms, pool.cfg.no_cache);
    let mut inflight: HashMap<(isize, u32), Vec<u64>> = HashMap::new();
    let (done_tx, done_rx) = mpsc::channel::<Completion>();
    let mut shutdown = false;
    while !shutdown {
        while let Ok(c) = done_rx.try_recv() {
            handle_completion(c, &mut cache, &mut inflight, pool.cfg.no_cache);
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(cmd) => {
                let cmd = cmd.trim();
                if cmd.is_empty() {
                    continue;
                }
                if cmd == "SHUTDOWN" {
                    shutdown = true;
                } else if cmd == "PING" {
                    emit("PONG");
                } else if cmd == "STATS" {
                    emit(&format!("POOL_STATS {}", pool.stats()));
                } else if let Some(rest) = cmd.strip_prefix("FAULT ") {
                    let kind = rest.trim();
                    let fault = match kind {
                        "hang" => Fault::Hang(pool.cfg.hang_ms),
                        "crash" => Fault::Crash,
                        "invalid" => Fault::Invalid,
                        "wrong_req" => Fault::WrongReq,
                        "stale" => Fault::Stale(pool.cfg.stale_delay_ms),
                        _ => Fault::None,
                    };
                    let mut st = pool.state.lock().unwrap();
                    st.next_fault = fault.clone();
                    drop(st);
                    emit(&format!("FAULT_SET fault={}", fault.as_str()));
                } else if cmd.starts_with("QUERY ") {
                    handle_query(cmd, &pool, &mut cache, &mut inflight, &done_tx);
                } else {
                    emit(&format!("UNKNOWN_CMD {}", sanitize(cmd)));
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                pool.reap_idle();
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                shutdown = true;
            }
        }
        while let Ok(c) = done_rx.try_recv() {
            handle_completion(c, &mut cache, &mut inflight, pool.cfg.no_cache);
        }
    }
    // Give in-flight tasks a brief moment to observe helper termination, then kill all.
    pool.shutdown();
    let drain_deadline = Instant::now() + Duration::from_millis(300);
    while Instant::now() < drain_deadline {
        let mut any = false;
        while let Ok(c) = done_rx.try_recv() {
            any = true;
            handle_completion(c, &mut cache, &mut inflight, pool.cfg.no_cache);
        }
        if !any && inflight.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    emit("SHUTDOWN_DONE");
}

unsafe extern "system" fn daemon_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            if lparam == 0 {
                return 0;
            }
            let cds = &*(lparam as *const COPYDATASTRUCT);
            if cds.cbData > 4096 || cds.lpData.is_null() {
                return 0;
            }
            let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
            if let Ok(s) = std::str::from_utf8(bytes) {
                if let Some(lock) = CMD_TX.get() {
                    if let Ok(tx) = lock.lock() {
                        let _ = tx.send(s.to_string());
                    }
                }
            }
            1
        }
        WM_CLOSE => {
            if let Some(lock) = CMD_TX.get() {
                if let Ok(tx) = lock.lock() {
                    let _ = tx.send("SHUTDOWN".to_string());
                }
            }
            PostQuitMessage(0);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[repr(C)]
struct COPYDATASTRUCT {
    dwData: usize,
    cbData: u32,
    lpData: *const c_void,
}

fn main() {
    START.get_or_init(Instant::now);
    let cfg = parse_args();
    if cfg.helper_path.is_empty() {
        eprintln!("missing --helper <path>");
        std::process::exit(2);
    }
    let pool = Pool::new(cfg.clone());
    let (tx, rx) = mpsc::channel::<String>();
    let _ = CMD_TX.set(Mutex::new(tx));
    let pool_for_worker = Arc::clone(&pool);
    let worker = thread::Builder::new()
        .name("helper-ctrl-worker".into())
        .spawn(move || worker_loop(rx, pool_for_worker))
        .expect("spawn worker");

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class_w = wide(DAEMON_CLASS);
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(daemon_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_w.as_ptr(),
        };
        RegisterClassW(&wc);
        let title_w = wide(DAEMON_TITLE);
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            eprintln!("CreateWindowExW failed: {}", GetLastError());
            std::process::exit(1);
        }
        emit(&format!(
            "READY pid={} hwnd=0x{:X} mode={} timeout_ms={} idle_ms={} max_requests={} max_lifetime_ms={} max_concurrent={} max_idle={} no_cache={} cache_ttl_ms={} helper={}",
            GetCurrentProcessId(),
            hwnd as usize,
            cfg.mode.as_str(),
            cfg.timeout_ms,
            cfg.idle_ms,
            cfg.max_requests,
            cfg.max_lifetime_ms,
            cfg.max_concurrent,
            cfg.max_idle,
            cfg.no_cache,
            cfg.cache_ttl_ms,
            sanitize(&cfg.helper_path),
        ));
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    let _ = worker.join();
    emit("DAEMON_EXIT");
}

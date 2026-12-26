//! P2-C-P0-3 isolated UIA helper IPC protocol (v2). Pure data/validation: no
//! Windows dependencies.
//!
//! One helper process handles exactly one request: a fixed 56-byte little-endian
//! request on stdin, a fixed 136-byte little-endian response on stdout, then exits.
//! v2 extends the v1 fixed-layout skeleton with explicit target process identity
//! (PID + process creation time), matched button rectangle, and monitor rectangle so
//! stale/reused-window results and malformed Unique responses can be rejected.

use lumen_protocol::RectI32;
use std::fmt;

pub const UIA_REQUEST_MAGIC: u32 = 0x5549_4152; // "UAIR"
pub const UIA_RESPONSE_MAGIC: u32 = 0x5549_4153; // "UAIS"
pub const PROTOCOL_VERSION: u16 = 2;
pub const KIND_LOOKUP: u16 = 1;
pub const KIND_LOOKUP_RESULT: u16 = 2;

pub const REQUEST_SIZE: usize = 56;
pub const RESPONSE_SIZE: usize = 136;
pub const MIN_DEADLINE_MS: u32 = 100;
pub const MAX_DEADLINE_MS: u32 = 1800;

/// Hard upper bound enforced by the daemon; helper receives a smaller soft budget.
pub const DEFAULT_HELPER_DEADLINE_MS: u32 = 1500;

/// Geometry bounds for a validated taskbar button rectangle.
pub const MIN_BUTTON_WIDTH: i32 = 8;
pub const MIN_BUTTON_HEIGHT: i32 = 8;
pub const MAX_BUTTON_WIDTH: i32 = 1024;
pub const MAX_BUTTON_HEIGHT: i32 = 1024;
/// Sanity bound for monitor geometry (avoids accepting absurd provider coordinates).
pub const MAX_MONITOR_EDGE: i32 = 32768;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError(pub String);

impl ProtocolError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProtocolError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Status {
    Unique = 0,
    Ambiguous = 1,
    Unresolved = 2,
    HelperError = 3,
    InvalidRequest = 4,
}

impl Status {
    pub fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::Unique),
            1 => Some(Self::Ambiguous),
            2 => Some(Self::Unresolved),
            3 => Some(Self::HelperError),
            4 => Some(Self::InvalidRequest),
            _ => None,
        }
    }

    /// Lower-case outcome name used by daemon diagnostic logs.
    pub fn outcome_str(self) -> &'static str {
        match self {
            Self::Unique => "unique",
            Self::Ambiguous => "ambiguous",
            Self::Unresolved => "unresolved",
            Self::HelperError => "error",
            Self::InvalidRequest => "invalid_request",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum Via {
    #[default]
    None = 0,
    AppId = 1,
    Title = 2,
    ProcessStem = 3,
}

impl Via {
    pub fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::None),
            1 => Some(Self::AppId),
            2 => Some(Self::Title),
            3 => Some(Self::ProcessStem),
            _ => None,
        }
    }

    /// Name used in `via=...` diagnostic logs; None for no tier.
    pub fn as_opt_str(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::AppId => Some("appid"),
            Self::Title => Some("title"),
            Self::ProcessStem => Some("process_stem"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum ErrorCode {
    #[default]
    None = 0,
    NoTaskbarButtonMatches = 1,
    MatchedRectInvalid = 2,
    TargetHwndDestroyed = 3,
    TargetChangedDuringQuery = 4,
    TrayInvalid = 5,
    EnumerationFailed = 6,
    EnumerationTruncated = 7,
    PropertyReadFailed = 8,
    WindowInfoUnavailable = 9,
    ComInitFailed = 10,
    ComCreateFailed = 11,
    ElementFromHandleFailed = 12,
    InvalidRequest = 13,
    DeadlineExceeded = 14,
    InternalError = 15,
}

impl ErrorCode {
    pub fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::None),
            1 => Some(Self::NoTaskbarButtonMatches),
            2 => Some(Self::MatchedRectInvalid),
            3 => Some(Self::TargetHwndDestroyed),
            4 => Some(Self::TargetChangedDuringQuery),
            5 => Some(Self::TrayInvalid),
            6 => Some(Self::EnumerationFailed),
            7 => Some(Self::EnumerationTruncated),
            8 => Some(Self::PropertyReadFailed),
            9 => Some(Self::WindowInfoUnavailable),
            10 => Some(Self::ComInitFailed),
            11 => Some(Self::ComCreateFailed),
            12 => Some(Self::ElementFromHandleFailed),
            13 => Some(Self::InvalidRequest),
            14 => Some(Self::DeadlineExceeded),
            15 => Some(Self::InternalError),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::NoTaskbarButtonMatches => "no_taskbar_button_matches",
            Self::MatchedRectInvalid => "matched_button_rect_invalid",
            Self::TargetHwndDestroyed => "target_hwnd_destroyed",
            Self::TargetChangedDuringQuery => "target_changed_during_query",
            Self::TrayInvalid => "tray_invalid",
            Self::EnumerationFailed => "enumeration_failed",
            Self::EnumerationTruncated => "enumeration_truncated",
            Self::PropertyReadFailed => "property_read_failed",
            Self::WindowInfoUnavailable => "window_info_unavailable",
            Self::ComInitFailed => "com_init_failed",
            Self::ComCreateFailed => "com_create_failed",
            Self::ElementFromHandleFailed => "element_from_handle_failed",
            Self::InvalidRequest => "invalid_request",
            Self::DeadlineExceeded => "deadline_exceeded",
            Self::InternalError => "internal_error",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub request_id: u64,
    pub tray_hwnd: u64,
    pub app_hwnd: u64,
    pub target_pid: u32,
    pub deadline_ms: u32,
    pub target_create_time: u64,
}

impl Request {
    pub fn new(
        request_id: u64,
        tray_hwnd: u64,
        app_hwnd: u64,
        target_pid: u32,
        target_create_time: u64,
        deadline_ms: u32,
    ) -> Self {
        Self {
            request_id,
            tray_hwnd,
            app_hwnd,
            target_pid,
            deadline_ms,
            target_create_time,
        }
    }

    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.request_id == 0 {
            return Err(ProtocolError::new("request_id must not be zero"));
        }
        if self.tray_hwnd == 0 {
            return Err(ProtocolError::new("tray_hwnd must not be zero"));
        }
        if self.app_hwnd == 0 {
            return Err(ProtocolError::new("app_hwnd must not be zero"));
        }
        if self.target_pid == 0 {
            return Err(ProtocolError::new("target_pid must not be zero"));
        }
        if self.target_create_time == 0 {
            return Err(ProtocolError::new("target_create_time must not be zero"));
        }
        if !(MIN_DEADLINE_MS..=MAX_DEADLINE_MS).contains(&self.deadline_ms) {
            return Err(ProtocolError::new("deadline_ms is out of range"));
        }
        Ok(())
    }

    pub fn encode(&self) -> [u8; REQUEST_SIZE] {
        let mut out = [0u8; REQUEST_SIZE];
        out[0..4].copy_from_slice(&UIA_REQUEST_MAGIC.to_le_bytes());
        out[4..6].copy_from_slice(&PROTOCOL_VERSION.to_le_bytes());
        out[6..8].copy_from_slice(&KIND_LOOKUP.to_le_bytes());
        out[8..16].copy_from_slice(&self.request_id.to_le_bytes());
        out[16..24].copy_from_slice(&self.tray_hwnd.to_le_bytes());
        out[24..32].copy_from_slice(&self.app_hwnd.to_le_bytes());
        out[32..36].copy_from_slice(&self.target_pid.to_le_bytes());
        out[36..40].copy_from_slice(&self.deadline_ms.to_le_bytes());
        out[40..48].copy_from_slice(&self.target_create_time.to_le_bytes());
        out[48..52].copy_from_slice(&0u32.to_le_bytes()); // flags
        out[52..56].copy_from_slice(&0u32.to_le_bytes()); // reserved
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        if bytes.len() != REQUEST_SIZE {
            return Err(ProtocolError::new(format!(
                "bad request length {} (expected {REQUEST_SIZE})",
                bytes.len()
            )));
        }
        let magic = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
        if magic != UIA_REQUEST_MAGIC {
            return Err(ProtocolError::new("bad request magic"));
        }
        let version = u16::from_le_bytes(bytes[4..6].try_into().unwrap());
        if version != PROTOCOL_VERSION {
            return Err(ProtocolError::new("unsupported protocol version"));
        }
        let kind = u16::from_le_bytes(bytes[6..8].try_into().unwrap());
        if kind != KIND_LOOKUP {
            return Err(ProtocolError::new("unsupported request kind"));
        }
        let flags = u32::from_le_bytes(bytes[48..52].try_into().unwrap());
        let reserved = u32::from_le_bytes(bytes[52..56].try_into().unwrap());
        if flags != 0 || reserved != 0 {
            return Err(ProtocolError::new("request flags/reserved must be zero"));
        }
        let request = Self {
            request_id: u64::from_le_bytes(bytes[8..16].try_into().unwrap()),
            tray_hwnd: u64::from_le_bytes(bytes[16..24].try_into().unwrap()),
            app_hwnd: u64::from_le_bytes(bytes[24..32].try_into().unwrap()),
            target_pid: u32::from_le_bytes(bytes[32..36].try_into().unwrap()),
            deadline_ms: u32::from_le_bytes(bytes[36..40].try_into().unwrap()),
            target_create_time: u64::from_le_bytes(bytes[40..48].try_into().unwrap()),
        };
        request.validate()?;
        Ok(request)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Response {
    pub request_id: u64,
    pub status: Status,
    pub via: Via,
    pub target_x: i32,
    pub monitor_right: i32,
    pub tray_hwnd: u64,
    pub tray_rect: RectI32,
    pub app_hwnd: u64,
    pub app_pid: u32,
    pub tray_pid: u32,
    pub helper_pid: u32,
    pub elapsed_ms: u32,
    pub candidate_count: u32,
    pub app_button_count: u32,
    pub error_code: ErrorCode,
    pub app_create_time: u64,
    pub button_rect: RectI32,
    pub monitor_rect: RectI32,
}

fn rect_width(r: RectI32) -> i64 {
    r.right as i64 - r.left as i64
}

fn rect_height(r: RectI32) -> i64 {
    r.bottom as i64 - r.top as i64
}

fn rect_within(inner: RectI32, outer: RectI32) -> bool {
    inner.left >= outer.left
        && inner.top >= outer.top
        && inner.right <= outer.right
        && inner.bottom <= outer.bottom
}

fn monitor_rect_valid(monitor: RectI32) -> bool {
    let w = rect_width(monitor);
    let h = rect_height(monitor);
    w > 0
        && h > 0
        && w <= MAX_MONITOR_EDGE as i64
        && h <= MAX_MONITOR_EDGE as i64
        && monitor.right > 0
}

fn tray_rect_valid(tray: RectI32, monitor: RectI32) -> bool {
    let w = rect_width(tray);
    let h = rect_height(tray);
    w > 0
        && h > 0
        && w <= MAX_MONITOR_EDGE as i64
        && h <= MAX_MONITOR_EDGE as i64
        && rect_within(tray, monitor)
        && (tray.left as i64) < (monitor.right as i64) - 50
}

pub fn button_rect_valid(rect: RectI32, target_x: i32, tray: RectI32, monitor: RectI32) -> bool {
    let w = rect_width(rect);
    let h = rect_height(rect);
    if w < MIN_BUTTON_WIDTH as i64
        || h < MIN_BUTTON_HEIGHT as i64
        || w > MAX_BUTTON_WIDTH as i64
        || h > MAX_BUTTON_HEIGHT as i64
    {
        return false;
    }
    if !rect_within(rect, tray) || !rect_within(rect, monitor) {
        return false;
    }
    let center_x = rect.left as i64 + w / 2;
    let center_y = rect.top as i64 + h / 2;
    if center_x != target_x as i64 {
        return false;
    }
    if center_x < tray.left as i64
        || center_x > tray.right as i64
        || center_y < tray.top as i64
        || center_y > tray.bottom as i64
        || center_x < monitor.left as i64
        || center_x > monitor.right as i64
        || center_y < monitor.top as i64
        || center_y > monitor.bottom as i64
    {
        return false;
    }
    true
}

fn unresolved_error_allowed(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::NoTaskbarButtonMatches
            | ErrorCode::MatchedRectInvalid
            | ErrorCode::TargetHwndDestroyed
            | ErrorCode::TargetChangedDuringQuery
            | ErrorCode::WindowInfoUnavailable
            | ErrorCode::DeadlineExceeded
    )
}

fn helper_error_allowed(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::EnumerationFailed
            | ErrorCode::EnumerationTruncated
            | ErrorCode::PropertyReadFailed
            | ErrorCode::WindowInfoUnavailable
            | ErrorCode::ComInitFailed
            | ErrorCode::ComCreateFailed
            | ErrorCode::ElementFromHandleFailed
            | ErrorCode::InternalError
    )
}

impl Response {
    pub fn error_for(request: &Request, status: Status, error_code: ErrorCode) -> Self {
        Self {
            request_id: request.request_id,
            status,
            via: Via::None,
            target_x: 0,
            monitor_right: 0,
            tray_hwnd: request.tray_hwnd,
            tray_rect: RectI32::default(),
            app_hwnd: request.app_hwnd,
            app_pid: 0,
            tray_pid: 0,
            helper_pid: std::process::id(),
            elapsed_ms: 0,
            candidate_count: 0,
            app_button_count: 0,
            error_code,
            app_create_time: 0,
            button_rect: RectI32::default(),
            monitor_rect: RectI32::default(),
        }
    }

    pub fn malformed_request(error_code: ErrorCode) -> Self {
        Self {
            request_id: 0,
            status: Status::InvalidRequest,
            via: Via::None,
            target_x: 0,
            monitor_right: 0,
            tray_hwnd: 0,
            tray_rect: RectI32::default(),
            app_hwnd: 0,
            app_pid: 0,
            tray_pid: 0,
            helper_pid: std::process::id(),
            elapsed_ms: 0,
            candidate_count: 0,
            app_button_count: 0,
            error_code,
            app_create_time: 0,
            button_rect: RectI32::default(),
            monitor_rect: RectI32::default(),
        }
    }

    pub fn encode(&self) -> [u8; RESPONSE_SIZE] {
        let mut out = [0u8; RESPONSE_SIZE];
        out[0..4].copy_from_slice(&UIA_RESPONSE_MAGIC.to_le_bytes());
        out[4..6].copy_from_slice(&PROTOCOL_VERSION.to_le_bytes());
        out[6..8].copy_from_slice(&KIND_LOOKUP_RESULT.to_le_bytes());
        out[8..16].copy_from_slice(&self.request_id.to_le_bytes());
        out[16..20].copy_from_slice(&(self.status as u32).to_le_bytes());
        out[20..24].copy_from_slice(&(self.via as u32).to_le_bytes());
        out[24..28].copy_from_slice(&self.target_x.to_le_bytes());
        out[28..32].copy_from_slice(&self.monitor_right.to_le_bytes());
        out[32..40].copy_from_slice(&self.tray_hwnd.to_le_bytes());
        out[40..44].copy_from_slice(&self.tray_rect.left.to_le_bytes());
        out[44..48].copy_from_slice(&self.tray_rect.top.to_le_bytes());
        out[48..52].copy_from_slice(&self.tray_rect.right.to_le_bytes());
        out[52..56].copy_from_slice(&self.tray_rect.bottom.to_le_bytes());
        out[56..64].copy_from_slice(&self.app_hwnd.to_le_bytes());
        out[64..68].copy_from_slice(&self.app_pid.to_le_bytes());
        out[68..72].copy_from_slice(&self.tray_pid.to_le_bytes());
        out[72..76].copy_from_slice(&self.helper_pid.to_le_bytes());
        out[76..80].copy_from_slice(&self.elapsed_ms.to_le_bytes());
        out[80..84].copy_from_slice(&self.candidate_count.to_le_bytes());
        out[84..88].copy_from_slice(&self.app_button_count.to_le_bytes());
        out[88..92].copy_from_slice(&(self.error_code as u32).to_le_bytes());
        out[92..96].copy_from_slice(&0u32.to_le_bytes()); // reserved
        out[96..104].copy_from_slice(&self.app_create_time.to_le_bytes());
        out[104..108].copy_from_slice(&self.button_rect.left.to_le_bytes());
        out[108..112].copy_from_slice(&self.button_rect.top.to_le_bytes());
        out[112..116].copy_from_slice(&self.button_rect.right.to_le_bytes());
        out[116..120].copy_from_slice(&self.button_rect.bottom.to_le_bytes());
        out[120..124].copy_from_slice(&self.monitor_rect.left.to_le_bytes());
        out[124..128].copy_from_slice(&self.monitor_rect.top.to_le_bytes());
        out[128..132].copy_from_slice(&self.monitor_rect.right.to_le_bytes());
        out[132..136].copy_from_slice(&self.monitor_rect.bottom.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        if bytes.len() != RESPONSE_SIZE {
            return Err(ProtocolError::new(format!(
                "bad response length {} (expected {RESPONSE_SIZE})",
                bytes.len()
            )));
        }
        let magic = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
        if magic != UIA_RESPONSE_MAGIC {
            return Err(ProtocolError::new("bad response magic"));
        }
        let version = u16::from_le_bytes(bytes[4..6].try_into().unwrap());
        if version != PROTOCOL_VERSION {
            return Err(ProtocolError::new("unsupported protocol version"));
        }
        let kind = u16::from_le_bytes(bytes[6..8].try_into().unwrap());
        if kind != KIND_LOOKUP_RESULT {
            return Err(ProtocolError::new("unsupported response kind"));
        }
        let status_raw = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
        let status = Status::from_u32(status_raw)
            .ok_or_else(|| ProtocolError::new("unknown response status"))?;
        let via_raw = u32::from_le_bytes(bytes[20..24].try_into().unwrap());
        let via =
            Via::from_u32(via_raw).ok_or_else(|| ProtocolError::new("unknown response via"))?;
        let error_raw = u32::from_le_bytes(bytes[88..92].try_into().unwrap());
        let error_code = ErrorCode::from_u32(error_raw)
            .ok_or_else(|| ProtocolError::new("unknown response error_code"))?;
        let reserved = u32::from_le_bytes(bytes[92..96].try_into().unwrap());
        if reserved != 0 {
            return Err(ProtocolError::new("response reserved field must be zero"));
        }
        Ok(Self {
            request_id: u64::from_le_bytes(bytes[8..16].try_into().unwrap()),
            status,
            via,
            target_x: i32::from_le_bytes(bytes[24..28].try_into().unwrap()),
            monitor_right: i32::from_le_bytes(bytes[28..32].try_into().unwrap()),
            tray_hwnd: u64::from_le_bytes(bytes[32..40].try_into().unwrap()),
            tray_rect: RectI32::new(
                i32::from_le_bytes(bytes[40..44].try_into().unwrap()),
                i32::from_le_bytes(bytes[44..48].try_into().unwrap()),
                i32::from_le_bytes(bytes[48..52].try_into().unwrap()),
                i32::from_le_bytes(bytes[52..56].try_into().unwrap()),
            ),
            app_hwnd: u64::from_le_bytes(bytes[56..64].try_into().unwrap()),
            app_pid: u32::from_le_bytes(bytes[64..68].try_into().unwrap()),
            tray_pid: u32::from_le_bytes(bytes[68..72].try_into().unwrap()),
            helper_pid: u32::from_le_bytes(bytes[72..76].try_into().unwrap()),
            elapsed_ms: u32::from_le_bytes(bytes[76..80].try_into().unwrap()),
            candidate_count: u32::from_le_bytes(bytes[80..84].try_into().unwrap()),
            app_button_count: u32::from_le_bytes(bytes[84..88].try_into().unwrap()),
            error_code,
            app_create_time: u64::from_le_bytes(bytes[96..104].try_into().unwrap()),
            button_rect: RectI32::new(
                i32::from_le_bytes(bytes[104..108].try_into().unwrap()),
                i32::from_le_bytes(bytes[108..112].try_into().unwrap()),
                i32::from_le_bytes(bytes[112..116].try_into().unwrap()),
                i32::from_le_bytes(bytes[116..120].try_into().unwrap()),
            ),
            monitor_rect: RectI32::new(
                i32::from_le_bytes(bytes[120..124].try_into().unwrap()),
                i32::from_le_bytes(bytes[124..128].try_into().unwrap()),
                i32::from_le_bytes(bytes[128..132].try_into().unwrap()),
                i32::from_le_bytes(bytes[132..136].try_into().unwrap()),
            ),
        })
    }

    /// Full contract validation performed by the daemon before trusting/caching a result.
    pub fn validate_for(&self, request: &Request) -> Result<(), ProtocolError> {
        if let Err(e) = request.validate() {
            return Err(ProtocolError::new(format!("request invalid: {e}")));
        }
        if self.request_id != request.request_id {
            return Err(ProtocolError::new("response request_id mismatch"));
        }
        if self.tray_hwnd != request.tray_hwnd {
            return Err(ProtocolError::new("response tray_hwnd mismatch"));
        }
        if self.app_hwnd != request.app_hwnd {
            return Err(ProtocolError::new("response app_hwnd mismatch"));
        }
        if self.helper_pid == 0 {
            return Err(ProtocolError::new("response missing helper_pid"));
        }
        let layout_ok = monitor_rect_valid(self.monitor_rect)
            && self.monitor_right == self.monitor_rect.right
            && tray_rect_valid(self.tray_rect, self.monitor_rect)
            && self.tray_pid != 0;
        match self.status {
            Status::Unique => {
                if self.via == Via::None {
                    return Err(ProtocolError::new("unique response requires via tier"));
                }
                if self.error_code != ErrorCode::None {
                    return Err(ProtocolError::new(
                        "unique response must have error_code none",
                    ));
                }
                if !layout_ok {
                    return Err(ProtocolError::new(
                        "unique response monitor/tray layout invalid",
                    ));
                }
                if !button_rect_valid(
                    self.button_rect,
                    self.target_x,
                    self.tray_rect,
                    self.monitor_rect,
                ) {
                    return Err(ProtocolError::new("unique response button_rect invalid"));
                }
                if self.app_pid != request.target_pid
                    || self.app_create_time != request.target_create_time
                {
                    return Err(ProtocolError::new(
                        "unique response target identity mismatch",
                    ));
                }
            }
            Status::Ambiguous => {
                if self.via == Via::None {
                    return Err(ProtocolError::new("ambiguous response requires via tier"));
                }
                if self.error_code != ErrorCode::None {
                    return Err(ProtocolError::new(
                        "ambiguous response must have error_code none",
                    ));
                }
                if self.target_x != 0 || self.button_rect != RectI32::default() {
                    return Err(ProtocolError::new(
                        "ambiguous response must not carry target geometry",
                    ));
                }
                if !layout_ok {
                    return Err(ProtocolError::new(
                        "ambiguous response monitor/tray layout invalid",
                    ));
                }
                if self.app_pid != request.target_pid
                    || self.app_create_time != request.target_create_time
                {
                    return Err(ProtocolError::new(
                        "ambiguous response target identity mismatch",
                    ));
                }
            }
            Status::Unresolved => {
                if self.via != Via::None {
                    return Err(ProtocolError::new("unresolved response via must be none"));
                }
                if self.target_x != 0 || self.button_rect != RectI32::default() {
                    return Err(ProtocolError::new(
                        "non-unique response must not carry target geometry",
                    ));
                }
                if !unresolved_error_allowed(self.error_code) {
                    return Err(ProtocolError::new(
                        "unresolved response error_code inconsistent",
                    ));
                }
                if !layout_ok {
                    return Err(ProtocolError::new(
                        "unresolved response monitor/tray layout invalid",
                    ));
                }
            }
            Status::HelperError => {
                if self.via != Via::None {
                    return Err(ProtocolError::new("helper error response via must be none"));
                }
                if self.target_x != 0 || self.button_rect != RectI32::default() {
                    return Err(ProtocolError::new(
                        "non-unique response must not carry target geometry",
                    ));
                }
                if !helper_error_allowed(self.error_code) {
                    return Err(ProtocolError::new(
                        "helper error response error_code inconsistent",
                    ));
                }
                if !layout_ok {
                    return Err(ProtocolError::new(
                        "helper error response monitor/tray layout invalid",
                    ));
                }
            }
            Status::InvalidRequest => {
                if self.via != Via::None {
                    return Err(ProtocolError::new(
                        "invalid request response via must be none",
                    ));
                }
                if self.target_x != 0 || self.button_rect != RectI32::default() {
                    return Err(ProtocolError::new(
                        "non-unique response must not carry target geometry",
                    ));
                }
                if !matches!(
                    self.error_code,
                    ErrorCode::InvalidRequest | ErrorCode::TrayInvalid
                ) {
                    return Err(ProtocolError::new(
                        "invalid request response error_code inconsistent",
                    ));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_request() -> Request {
        Request::new(
            42,
            0x100,
            0x200,
            1234,
            0x1122_3344_5566_7788,
            DEFAULT_HELPER_DEADLINE_MS,
        )
    }

    fn unique_response(req: &Request) -> Response {
        Response {
            request_id: req.request_id,
            status: Status::Unique,
            via: Via::AppId,
            target_x: 561,
            monitor_right: 1920,
            tray_hwnd: req.tray_hwnd,
            tray_rect: RectI32::new(0, 1032, 1920, 1080),
            app_hwnd: req.app_hwnd,
            app_pid: req.target_pid,
            tray_pid: 4321,
            helper_pid: 999,
            elapsed_ms: 98,
            candidate_count: 19,
            app_button_count: 14,
            error_code: ErrorCode::None,
            app_create_time: req.target_create_time,
            button_rect: RectI32::new(539, 1032, 583, 1080),
            monitor_rect: RectI32::new(0, 0, 1920, 1080),
        }
    }

    #[test]
    fn request_roundtrip_and_rejections() {
        let req = valid_request();
        let bytes = req.encode();
        assert_eq!(bytes.len(), REQUEST_SIZE);
        assert_eq!(Request::decode(&bytes).unwrap(), req);

        let mut bad = bytes;
        bad[0] ^= 0xff;
        assert!(Request::decode(&bad).is_err());
        let mut bad = bytes;
        bad[4..6].copy_from_slice(&1u16.to_le_bytes());
        assert!(Request::decode(&bad).is_err());
        let mut bad = bytes;
        bad[6..8].copy_from_slice(&9u16.to_le_bytes());
        assert!(Request::decode(&bad).is_err());
        let mut bad = bytes;
        bad[48] = 1;
        assert!(Request::decode(&bad).is_err());
        let mut bad = bytes;
        bad[52] = 1;
        assert!(Request::decode(&bad).is_err());
        assert!(Request::decode(&bytes[..REQUEST_SIZE - 1]).is_err());
        assert!(Request::decode(&[0u8; REQUEST_SIZE + 1]).is_err());

        assert!(Request::new(0, 1, 2, 3, 4, 100).validate().is_err());
        assert!(Request::new(1, 0, 2, 3, 4, 100).validate().is_err());
        assert!(Request::new(1, 1, 0, 3, 4, 100).validate().is_err());
        assert!(Request::new(1, 1, 2, 0, 4, 100).validate().is_err());
        assert!(Request::new(1, 1, 2, 3, 0, 100).validate().is_err());
        assert!(Request::new(1, 1, 2, 3, 4, 99).validate().is_err());
        assert!(Request::new(1, 1, 2, 3, 4, 1801).validate().is_err());
    }

    #[test]
    fn response_roundtrip_and_validation() {
        let req = valid_request();
        let resp = unique_response(&req);
        let bytes = resp.encode();
        assert_eq!(bytes.len(), RESPONSE_SIZE);
        assert_eq!(Response::decode(&bytes).unwrap(), resp);
        assert!(resp.validate_for(&req).is_ok());

        // Bad magic/version/kind/length/reserved/status/via/error_code.
        let mut bad = bytes;
        bad[0] = 0;
        assert!(Response::decode(&bad).is_err());
        let mut bad = bytes;
        bad[4..6].copy_from_slice(&1u16.to_le_bytes());
        assert!(Response::decode(&bad).is_err());
        let mut bad = bytes;
        bad[6] = 1;
        assert!(Response::decode(&bad).is_err());
        let mut bad = bytes;
        bad[92] = 1;
        assert!(Response::decode(&bad).is_err());
        let mut bad = bytes;
        bad[16..20].copy_from_slice(&99u32.to_le_bytes());
        assert!(Response::decode(&bad).is_err());
        let mut bad = bytes;
        bad[20..24].copy_from_slice(&99u32.to_le_bytes());
        assert!(Response::decode(&bad).is_err());
        let mut bad = bytes;
        bad[88..92].copy_from_slice(&99u32.to_le_bytes());
        assert!(Response::decode(&bad).is_err());
        assert!(Response::decode(&bytes[..RESPONSE_SIZE - 1]).is_err());
        assert!(Response::decode(&[0u8; RESPONSE_SIZE + 1]).is_err());
    }

    #[test]
    fn response_contract_invariants() {
        let req = valid_request();
        let base = unique_response(&req);

        let mut r = base;
        r.request_id += 1;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.tray_hwnd += 1;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.app_hwnd += 1;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.via = Via::None;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.error_code = ErrorCode::InternalError;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.target_x = -1;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.target_x = 5610;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.app_pid = 0;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.app_pid = req.target_pid.wrapping_add(1);
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.app_create_time += 1;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.tray_pid = 0;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.helper_pid = 0;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.monitor_right = 0;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.monitor_rect = RectI32::new(0, 0, 1921, 1080);
        assert!(r.validate_for(&req).is_err());

        // Button rectangle: zero height, too wide, outside tray/monitor, wrong center.
        let mut r = base;
        r.button_rect = RectI32::new(539, 1032, 583, 1032);
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.button_rect = RectI32::new(0, 1032, 2000, 1080);
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.button_rect = RectI32::new(0, 1032, 2000, 1080);
        r.target_x = 1000;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.button_rect = RectI32::new(1900, 1032, 1950, 1080);
        r.target_x = 1925;
        assert!(r.validate_for(&req).is_err());
        let mut r = base;
        r.button_rect = RectI32::new(540, 1032, 584, 1080);
        assert!(r.validate_for(&req).is_err());

        // Tray outside monitor bounds.
        let mut r = base;
        r.tray_rect = RectI32::new(0, 1032, 2000, 1080);
        assert!(r.validate_for(&req).is_err());

        // Non-unique statuses must never carry a target or button rect.
        for status in [
            Status::Ambiguous,
            Status::Unresolved,
            Status::HelperError,
            Status::InvalidRequest,
        ] {
            let mut r = base;
            r.status = status;
            r.via = if status == Status::Ambiguous {
                Via::Title
            } else {
                Via::None
            };
            r.error_code = match status {
                Status::Ambiguous => ErrorCode::None,
                Status::Unresolved => ErrorCode::NoTaskbarButtonMatches,
                Status::HelperError => ErrorCode::InternalError,
                _ => ErrorCode::InvalidRequest,
            };
            r.target_x = 0;
            r.button_rect = RectI32::default();
            if status == Status::InvalidRequest {
                r.monitor_right = 0;
                r.monitor_rect = RectI32::default();
                r.tray_rect = RectI32::default();
                r.tray_pid = 0;
            }
            assert!(r.validate_for(&req).is_ok(), "status {status:?} valid base");

            r.target_x = 123;
            assert!(r.validate_for(&req).is_err(), "status {status:?} target");
            r.target_x = 0;
            r.button_rect = RectI32::new(539, 1032, 583, 1080);
            assert!(r.validate_for(&req).is_err(), "status {status:?} rect");
        }
    }

    #[test]
    fn error_code_and_geometry_consistency_for_each_status() {
        let req = valid_request();
        let base = unique_response(&req);

        // Ambiguous requires via and error_code None.
        let mut amb = base;
        amb.status = Status::Ambiguous;
        amb.via = Via::Title;
        amb.target_x = 0;
        amb.button_rect = RectI32::default();
        assert!(amb.validate_for(&req).is_ok());
        amb.error_code = ErrorCode::NoTaskbarButtonMatches;
        assert!(amb.validate_for(&req).is_err());

        // Unresolved rejects wrong error codes.
        let mut unres = amb;
        unres.status = Status::Unresolved;
        unres.via = Via::None;
        unres.error_code = ErrorCode::NoTaskbarButtonMatches;
        assert!(unres.validate_for(&req).is_ok());
        unres.error_code = ErrorCode::InternalError;
        assert!(unres.validate_for(&req).is_err());
        unres.error_code = ErrorCode::InvalidRequest;
        assert!(unres.validate_for(&req).is_err());

        // HelperError rejects lookup negatives.
        let mut herr = unres;
        herr.status = Status::HelperError;
        herr.error_code = ErrorCode::InternalError;
        assert!(herr.validate_for(&req).is_ok());
        herr.error_code = ErrorCode::NoTaskbarButtonMatches;
        assert!(herr.validate_for(&req).is_err());

        // InvalidRequest rejects unrelated error codes.
        let mut inv = herr;
        inv.status = Status::InvalidRequest;
        inv.error_code = ErrorCode::InvalidRequest;
        assert!(inv.validate_for(&req).is_ok());
        inv.error_code = ErrorCode::TrayInvalid;
        assert!(inv.validate_for(&req).is_ok());
        inv.error_code = ErrorCode::InternalError;
        assert!(inv.validate_for(&req).is_err());
    }
}

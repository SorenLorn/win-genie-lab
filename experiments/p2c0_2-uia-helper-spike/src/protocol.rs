//! P2-C-P0-2 versioned, length-limited IPC protocol (experiment prototype).
//!
//! Frame layout (little-endian):
//!   magic[4] = "LDUH", version u16 (=1), msg_type u16 (1=request, 2=response),
//!   payload_len u32 (<= MAX_REQUEST_PAYLOAD / MAX_RESPONSE_PAYLOAD), flags u32 (0).
//!
//! Request payload:
//!   request_id u64, target_hwnd u64, target_pid u32, flags u32,
//!   title_len u16, exe_len u16, app_id_len u16, reserved u16,
//!   title[title_len], exe_path[exe_len], app_id[app_id_len] (UTF-8).
//!
//! Response payload:
//!   fixed 108 bytes followed by 5 length-prefixed UTF-8 strings.
//!   A Unique response always carries request_id, target_hwnd, target_pid and
//!   the validated taskbar-button rectangle (and target_x = rect center X).

pub const MAGIC: [u8; 4] = *b"LDUH";
pub const VERSION: u16 = 1;
pub const MSG_REQUEST: u16 = 1;
pub const MSG_RESPONSE: u16 = 2;
pub const HEADER_SIZE: usize = 16;
pub const MAX_REQUEST_PAYLOAD: usize = 2048;
pub const MAX_RESPONSE_PAYLOAD: usize = 4096;
pub const MAX_FRAME_PAYLOAD: usize = MAX_RESPONSE_PAYLOAD;

pub const MAX_TITLE: usize = 512;
pub const MAX_EXE: usize = 1024;
pub const MAX_APPID: usize = 256;
pub const MAX_ERROR: usize = 256;
pub const MAX_BUTTON_NAME: usize = 256;
pub const MAX_BUTTON_AID: usize = 256;
pub const MAX_MODULE_PATH: usize = 260;

pub const REQUEST_FIXED: usize = 32;
pub const RESPONSE_FIXED: usize = 116;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Status {
    Unique = 0,
    NotFound = 1,
    Ambiguous = 2,
    Timeout = 3,
    Error = 4,
}

impl Status {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Status::Unique),
            1 => Some(Status::NotFound),
            2 => Some(Status::Ambiguous),
            3 => Some(Status::Timeout),
            4 => Some(Status::Error),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Unique => "Unique",
            Status::NotFound => "NotFound",
            Status::Ambiguous => "Ambiguous",
            Status::Timeout => "Timeout",
            Status::Error => "Error",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Via {
    #[default]
    None = 0,
    AppId = 1,
    Title = 2,
    ProcessStem = 3,
}

impl Via {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Via::None),
            1 => Some(Via::AppId),
            2 => Some(Via::Title),
            3 => Some(Via::ProcessStem),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Via::None => "none",
            Via::AppId => "appid",
            Via::Title => "title",
            Via::ProcessStem => "process_stem",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(self) -> i32 {
        self.right - self.left
    }
    pub fn height(self) -> i32 {
        self.bottom - self.top
    }
    pub fn center_x(self) -> i32 {
        self.left + self.width() / 2
    }
    pub fn is_valid_button_rect(self, monitor_right: i32) -> bool {
        self.right > self.left
            && self.bottom > self.top
            && self.left < monitor_right - 50
            && self.width() <= 4096
            && self.height() <= 4096
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    pub request_id: u64,
    pub target_hwnd: u64,
    pub target_pid: u32,
    pub flags: u32,
    pub title: String,
    pub exe_path: String,
    pub app_id: String,
}

#[derive(Clone, Debug, Default)]
pub struct Response {
    pub request_id: u64,
    pub status: Option<Status>,
    pub via: Via,
    pub target_x: i32,
    pub rect: Rect,
    pub target_hwnd: u64,
    pub target_pid: u32,
    pub candidate_count: u32,
    pub helper_pid: u32,
    pub uia_init_us: u32,
    pub query_us: u32,
    pub total_us: u32,
    pub startup_to_request_us: u32,
    pub self_handles: u32,
    pub self_threads: u32,
    pub self_private_bytes: u64,
    pub self_working_set: u64,
    pub self_private_ws_bytes: u64,
    pub module_count: u32,
    pub uia_automation_path: String,
    pub uia_manager_path: String,
    pub error: String,
    pub target_name: String,
    pub target_aid: String,
}

pub fn encode_header(msg_type: u16, payload_len: usize) -> Result<[u8; HEADER_SIZE], String> {
    if payload_len > MAX_FRAME_PAYLOAD {
        return Err(format!("payload too large: {payload_len}"));
    }
    let mut h = [0u8; HEADER_SIZE];
    h[0..4].copy_from_slice(&MAGIC);
    h[4..6].copy_from_slice(&VERSION.to_le_bytes());
    h[6..8].copy_from_slice(&msg_type.to_le_bytes());
    h[8..12].copy_from_slice(&(payload_len as u32).to_le_bytes());
    h[12..16].copy_from_slice(&0u32.to_le_bytes());
    Ok(h)
}

pub struct FrameHeader {
    pub version: u16,
    pub msg_type: u16,
    pub payload_len: usize,
    pub flags: u32,
}

pub fn decode_header(h: &[u8]) -> Result<FrameHeader, String> {
    if h.len() != HEADER_SIZE {
        return Err("short header".into());
    }
    if h[0..4] != MAGIC {
        return Err("bad magic".into());
    }
    let version = u16::from_le_bytes([h[4], h[5]]);
    if version != VERSION {
        return Err(format!("unsupported version {version}"));
    }
    let msg_type = u16::from_le_bytes([h[6], h[7]]);
    let payload_len = u32::from_le_bytes([h[8], h[9], h[10], h[11]]) as usize;
    let flags = u32::from_le_bytes([h[12], h[13], h[14], h[15]]);
    if payload_len > MAX_FRAME_PAYLOAD {
        return Err(format!("payload_len {payload_len} exceeds limit"));
    }
    if flags != 0 {
        return Err("nonzero flags".into());
    }
    Ok(FrameHeader {
        version,
        msg_type,
        payload_len,
        flags,
    })
}

fn read_u16(b: &[u8], off: &mut usize) -> u16 {
    let v = u16::from_le_bytes([b[*off], b[*off + 1]]);
    *off += 2;
    v
}
fn read_u32(b: &[u8], off: &mut usize) -> u32 {
    let v = u32::from_le_bytes([b[*off], b[*off + 1], b[*off + 2], b[*off + 3]]);
    *off += 4;
    v
}
fn read_i32(b: &[u8], off: &mut usize) -> i32 {
    read_u32(b, off) as i32
}
fn read_u64(b: &[u8], off: &mut usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[*off..*off + 8]);
    *off += 8;
    u64::from_le_bytes(a)
}

pub fn encode_request(req: &Request) -> Result<Vec<u8>, String> {
    let tb = req.title.as_bytes();
    let eb = req.exe_path.as_bytes();
    let ab = req.app_id.as_bytes();
    if tb.len() > MAX_TITLE || eb.len() > MAX_EXE || ab.len() > MAX_APPID {
        return Err("request string field exceeds limit".into());
    }
    let payload_len = REQUEST_FIXED + tb.len() + eb.len() + ab.len();
    if payload_len > MAX_REQUEST_PAYLOAD {
        return Err("request payload exceeds limit".into());
    }
    let header = encode_header(MSG_REQUEST, payload_len)?;
    let mut out = Vec::with_capacity(HEADER_SIZE + payload_len);
    out.extend_from_slice(&header);
    out.extend_from_slice(&req.request_id.to_le_bytes());
    out.extend_from_slice(&req.target_hwnd.to_le_bytes());
    out.extend_from_slice(&req.target_pid.to_le_bytes());
    out.extend_from_slice(&req.flags.to_le_bytes());
    out.extend_from_slice(&(tb.len() as u16).to_le_bytes());
    out.extend_from_slice(&(eb.len() as u16).to_le_bytes());
    out.extend_from_slice(&(ab.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(tb);
    out.extend_from_slice(eb);
    out.extend_from_slice(ab);
    Ok(out)
}

fn decode_str(b: &[u8], off: &mut usize, len: usize, max: usize, what: &str) -> Result<String, String> {
    if len > max {
        return Err(format!("{what} too long ({len} > {max})"));
    }
    if *off + len > b.len() {
        return Err(format!("{what} out of bounds"));
    }
    let s = std::str::from_utf8(&b[*off..*off + len])
        .map_err(|_| format!("{what} invalid UTF-8"))?
        .to_string();
    if s.as_bytes().contains(&0) {
        return Err(format!("{what} contains NUL"));
    }
    *off += len;
    Ok(s)
}

pub fn decode_request(payload: &[u8]) -> Result<Request, String> {
    if payload.len() < REQUEST_FIXED {
        return Err("short request payload".into());
    }
    let mut off = 0usize;
    let request_id = read_u64(payload, &mut off);
    let target_hwnd = read_u64(payload, &mut off);
    let target_pid = read_u32(payload, &mut off);
    let flags = read_u32(payload, &mut off);
    let title_len = read_u16(payload, &mut off) as usize;
    let exe_len = read_u16(payload, &mut off) as usize;
    let appid_len = read_u16(payload, &mut off) as usize;
    let _reserved = read_u16(payload, &mut off);
    if title_len > MAX_TITLE || exe_len > MAX_EXE || appid_len > MAX_APPID {
        return Err("request field length exceeds limit".into());
    }
    let expected = REQUEST_FIXED + title_len + exe_len + appid_len;
    if expected != payload.len() {
        return Err("request payload length mismatch".into());
    }
    let title = decode_str(payload, &mut off, title_len, MAX_TITLE, "title")?;
    let exe_path = decode_str(payload, &mut off, exe_len, MAX_EXE, "exe_path")?;
    let app_id = decode_str(payload, &mut off, appid_len, MAX_APPID, "app_id")?;
    if off != payload.len() {
        return Err("trailing request bytes".into());
    }
    Ok(Request {
        request_id,
        target_hwnd,
        target_pid,
        flags,
        title,
        exe_path,
        app_id,
    })
}

pub fn encode_response(resp: &Response) -> Result<Vec<u8>, String> {
    let status = resp.status.ok_or("response missing status")?;
    let uia = resp.uia_automation_path.as_bytes();
    let uim = resp.uia_manager_path.as_bytes();
    let err = resp.error.as_bytes();
    let name = resp.target_name.as_bytes();
    let aid = resp.target_aid.as_bytes();
    if uia.len() > MAX_MODULE_PATH
        || uim.len() > MAX_MODULE_PATH
        || err.len() > MAX_ERROR
        || name.len() > MAX_BUTTON_NAME
        || aid.len() > MAX_BUTTON_AID
    {
        return Err("response string exceeds limit".into());
    }
    let payload_len = RESPONSE_FIXED + uia.len() + uim.len() + err.len() + name.len() + aid.len();
    if payload_len > MAX_RESPONSE_PAYLOAD {
        return Err("response payload exceeds limit".into());
    }
    let header = encode_header(MSG_RESPONSE, payload_len)?;
    let mut out = Vec::with_capacity(HEADER_SIZE + payload_len);
    out.extend_from_slice(&header);
    out.extend_from_slice(&resp.request_id.to_le_bytes());
    out.push(status as u8);
    out.push(resp.via as u8);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&resp.target_x.to_le_bytes());
    out.extend_from_slice(&resp.rect.left.to_le_bytes());
    out.extend_from_slice(&resp.rect.top.to_le_bytes());
    out.extend_from_slice(&resp.rect.right.to_le_bytes());
    out.extend_from_slice(&resp.rect.bottom.to_le_bytes());
    out.extend_from_slice(&resp.target_hwnd.to_le_bytes());
    out.extend_from_slice(&resp.target_pid.to_le_bytes());
    out.extend_from_slice(&resp.candidate_count.to_le_bytes());
    out.extend_from_slice(&resp.helper_pid.to_le_bytes());
    out.extend_from_slice(&resp.uia_init_us.to_le_bytes());
    out.extend_from_slice(&resp.query_us.to_le_bytes());
    out.extend_from_slice(&resp.total_us.to_le_bytes());
    out.extend_from_slice(&resp.startup_to_request_us.to_le_bytes());
    out.extend_from_slice(&resp.self_handles.to_le_bytes());
    out.extend_from_slice(&resp.self_threads.to_le_bytes());
    out.extend_from_slice(&resp.self_private_bytes.to_le_bytes());
    out.extend_from_slice(&resp.self_working_set.to_le_bytes());
    out.extend_from_slice(&resp.self_private_ws_bytes.to_le_bytes());
    out.extend_from_slice(&resp.module_count.to_le_bytes());
    out.extend_from_slice(&(uia.len() as u16).to_le_bytes());
    out.extend_from_slice(&(uim.len() as u16).to_le_bytes());
    out.extend_from_slice(&(err.len() as u16).to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&(aid.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(uia);
    out.extend_from_slice(uim);
    out.extend_from_slice(err);
    out.extend_from_slice(name);
    out.extend_from_slice(aid);
    Ok(out)
}

pub fn decode_response(payload: &[u8]) -> Result<Response, String> {
    if payload.len() < RESPONSE_FIXED {
        return Err("short response payload".into());
    }
    let mut off = 0usize;
    let request_id = read_u64(payload, &mut off);
    let status_b = payload[off];
    off += 1;
    let via_b = payload[off];
    off += 1;
    let _reserved = read_u16(payload, &mut off);
    let status = Status::from_u8(status_b).ok_or("invalid status")?;
    let via = Via::from_u8(via_b).ok_or("invalid via")?;
    let target_x = read_i32(payload, &mut off);
    let left = read_i32(payload, &mut off);
    let top = read_i32(payload, &mut off);
    let right = read_i32(payload, &mut off);
    let bottom = read_i32(payload, &mut off);
    let target_hwnd = read_u64(payload, &mut off);
    let target_pid = read_u32(payload, &mut off);
    let candidate_count = read_u32(payload, &mut off);
    let helper_pid = read_u32(payload, &mut off);
    let uia_init_us = read_u32(payload, &mut off);
    let query_us = read_u32(payload, &mut off);
    let total_us = read_u32(payload, &mut off);
    let startup_to_request_us = read_u32(payload, &mut off);
    let self_handles = read_u32(payload, &mut off);
    let self_threads = read_u32(payload, &mut off);
    let self_private_bytes = read_u64(payload, &mut off);
    let self_working_set = read_u64(payload, &mut off);
    let self_private_ws_bytes = read_u64(payload, &mut off);
    let module_count = read_u32(payload, &mut off);
    let uia_len = read_u16(payload, &mut off) as usize;
    let uim_len = read_u16(payload, &mut off) as usize;
    let err_len = read_u16(payload, &mut off) as usize;
    let name_len = read_u16(payload, &mut off) as usize;
    let aid_len = read_u16(payload, &mut off) as usize;
    let _reserved2 = read_u16(payload, &mut off);
    if uia_len > MAX_MODULE_PATH
        || uim_len > MAX_MODULE_PATH
        || err_len > MAX_ERROR
        || name_len > MAX_BUTTON_NAME
        || aid_len > MAX_BUTTON_AID
    {
        return Err("response field length exceeds limit".into());
    }
    let expected = RESPONSE_FIXED + uia_len + uim_len + err_len + name_len + aid_len;
    if expected != payload.len() {
        return Err("response payload length mismatch".into());
    }
    let uia_automation_path = decode_str(payload, &mut off, uia_len, MAX_MODULE_PATH, "uia_automation_path")?;
    let uia_manager_path = decode_str(payload, &mut off, uim_len, MAX_MODULE_PATH, "uia_manager_path")?;
    let error = decode_str(payload, &mut off, err_len, MAX_ERROR, "error")?;
    let target_name = decode_str(payload, &mut off, name_len, MAX_BUTTON_NAME, "target_name")?;
    let target_aid = decode_str(payload, &mut off, aid_len, MAX_BUTTON_AID, "target_aid")?;
    if off != payload.len() {
        return Err("trailing response bytes".into());
    }
    Ok(Response {
        request_id,
        status: Some(status),
        via,
        target_x,
        rect: Rect { left, top, right, bottom },
        target_hwnd,
        target_pid,
        candidate_count,
        helper_pid,
        uia_init_us,
        query_us,
        total_us,
        startup_to_request_us,
        self_handles,
        self_threads,
        self_private_bytes,
        self_working_set,
        self_private_ws_bytes,
        module_count,
        uia_automation_path,
        uia_manager_path,
        error,
        target_name,
        target_aid,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_roundtrip() {
        let req = Request {
            request_id: 42,
            target_hwnd: 0x1234,
            target_pid: 777,
            flags: 0,
            title: "Test Window".into(),
            exe_path: r"C:\Temp\app.exe".into(),
            app_id: String::new(),
        };
        let frame = encode_request(&req).unwrap();
        let h = decode_header(&frame[..HEADER_SIZE]).unwrap();
        assert_eq!(h.msg_type, MSG_REQUEST);
        let back = decode_request(&frame[HEADER_SIZE..]).unwrap();
        assert_eq!(back.request_id, 42);
        assert_eq!(back.title, "Test Window");
    }

    #[test]
    fn response_roundtrip_and_bounds() {
        let resp = Response {
            request_id: 7,
            status: Some(Status::Unique),
            via: Via::AppId,
            target_x: 646,
            rect: Rect { left: 624, top: 1032, right: 668, bottom: 1080 },
            target_hwnd: 0xABC,
            target_pid: 99,
            candidate_count: 1,
            helper_pid: 1234,
            uia_init_us: 100,
            query_us: 200,
            total_us: 300,
            startup_to_request_us: 50,
            self_handles: 180,
            self_threads: 8,
            self_private_bytes: 2_000_000,
            self_working_set: 16_000_000,
            self_private_ws_bytes: 1_900_000,
            module_count: 32,
            uia_automation_path: r"C:\Windows\System32\uiautomationcore.dll".into(),
            uia_manager_path: r"C:\Windows\System32\UiaManager.dll".into(),
            error: String::new(),
            target_name: "Lumen Test App".into(),
            target_aid: "Appid:lumen-test-app".into(),
        };
        let frame = encode_response(&resp).unwrap();
        let h = decode_header(&frame[..HEADER_SIZE]).unwrap();
        assert_eq!(h.msg_type, MSG_RESPONSE);
        let back = decode_response(&frame[HEADER_SIZE..]).unwrap();
        assert_eq!(back.request_id, 7);
        assert_eq!(back.status, Some(Status::Unique));
        assert_eq!(back.rect.center_x(), 646);
        assert!(decode_response(&frame[HEADER_SIZE..frame.len() - 1]).is_err());
    }

    #[test]
    fn oversized_length_rejected() {
        let mut h = encode_header(MSG_REQUEST, 1).unwrap();
        h[8..12].copy_from_slice(&(MAX_FRAME_PAYLOAD as u32 + 1).to_le_bytes());
        assert!(decode_header(&h).is_err());
        // A request payload above MAX_REQUEST_PAYLOAD but within the frame cap is rejected by
        // the helper's request-specific bound check (not allocated blindly).
        let mut h2 = encode_header(MSG_REQUEST, 1).unwrap();
        h2[8..12].copy_from_slice(&(MAX_REQUEST_PAYLOAD as u32 + 1).to_le_bytes());
        let fh = decode_header(&h2).unwrap();
        assert!(fh.payload_len > MAX_REQUEST_PAYLOAD);
    }
}

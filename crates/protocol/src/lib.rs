//! Shared wire/shared-memory types for the P1 Lumen Dock prototype.
//! Kept free of Windows dependencies so both the daemon and the hook DLL can use it.

pub const PROTOCOL_VERSION: u32 = 1;
pub const SNAPSHOT_MAGIC: u32 = 0x4C444D53; // "LDMS"
pub const EVENT_MAGIC: u32 = 0x4C444556; // "LDEV"
pub const MAX_SNAPSHOT_PIXELS: u64 = 64 * 1024 * 1024;

pub const EVENT_KIND_MINIMIZE_BEGIN: u32 = 1;
pub const EVENT_KIND_RESTORE_BEGIN: u32 = 2;

pub const FLAG_GATE_FIRST_FRAME: u32 = 1;
pub const FLAG_WE_CLOAKED: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RectI32 {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI32 {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
    pub const fn width(&self) -> i32 {
        self.right - self.left
    }
    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub const fn center_x(&self) -> i32 {
        self.left + self.width() / 2
    }
    pub const fn center_y(&self) -> i32 {
        self.top + self.height() / 2
    }
    pub const fn is_valid(&self) -> bool {
        self.right > self.left && self.bottom > self.top
    }
}

/// Header written at the start of a named shared-memory snapshot section.
/// Pixel data (32-bit top-down BGRA, premultiplied alpha) immediately follows.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SnapshotHeader {
    pub magic: u32,
    pub version: u32,
    pub width: u32,
    pub height: u32,
    pub stride: u32, // bytes per row
    pub format: u32, // 0 = BGRA8 premultiplied
    pub pad: u32,
    pub hwnd: u64,
    pub rect: RectI32, // extended-frame screen rect in physical pixels
    pub raw_rect: RectI32,
    pub cursor_x: i32,
    pub cursor_y: i32,
    pub dpi: u32,
    pub source_pid: u32,
    pub source_tid: u32,
    pub seq: u32,
    pub event_kind: u32,
    pub flags: u32,
    pub reserved0: u32,
    pub reserved1: u32,
}

impl Default for SnapshotHeader {
    fn default() -> Self {
        Self {
            magic: SNAPSHOT_MAGIC,
            version: PROTOCOL_VERSION,
            width: 0,
            height: 0,
            stride: 0,
            format: 0,
            pad: 0,
            hwnd: 0,
            rect: RectI32::default(),
            raw_rect: RectI32::default(),
            cursor_x: 0,
            cursor_y: 0,
            dpi: 96,
            source_pid: 0,
            source_tid: 0,
            seq: 0,
            event_kind: 0,
            flags: 0,
            reserved0: 0,
            reserved1: 0,
        }
    }
}

impl SnapshotHeader {
    pub const SIZE: usize = core::mem::size_of::<Self>();
}

pub const SNAPSHOT_HEADER_SIZE: usize = core::mem::size_of::<SnapshotHeader>();

/// Small event packet passed via shared memory as well as a helper for logs.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HookEvent {
    pub magic: u32,
    pub version: u32,
    pub kind: u32,
    pub flags: u32,
    pub source_pid: u32,
    pub source_tid: u32,
    pub seq: u32,
    pub reserved: u32,
    pub hwnd: u64,
    pub rect: RectI32,
    pub raw_rect: RectI32,
    pub cursor_x: i32,
    pub cursor_y: i32,
    pub dpi: u32,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
}

impl Default for HookEvent {
    fn default() -> Self {
        Self {
            magic: EVENT_MAGIC,
            version: PROTOCOL_VERSION,
            kind: 0,
            flags: 0,
            source_pid: 0,
            source_tid: 0,
            seq: 0,
            reserved: 0,
            hwnd: 0,
            rect: RectI32::default(),
            raw_rect: RectI32::default(),
            cursor_x: 0,
            cursor_y: 0,
            dpi: 96,
            width: 0,
            height: 0,
            stride: 0,
        }
    }
}

pub fn snapshot_section_name(pid: u32, seq: u32) -> String {
    format!("Local\\LumenDock.Snap.{pid}.{seq}")
}

pub fn first_frame_event_name(pid: u32, seq: u32) -> String {
    format!("Local\\LumenDock.FirstFrame.{pid}.{seq}")
}

pub fn mapped_event_name(pid: u32, seq: u32) -> String {
    format!("Local\\LumenDock.Mapped.{pid}.{seq}")
}

pub fn done_event_name(pid: u32, seq: u32) -> String {
    format!("Local\\LumenDock.Done.{pid}.{seq}")
}

pub fn uncloak_event_name(pid: u32, seq: u32) -> String {
    format!("Local\\LumenDock.Uncloak.{pid}.{seq}")
}

pub fn uncloaked_event_name(pid: u32, seq: u32) -> String {
    format!("Local\\LumenDock.Uncloaked.{pid}.{seq}")
}

//! Lock-free Win32 double-buffered Seqlock shared memory IPC for Kestrel tracking frames.

use crate::{KestrelFrame, KESTREL_MAGIC, KESTREL_PROTO_VERSION};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::Threading::GetCurrentProcessId;

pub const DEFAULT_CHANNEL_NAME: &str = "Local\\KestrelTrack_v1";

#[repr(C)]
struct SharedHeader {
    magic: u32,
    version: u32,
    seq: AtomicU64,
    active_slot: AtomicU32,
    publisher_pid: AtomicU32,
    slots: [KestrelFrame; 2],
}

fn format_channel_name(channel: Option<&str>) -> String {
    match channel {
        None | Some("") => DEFAULT_CHANNEL_NAME.to_string(),
        Some(c) if c.starts_with("Local\\") || c.starts_with("Global\\") => c.to_string(),
        Some(c) => {
            let safe: String = c
                .chars()
                .map(|ch| {
                    if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                        ch
                    } else {
                        '_'
                    }
                })
                .collect();
            format!("{DEFAULT_CHANNEL_NAME}_{safe}")
        }
    }
}

fn wide_nul(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub struct SharedPublisher {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    channel: String,
}

// SAFETY: Access to the mapped region is coordinated via atomic Seqlock fields.
unsafe impl Send for SharedPublisher {}
unsafe impl Sync for SharedPublisher {}

impl SharedPublisher {
    pub fn create(channel: Option<&str>) -> Result<Self, String> {
        let name = format_channel_name(channel);
        let name_w = wide_nul(&name);
        let size = std::mem::size_of::<SharedHeader>();
        let size_hi = ((size as u64) >> 32) as u32;
        let size_lo = (size as u64 & 0xFFFF_FFFF) as u32;

        unsafe {
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                size_hi,
                size_lo,
                PCWSTR(name_w.as_ptr()),
            )
            .map_err(|e| format!("CreateFileMappingW({name}) failed: {e}"))?;

            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, size);
            if view.Value.is_null() {
                let _ = CloseHandle(handle);
                return Err(format!("MapViewOfFile({name}) returned null"));
            }

            let hdr = &mut *(view.Value as *mut SharedHeader);
            if hdr.magic != KESTREL_MAGIC || hdr.version != KESTREL_PROTO_VERSION {
                std::ptr::write_bytes(view.Value as *mut u8, 0, size);
                hdr.magic = KESTREL_MAGIC;
                hdr.version = KESTREL_PROTO_VERSION;
                hdr.seq = AtomicU64::new(0);
                hdr.active_slot = AtomicU32::new(0);
            }
            hdr.publisher_pid
                .store(GetCurrentProcessId(), Ordering::Release);

            Ok(Self {
                handle,
                view,
                channel: name,
            })
        }
    }

    pub fn channel_name(&self) -> &str {
        &self.channel
    }

    pub fn publish(&self, frame: &KestrelFrame) {
        unsafe {
            let hdr = &mut *(self.view.Value as *mut SharedHeader);
            let cur_slot = hdr.active_slot.load(Ordering::Relaxed);
            let next_slot = (cur_slot ^ 1) as usize;

            // Mark write in progress (odd seq).
            let seq = hdr.seq.load(Ordering::Relaxed);
            hdr.seq.store(seq | 1, Ordering::Release);
            fence(Ordering::Release);

            std::ptr::write_volatile(&mut hdr.slots[next_slot], *frame);
            fence(Ordering::Release);

            hdr.active_slot.store(next_slot as u32, Ordering::Release);
            hdr.seq.store((seq & !1).wrapping_add(2), Ordering::Release);
        }
    }
}

impl Drop for SharedPublisher {
    fn drop(&mut self) {
        unsafe {
            if !self.view.Value.is_null() {
                let hdr = &*(self.view.Value as *const SharedHeader);
                if hdr.publisher_pid.load(Ordering::Relaxed) == GetCurrentProcessId() {
                    hdr.publisher_pid.store(0, Ordering::Release);
                }
                let _ = UnmapViewOfFile(self.view);
            }
            if !self.handle.is_invalid() {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollResult {
    Disconnected,
    NoNewFrame,
    Updated,
}

pub struct SharedSubscriber {
    channel: String,
    handle: Option<HANDLE>,
    view: Option<MEMORY_MAPPED_VIEW_ADDRESS>,
    last_seq: u64,
}

unsafe impl Send for SharedSubscriber {}
unsafe impl Sync for SharedSubscriber {}

impl SharedSubscriber {
    pub fn new(channel: Option<&str>) -> Self {
        Self {
            channel: format_channel_name(channel),
            handle: None,
            view: None,
            last_seq: 0,
        }
    }

    pub fn channel_name(&self) -> &str {
        &self.channel
    }

    fn disconnect_inner(&mut self) {
        unsafe {
            if let Some(view) = self.view.take() {
                let _ = UnmapViewOfFile(view);
            }
            if let Some(handle) = self.handle.take() {
                let _ = CloseHandle(handle);
            }
        }
        self.last_seq = 0;
    }

    fn ensure_connected(&mut self) -> bool {
        if self.view.is_some() {
            return true;
        }
        let name_w = wide_nul(&self.channel);
        let size = std::mem::size_of::<SharedHeader>();
        unsafe {
            let Ok(handle) = OpenFileMappingW(FILE_MAP_READ.0, false, PCWSTR(name_w.as_ptr()))
            else {
                return false;
            };
            let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, size);
            if view.Value.is_null() {
                let _ = CloseHandle(handle);
                return false;
            }
            let hdr = &*(view.Value as *const SharedHeader);
            if hdr.magic != KESTREL_MAGIC || hdr.version != KESTREL_PROTO_VERSION {
                let _ = UnmapViewOfFile(view);
                let _ = CloseHandle(handle);
                return false;
            }
            self.handle = Some(handle);
            self.view = Some(view);
            true
        }
    }

    pub fn poll(&mut self, out: &mut KestrelFrame) -> PollResult {
        if !self.ensure_connected() {
            return PollResult::Disconnected;
        }
        let Some(view) = self.view else {
            return PollResult::Disconnected;
        };

        unsafe {
            let hdr = &*(view.Value as *const SharedHeader);
            if hdr.magic != KESTREL_MAGIC || hdr.version != KESTREL_PROTO_VERSION {
                self.disconnect_inner();
                return PollResult::Disconnected;
            }
            if hdr.publisher_pid.load(Ordering::Acquire) == 0 {
                return PollResult::Disconnected;
            }

            for _ in 0..8 {
                let s1 = hdr.seq.load(Ordering::Acquire);
                if (s1 & 1) != 0 {
                    std::hint::spin_loop();
                    continue;
                }
                if s1 == 0 || s1 == self.last_seq {
                    return PollResult::NoNewFrame;
                }
                let slot = (hdr.active_slot.load(Ordering::Acquire) & 1) as usize;
                let frame = std::ptr::read_volatile(&hdr.slots[slot]);
                fence(Ordering::Acquire);
                let s2 = hdr.seq.load(Ordering::Acquire);
                if s1 == s2 && frame.version == KESTREL_PROTO_VERSION {
                    *out = frame;
                    self.last_seq = s2;
                    return PollResult::Updated;
                }
                std::hint::spin_loop();
            }
        }
        PollResult::NoNewFrame
    }
}

impl Drop for SharedSubscriber {
    fn drop(&mut self) {
        self.disconnect_inner();
    }
}

//! Clipboard access through the Win32 API.
//!
//! eframe/egui-winit's clipboard shortcuts swallow Ctrl+V even when its own
//! clipboard read fails, so the app reads/writes the clipboard itself and feeds
//! the text to egui as normal Paste/Copy events.

#![cfg(windows)]

use std::ffi::c_void;
use std::ptr;

type Handle = *mut c_void;

const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
const VK_CONTROL: i32 = 0x11;
const VK_V: i32 = 0x56;

#[link(name = "user32")]
unsafe extern "system" {
    fn OpenClipboard(owner: Handle) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn GetClipboardData(format: u32) -> Handle;
    fn SetClipboardData(format: u32, mem: Handle) -> Handle;
    fn GetAsyncKeyState(key: i32) -> i16;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
    fn GlobalLock(mem: Handle) -> *mut c_void;
    fn GlobalUnlock(mem: Handle) -> i32;
    fn GlobalSize(mem: Handle) -> usize;
}

pub fn get_text() -> Option<String> {
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return None;
        }
        let data = GetClipboardData(CF_UNICODETEXT);
        let mut out = None;
        if !data.is_null() {
            let mem = GlobalLock(data) as *const u16;
            if !mem.is_null() {
                let len = GlobalSize(data) / 2;
                let slice = std::slice::from_raw_parts(mem, len);
                let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                out = Some(String::from_utf16_lossy(&slice[..end]));
                GlobalUnlock(data);
            }
        }
        CloseClipboard();
        out
    }
}

pub fn set_text(text: &str) {
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return;
        }
        EmptyClipboard();
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * std::mem::size_of::<u16>();
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !mem.is_null() {
            let dst = GlobalLock(mem) as *mut u16;
            if !dst.is_null() {
                ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                GlobalUnlock(mem);
                SetClipboardData(CF_UNICODETEXT, mem);
            }
        }
        CloseClipboard();
    }
}

/// True once after Ctrl+V was pressed, even if egui swallowed the key event.
pub fn paste_shortcut_pressed() -> bool {
    unsafe {
        (GetAsyncKeyState(VK_CONTROL) as u16 & 0x0001) != 0
            && (GetAsyncKeyState(VK_V) as u16 & 0x0001) != 0
    }
}

//! Windows Taskbar Thumbnail Toolbar (prev / play-pause / next).
//!
//! Uses `ITaskbarList3::ThumbBarAddButtons` and handles the resulting
//! `WM_COMMAND` (`THBN_CLICKED`) notifications through a lightweight window
//! subclass. Commands are queued for `App::logic`, so they work while the
//! window is minimized and never activate, restore or focus it.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use skrifa::instance::{LocationRef, Size as FontSize};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, TRUE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, HGDIOBJ,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Shell::{
    ITaskbarList3, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_ENABLED, THBN_CLICKED, THUMBBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateIconIndirect, DefWindowProcW, DestroyIcon, GWLP_WNDPROC,
    GetWindowLongPtrW, HICON, ICONINFO, RegisterWindowMessageW, SetWindowLongPtrW, WM_COMMAND,
    WNDPROC,
};
use windows::core::{GUID, w};

const ID_PREV: u32 = 1;
const ID_TOGGLE: u32 = 2;
const ID_NEXT: u32 = 3;
const ID_LIKE: u32 = 4;
const ID_DISLIKE: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerCommand {
    Like,
    Previous,
    Toggle,
    Next,
    Dislike,
}

static COMMANDS: Mutex<VecDeque<PlayerCommand>> = Mutex::new(VecDeque::new());
static CONTEXT: Mutex<Option<egui::Context>> = Mutex::new(None);
static PREV_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
static READD_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn take_commands() -> Vec<PlayerCommand> {
    let mut queue = match COMMANDS.lock() {
        Ok(q) => q,
        Err(poisoned) => poisoned.into_inner(),
    };
    queue.drain(..).collect()
}

pub fn take_readd_request() -> bool {
    READD_REQUESTED.swap(false, Ordering::SeqCst)
}

fn wake_context() {
    if let Ok(slot) = CONTEXT.lock()
        && let Some(ctx) = slot.as_ref()
    {
        ctx.request_repaint();
    }
}

unsafe extern "system" fn taskbar_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let created_msg = TASKBAR_CREATED_MSG.load(Ordering::SeqCst);
    if created_msg != 0 && msg == created_msg {
        READD_REQUESTED.store(true, Ordering::SeqCst);
        wake_context();
        return LRESULT(0);
    }
    if msg == WM_COMMAND {
        let id = (wparam.0 & 0xffff) as u32;
        let code = ((wparam.0 >> 16) & 0xffff) as u32;
        if code == THBN_CLICKED {
            let command = match id {
                ID_PREV => Some(PlayerCommand::Previous),
                ID_TOGGLE => Some(PlayerCommand::Toggle),
                ID_NEXT => Some(PlayerCommand::Next),
                ID_LIKE => Some(PlayerCommand::Like),
                ID_DISLIKE => Some(PlayerCommand::Dislike),
                _ => None,
            };
            if let Some(command) = command {
                if let Ok(mut queue) = COMMANDS.lock() {
                    queue.push_back(command);
                }
                wake_context();
                return LRESULT(0);
            }
        }
    }
    let prev = PREV_WNDPROC.load(Ordering::SeqCst);
    if prev != 0 {
        // SAFETY: prev is the non-null original WNDPROC saved at installation.
        let proc: WNDPROC = unsafe { std::mem::transmute(prev) };
        return unsafe { CallWindowProcW(proc, hwnd, msg, wparam, lparam) };
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

pub struct TaskbarButtons {
    taskbar: ITaskbarList3,
    hwnd: HWND,
    like_icon: HICON,
    like_active_icon: HICON,
    prev_icon: HICON,
    play_icon: HICON,
    pause_icon: HICON,
    next_icon: HICON,
    dislike_icon: HICON,
    dislike_active_icon: HICON,
    playing: bool,
    liked: bool,
    disliked: bool,
    ready: bool,
}

impl TaskbarButtons {
    pub fn install<H: HasWindowHandle>(provider: &H, ctx: &egui::Context) -> Option<Self> {
        let handle = provider.window_handle().ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        let hwnd = HWND(win32.hwnd.get() as *mut c_void);
        match unsafe { Self::install_hwnd(hwnd, ctx) } {
            Ok(buttons) => Some(buttons),
            Err(e) => {
                eprintln!("taskbar thumbnail toolbar unavailable: {e}");
                None
            }
        }
    }

    unsafe fn install_hwnd(hwnd: HWND, ctx: &egui::Context) -> windows::core::Result<Self> {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let clsid = GUID::from_u128(0x56fdf344_fd6d_11d0_958a_006097c9a090);
        let taskbar: ITaskbarList3 =
            unsafe { CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER) }?;
        unsafe { taskbar.HrInit()? };

        let like_icon = make_icon(crate::icons::HEART, ICON_COLOR, false)?;
        let like_active_icon = make_icon(crate::icons::HEART, ICON_ACTIVE_LIKE, true)?;
        let prev_icon = make_icon(crate::icons::SKIP_BACK, ICON_COLOR, false)?;
        let play_icon = make_icon(crate::icons::PLAY, ICON_COLOR, false)?;
        let pause_icon = make_icon(crate::icons::PAUSE, ICON_COLOR, false)?;
        let next_icon = make_icon(crate::icons::SKIP_FORWARD, ICON_COLOR, false)?;
        let dislike_icon = make_icon(crate::icons::THUMBS_DOWN, ICON_COLOR, false)?;
        let dislike_active_icon = make_icon(crate::icons::THUMBS_DOWN, ICON_ACTIVE_DISLIKE, true)?;

        let previous_wndproc = unsafe { GetWindowLongPtrW(hwnd, GWLP_WNDPROC) };
        if previous_wndproc == 0 {
            unsafe {
                let _ = DestroyIcon(like_icon);
                let _ = DestroyIcon(like_active_icon);
                let _ = DestroyIcon(prev_icon);
                let _ = DestroyIcon(play_icon);
                let _ = DestroyIcon(pause_icon);
                let _ = DestroyIcon(next_icon);
                let _ = DestroyIcon(dislike_icon);
                let _ = DestroyIcon(dislike_active_icon);
            }
            return Err(windows::core::Error::from_thread());
        }
        let created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) };
        if created_msg == 0 {
            unsafe {
                let _ = DestroyIcon(like_icon);
                let _ = DestroyIcon(like_active_icon);
                let _ = DestroyIcon(prev_icon);
                let _ = DestroyIcon(play_icon);
                let _ = DestroyIcon(pause_icon);
                let _ = DestroyIcon(next_icon);
                let _ = DestroyIcon(dislike_icon);
                let _ = DestroyIcon(dislike_active_icon);
            }
            return Err(windows::core::Error::from_thread());
        }
        TASKBAR_CREATED_MSG.store(created_msg, Ordering::SeqCst);
        PREV_WNDPROC.store(previous_wndproc, Ordering::SeqCst);
        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_WNDPROC,
                taskbar_wndproc as *const () as usize as isize,
            );
        }
        if let Ok(mut slot) = CONTEXT.lock() {
            *slot = Some(ctx.clone());
        }

        // The taskbar button does not exist yet during App::new. Per the
        // ITaskbarList3 contract we must NOT call any taskbar-list method until
        // TaskbarButtonCreated arrives; calling ThumbBarAddButtons too early
        // returns S_OK but the buttons are silently dropped.
        Ok(Self {
            taskbar,
            hwnd,
            like_icon,
            like_active_icon,
            prev_icon,
            play_icon,
            pause_icon,
            next_icon,
            dislike_icon,
            dislike_active_icon,
            playing: false,
            liked: false,
            disliked: false,
            ready: false,
        })
    }

    pub fn refresh_buttons(&mut self) -> windows::core::Result<()> {
        let toggle_icon = if self.playing {
            self.pause_icon
        } else {
            self.play_icon
        };
        let buttons = [
            thumb_button(
                ID_LIKE,
                if self.liked {
                    self.like_active_icon
                } else {
                    self.like_icon
                },
                like_tip(self.liked),
            ),
            thumb_button(ID_PREV, self.prev_icon, "Предыдущий трек"),
            thumb_button(ID_TOGGLE, toggle_icon, toggle_tip(self.playing)),
            thumb_button(ID_NEXT, self.next_icon, "Следующий трек"),
            thumb_button(
                ID_DISLIKE,
                if self.disliked {
                    self.dislike_active_icon
                } else {
                    self.dislike_icon
                },
                dislike_tip(self.disliked),
            ),
        ];
        let result = unsafe { self.taskbar.ThumbBarAddButtons(self.hwnd, &buttons) };
        if result.is_ok() {
            self.ready = true;
        }
        result
    }

    pub fn set_playing(&mut self, playing: bool) {
        if self.playing == playing {
            return;
        }
        self.playing = playing;
        let icon = if playing {
            self.pause_icon
        } else {
            self.play_icon
        };
        if !self.ready {
            return;
        }
        let button = thumb_button(ID_TOGGLE, icon, toggle_tip(playing));
        let _ = unsafe { self.taskbar.ThumbBarUpdateButtons(self.hwnd, &[button]) };
    }

    pub fn set_liked(&mut self, liked: bool) {
        if self.liked == liked {
            return;
        }
        self.liked = liked;
        if !self.ready {
            return;
        }
        let icon = if liked {
            self.like_active_icon
        } else {
            self.like_icon
        };
        let button = thumb_button(ID_LIKE, icon, like_tip(liked));
        let _ = unsafe { self.taskbar.ThumbBarUpdateButtons(self.hwnd, &[button]) };
    }

    pub fn set_disliked(&mut self, disliked: bool) {
        if self.disliked == disliked {
            return;
        }
        self.disliked = disliked;
        if !self.ready {
            return;
        }
        let icon = if disliked {
            self.dislike_active_icon
        } else {
            self.dislike_icon
        };
        let button = thumb_button(ID_DISLIKE, icon, dislike_tip(disliked));
        let _ = unsafe { self.taskbar.ThumbBarUpdateButtons(self.hwnd, &[button]) };
    }
}

impl Drop for TaskbarButtons {
    fn drop(&mut self) {
        unsafe {
            let prev = PREV_WNDPROC.swap(0, Ordering::SeqCst);
            if prev != 0 && !self.hwnd.is_invalid() {
                SetWindowLongPtrW(self.hwnd, GWLP_WNDPROC, prev);
            }
            let _ = DestroyIcon(self.like_icon);
            let _ = DestroyIcon(self.like_active_icon);
            let _ = DestroyIcon(self.prev_icon);
            let _ = DestroyIcon(self.play_icon);
            let _ = DestroyIcon(self.pause_icon);
            let _ = DestroyIcon(self.next_icon);
            let _ = DestroyIcon(self.dislike_icon);
            let _ = DestroyIcon(self.dislike_active_icon);
        }
    }
}

fn toggle_tip(playing: bool) -> &'static str {
    if playing {
        "Пауза"
    } else {
        "Воспроизвести"
    }
}

fn like_tip(liked: bool) -> &'static str {
    if liked {
        "Убрать лайк"
    } else {
        "Нравится"
    }
}

fn dislike_tip(disliked: bool) -> &'static str {
    if disliked {
        "Убрать дизлайк"
    } else {
        "Не рекомендовать"
    }
}

fn thumb_button(id: u32, icon: HICON, tip: &str) -> THUMBBUTTON {
    let mut sz_tip = [0u16; 260];
    for (dst, ch) in tip.encode_utf16().take(259).enumerate() {
        sz_tip[dst] = ch;
    }
    THUMBBUTTON {
        dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
        iId: id,
        iBitmap: 0,
        hIcon: icon,
        szTip: sz_tip,
        dwFlags: THBF_ENABLED,
    }
}

const PHOSPHOR_TTF: &[u8] = include_bytes!("../assets/fonts/Phosphor.ttf");
const ICON_SIZE: i32 = 32;
const ICON_SUPERSAMPLE: u32 = 8;
const ICON_PADDING: f32 = 3.0;
const ICON_COLOR: [u8; 3] = [244, 244, 245];
const ICON_ACTIVE_LIKE: [u8; 3] = [255, 85, 0];
const ICON_ACTIVE_DISLIKE: [u8; 3] = [255, 107, 107];

struct PathPen {
    contours: Vec<Vec<(f32, f32)>>,
    current: Vec<(f32, f32)>,
    start: Option<(f32, f32)>,
    last: Option<(f32, f32)>,
}

impl PathPen {
    fn new() -> Self {
        Self {
            contours: Vec::new(),
            current: Vec::new(),
            start: None,
            last: None,
        }
    }

    fn finish_contour(&mut self) {
        if self.current.len() >= 3 {
            let contour = std::mem::take(&mut self.current);
            self.contours.push(contour);
        } else {
            self.current.clear();
        }
        self.start = None;
        self.last = None;
    }

    fn push(&mut self, x: f32, y: f32) {
        self.current.push((x, y));
        self.last = Some((x, y));
    }
}

impl OutlinePen for PathPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.finish_contour();
        self.start = Some((x, y));
        self.last = Some((x, y));
        self.current.push((x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(x, y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let Some((x0, y0)) = self.last else {
            self.push(x, y);
            return;
        };
        const STEPS: usize = 16;
        for i in 1..=STEPS {
            let t = i as f32 / STEPS as f32;
            let mt = 1.0 - t;
            let px = mt * mt * x0 + 2.0 * mt * t * cx + t * t * x;
            let py = mt * mt * y0 + 2.0 * mt * t * cy + t * t * y;
            self.push(px, py);
        }
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let Some((x0, y0)) = self.last else {
            self.push(x, y);
            return;
        };
        const STEPS: usize = 24;
        for i in 1..=STEPS {
            let t = i as f32 / STEPS as f32;
            let mt = 1.0 - t;
            let px = mt * mt * mt * x0
                + 3.0 * mt * mt * t * cx0
                + 3.0 * mt * t * t * cx1
                + t * t * t * x;
            let py = mt * mt * mt * y0
                + 3.0 * mt * mt * t * cy0
                + 3.0 * mt * t * t * cy1
                + t * t * t * y;
            self.push(px, py);
        }
    }

    fn close(&mut self) {
        if let Some(start) = self.start {
            self.push(start.0, start.1);
        }
        self.finish_contour();
    }
}

/// Rasterizes a Phosphor icon codepoint into a SIZE x SIZE alpha mask.
/// When `filled` is set, only outer contours are filled (ignoring holes),
/// which gives a solid active-state icon (e.g. filled heart).
fn render_icon_alpha(icon: &str, filled: bool) -> Option<Vec<u8>> {
    let ch = icon.chars().next()?;
    let font = FontRef::new(PHOSPHOR_TTF).ok()?;
    let glyph_id = font.charmap().map(ch)?;
    let outlines = font.outline_glyphs();
    let glyph = outlines.get(glyph_id)?;
    let settings = DrawSettings::unhinted(FontSize::new(64.0), LocationRef::default());
    let mut pen = PathPen::new();
    glyph.draw(settings, &mut pen).ok()?;
    pen.finish_contour();
    if pen.contours.is_empty() {
        return None;
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for contour in &pen.contours {
        for &(x, y) in contour {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }
    let width = (max_x - min_x).max(f32::EPSILON);
    let height = (max_y - min_y).max(f32::EPSILON);
    let target = ICON_SIZE as f32 - 2.0 * ICON_PADDING;
    let scale = (target / width).min(target / height);
    let offset_x = (ICON_SIZE as f32 - width * scale) * 0.5;
    let offset_y = (ICON_SIZE as f32 - height * scale) * 0.5;

    let polygons: Vec<(Vec<(f32, f32)>, bool)> = pen
        .contours
        .iter()
        .map(|contour| {
            let area = signed_area(contour);
            let pts = contour
                .iter()
                .map(|&(x, y)| {
                    (
                        offset_x + (x - min_x) * scale,
                        ICON_SIZE as f32 - offset_y - (y - min_y) * scale,
                    )
                })
                .collect();
            (pts, area < 0.0)
        })
        .collect();

    let size = ICON_SIZE as usize;
    let samples = (ICON_SUPERSAMPLE * ICON_SUPERSAMPLE) as u32;
    let mut alpha = vec![0u8; size * size];
    for py in 0..size {
        for px in 0..size {
            let mut hits = 0u32;
            for sy in 0..ICON_SUPERSAMPLE {
                let y = py as f32 + (sy as f32 + 0.5) / ICON_SUPERSAMPLE as f32;
                for sx in 0..ICON_SUPERSAMPLE {
                    let x = px as f32 + (sx as f32 + 0.5) / ICON_SUPERSAMPLE as f32;
                    if point_inside(&polygons, x, y, filled) {
                        hits += 1;
                    }
                }
            }
            alpha[py * size + px] = (hits * 255 / samples) as u8;
        }
    }
    Some(alpha)
}

fn signed_area(contour: &[(f32, f32)]) -> f32 {
    let mut area = 0.0;
    for i in 0..contour.len() {
        let (x1, y1) = contour[i];
        let (x2, y2) = contour[(i + 1) % contour.len()];
        area += x1 * y2 - x2 * y1;
    }
    area * 0.5
}

fn point_inside(polygons: &[(Vec<(f32, f32)>, bool)], x: f32, y: f32, filled: bool) -> bool {
    let mut winding = 0i32;
    for (polygon, is_hole) in polygons {
        if filled && *is_hole {
            continue;
        }
        let n = polygon.len();
        if n < 3 {
            continue;
        }
        for i in 0..n {
            let (x1, y1) = polygon[i];
            let (x2, y2) = polygon[(i + 1) % n];
            let cross = (x2 - x1) * (y - y1) - (x - x1) * (y2 - y1);
            if y1 <= y {
                if y2 > y && cross > 0.0 {
                    winding += 1;
                }
            } else if y2 <= y && cross < 0.0 {
                winding -= 1;
            }
        }
    }
    winding != 0
}

fn make_icon(icon: &str, rgb: [u8; 3], filled: bool) -> windows::core::Result<HICON> {
    let alpha =
        render_icon_alpha(icon, filled).ok_or_else(|| windows::core::Error::from(E_FAIL))?;
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: ICON_SIZE,
        biHeight: ICON_SIZE,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: (ICON_SIZE * ICON_SIZE * 4) as u32,
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    let color = unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)? };
    if bits.is_null() {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(color.0));
        }
        return Err(windows::core::Error::from_thread());
    }
    let pixels = bits as *mut u8;
    let size = ICON_SIZE as usize;
    for y in 0..size {
        for x in 0..size {
            let alpha = alpha[y * size + x];
            let dy = size - 1 - y;
            let offset = (dy * size + x) * 4;
            let a = alpha as u32;
            let b = (rgb[2] as u32 * a / 255) as u8;
            let g = (rgb[1] as u32 * a / 255) as u8;
            let r = (rgb[0] as u32 * a / 255) as u8;
            unsafe {
                *pixels.add(offset) = b;
                *pixels.add(offset + 1) = g;
                *pixels.add(offset + 2) = r;
                *pixels.add(offset + 3) = alpha;
            }
        }
    }
    let zeros = [0u8; (ICON_SIZE * 4) as usize];
    let mask = unsafe {
        CreateBitmap(
            ICON_SIZE,
            ICON_SIZE,
            1,
            1,
            Some(zeros.as_ptr() as *const c_void),
        )
    };
    if mask.is_invalid() {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(color.0));
        }
        return Err(windows::core::Error::from_thread());
    }
    let info = ICONINFO {
        fIcon: TRUE,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    let icon = unsafe { CreateIconIndirect(&info) };
    unsafe {
        let _ = DeleteObject(HGDIOBJ(color.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
    }
    icon
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phosphor_icons_render_distinct_alpha_masks() {
        let icons = [
            crate::icons::HEART,
            crate::icons::SKIP_BACK,
            crate::icons::PLAY,
            crate::icons::PAUSE,
            crate::icons::SKIP_FORWARD,
            crate::icons::THUMBS_DOWN,
        ];
        let mut sums = Vec::new();
        for icon in icons {
            let alpha = render_icon_alpha(icon, false).expect("icon glyph");
            let sum: u32 = alpha.iter().map(|&a| a as u32).sum();
            assert!(sum > 500, "icon {icon:?} rendered empty ({sum})");
            assert!(alpha.iter().any(|&a| a == 255));
            sums.push(sum);
        }
        sums.sort_unstable();
        sums.dedup();
        assert_eq!(sums.len(), icons.len());
    }

    #[test]
    fn filled_active_icons_are_solid() {
        for icon in [crate::icons::HEART, crate::icons::THUMBS_DOWN] {
            let outline = render_icon_alpha(icon, false).expect("outline glyph");
            let filled = render_icon_alpha(icon, true).expect("filled glyph");
            let outline_sum: u32 = outline.iter().map(|&a| a as u32).sum();
            let filled_sum: u32 = filled.iter().map(|&a| a as u32).sum();
            assert!(filled_sum > outline_sum, "filled icon should be denser");
            assert!(filled.iter().any(|&a| a == 255));
        }
    }

    #[test]
    fn state_tooltips_reflect_like_and_dislike() {
        assert_eq!(like_tip(false), "Нравится");
        assert_eq!(like_tip(true), "Убрать лайк");
        assert_eq!(dislike_tip(false), "Не рекомендовать");
        assert_eq!(dislike_tip(true), "Убрать дизлайк");
    }

    #[test]
    fn thumbnail_click_queues_command() {
        let _ = take_commands();
        for (id, expected) in [
            (ID_LIKE, PlayerCommand::Like),
            (ID_PREV, PlayerCommand::Previous),
            (ID_TOGGLE, PlayerCommand::Toggle),
            (ID_NEXT, PlayerCommand::Next),
            (ID_DISLIKE, PlayerCommand::Dislike),
        ] {
            let wparam = WPARAM(((THBN_CLICKED as usize) << 16) | id as usize);
            let result = unsafe {
                taskbar_wndproc(HWND(std::ptr::null_mut()), WM_COMMAND, wparam, LPARAM(0))
            };
            assert_eq!(result.0, 0);
            assert_eq!(take_commands(), vec![expected]);
        }
    }
}

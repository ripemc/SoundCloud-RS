//! Read-only, on-demand fallback faces. One mapping per file across all weights.
use egui::epaint::text::{FallbackRequest, FontData, FontInsert, FontProvider};
use skrifa::MetadataProvider;
use std::{
    fs::File,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    sync::{Arc, OnceLock},
};
use windows_sys::Win32::{Foundation::CloseHandle, System::Memory::*};

const FILES: [(&str, u32); 9] = [
    ("segoeui.ttf", 0),
    ("arial.ttf", 0),
    ("seguisym.ttf", 0),
    ("seguiemj.ttf", 0),
    ("seguihis.ttf", 0),
    ("cambria.ttc", 1),
    ("times.ttf", 0),
    ("msgothic.ttc", 0),
    ("YuGothR.ttc", 0),
];

struct FontMap {
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
    _file: File,
}
// SAFETY: the view is read-only and the file handle excludes writers for the
// entire lifetime of the mapping. Only shared slices are exposed.
unsafe impl Send for FontMap {}
unsafe impl Sync for FontMap {}
impl FontMap {
    fn open(path: &Path) -> Option<Self> {
        // FILE_SHARE_READ | FILE_SHARE_DELETE permits Windows to replace fonts.
        let file = File::options()
            .read(true)
            .share_mode(1 | 4)
            .open(path)
            .ok()?;
        let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
        if len == 0 || len > isize::MAX as usize {
            return None;
        }
        // SAFETY: valid read handle, map exactly the file length. The view
        // retains the section after the temporary mapping handle is closed.
        unsafe {
            let section = CreateFileMappingW(
                file.as_raw_handle(),
                std::ptr::null(),
                PAGE_READONLY,
                0,
                0,
                std::ptr::null(),
            );
            if section.is_null() {
                return None;
            }
            let view = MapViewOfFile(section, FILE_MAP_READ, 0, 0, len);
            CloseHandle(section);
            if view.Value.is_null() {
                return None;
            }
            Some(Self {
                view,
                len,
                _file: file,
            })
        }
    }
}
impl AsRef<[u8]> for FontMap {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: this borrow cannot outlive the mapped region.
        unsafe { std::slice::from_raw_parts(self.view.Value.cast(), self.len) }
    }
}
impl Drop for FontMap {
    fn drop(&mut self) {
        // SAFETY: each successful mapping is owned by a single FontMap.
        unsafe {
            UnmapViewOfFile(self.view);
        }
    }
}

#[derive(Default)]
pub(super) struct WindowsFonts {
    faces: [OnceLock<Option<FontData>>; FILES.len()],
}
impl FontProvider for WindowsFonts {
    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let c = request.cluster.chars().next()?;
        for (slot, (name, index)) in self.faces.iter().zip(FILES) {
            let Some(data) = slot.get_or_init(|| {
                let root = std::env::var_os("WINDIR")?;
                let file = FontMap::open(&Path::new(&root).join("Fonts").join(name))?;
                let mut data = FontData::from_blob(Arc::new(file), index);
                data.tweak.scale = 0.96;
                Some(data)
            }) else {
                continue;
            };
            if let Ok(font) = skrifa::FontRef::from_index(data.bytes(), index)
                && font.charmap().map(c).is_some()
            {
                return Some(FontInsert::new(name, data.clone(), vec![]));
            }
        }
        None
    }
}
#[test]
fn normal_titles_use_only_bundled_fonts() {
    let provider = Arc::new(WindowsFonts::default());

    let mut fonts = egui::FontDefinitions::empty();
    fonts.font_data.insert(
        "basic".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../assets/fonts/GolosText-Regular.ttf"
        ))),
    );
    fonts
        .families
        .insert(egui::FontFamily::Proportional, vec!["basic".into()]);
    let ctx = egui::Context::default();
    ctx.set_fonts(fonts);
    ctx.add_font_provider(provider.clone());
    let _ = ctx.run_pass(Default::default(), |ctx| {
        ctx.fonts_mut(|f| {
            let font = egui::FontId::proportional(14.);
            assert!(f.has_glyphs(&font, "Название — Artist 2026"));
            assert!(provider.faces.iter().all(|face| face.get().is_none()));
            assert!(f.has_glyph(&font, '𝖅'));
            assert!(provider.faces.iter().any(|face| face.get().is_some()));
        });
    });
}

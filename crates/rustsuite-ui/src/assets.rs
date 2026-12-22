//! The asset source: the glyph SVGs this crate draws, the window icon PNGs, and gpui-kit's own
//! icons for the rest.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

use gpui_kit::{AssetSource, Result, SharedString};
use parking_lot::RwLock;

pub struct Assets;

/// Each distinct glyph shape is registered once and lives for the process (a few hundred at most).
static GENERATED: LazyLock<RwLock<HashMap<SharedString, &'static [u8]>>> = LazyLock::new(Default::default);

pub(crate) const APP_ICONS: &[(u32, &str, &[u8])] = &[
    (16, "rustsuite/icons/rustsuite_16.png", include_bytes!("../assets/icons/rustsuite_16.png")),
    (24, "rustsuite/icons/rustsuite_24.png", include_bytes!("../assets/icons/rustsuite_24.png")),
    (32, "rustsuite/icons/rustsuite_32.png", include_bytes!("../assets/icons/rustsuite_32.png")),
    (48, "rustsuite/icons/rustsuite_48.png", include_bytes!("../assets/icons/rustsuite_48.png")),
    (64, "rustsuite/icons/rustsuite_64.png", include_bytes!("../assets/icons/rustsuite_64.png")),
    (128, "rustsuite/icons/rustsuite_128.png", include_bytes!("../assets/icons/rustsuite_128.png")),
    (256, "rustsuite/icons/rustsuite_256.png", include_bytes!("../assets/icons/rustsuite_256.png")),
];

/// The asset path of the SVG `build` draws. `key` must name everything the drawing depends on.
pub fn register_svg(key: &str, build: impl FnOnce() -> String) -> SharedString {
    let path: SharedString = format!("osg/{key}.svg").into();
    if !GENERATED.read().contains_key(&path) {
        let bytes: &'static [u8] = Box::leak(build().into_bytes().into_boxed_slice());
        GENERATED.write().entry(path.clone()).or_insert(bytes);
    }
    path
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = GENERATED.read().get(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some((_, _, bytes)) = APP_ICONS.iter().find(|(_, p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

//! The application window icon, compiled in from the PNGs `tools/render-icons.sh` draws.

use std::sync::Arc;

use crate::assets::APP_ICONS;

/// The largest raster, which X11 takes; elsewhere the bundle's icon is shown.
pub fn window_icon() -> Option<Arc<image::RgbaImage>> {
    let (_, _, bytes) = APP_ICONS[APP_ICONS.len() - 1];
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok().map(|i| Arc::new(i.to_rgba8()))
}

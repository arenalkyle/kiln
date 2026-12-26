//! Pictures (41.1): a File tab's image and the images of formatted markdown. Files are read and
//! decoded off the UI thread, within [`MAX_BYTES`] and [`MAX_PIXELS`]. Nothing here touches the
//! network: see [`local_image`] and [`check_svg`].

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;
use std::time::{Duration, Instant};

use data_url::DataUrl;
use gpui::{
    AnyElement, App, Bounds, Corners, Global, IntoElement, Pixels, RenderImage, RenderOnce,
    SvgRenderer, Window, canvas, div, fill, img, point, prelude::*, px, size,
};
use gpui_component::ActiveTheme;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use kiln_core::workdoc::{Stamp, stamp_of};

pub const MAX_BYTES: u64 = 50_000_000;
pub const MAX_PIXELS: u64 = 100_000_000;
/// The longest side of a texture: larger pictures are scaled down to be drawn.
const MAX_SIDE: u32 = 8192;
const POLL: Duration = Duration::from_millis(500);
/// Decoded pixels kept for markdown images. Over it, those not drawn lately are dropped.
const CACHE_BYTES: usize = 512 << 20;

#[derive(Clone)]
pub struct Picture {
    pub data: Arc<RenderImage>,
    /// The size in the file, which `data` may be smaller or larger than.
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub format: &'static str,
    pub transparent: bool,
}

impl Picture {
    /// "PNG · 800×600 · 12 KB", for the header.
    pub fn summary(&self) -> String {
        let size = if self.bytes < 1_000_000 {
            format!("{} KB", self.bytes.div_ceil(1000))
        } else {
            format!("{:.1} MB", self.bytes as f64 / 1_000_000.0)
        };
        format!(
            "{} \u{b7} {}\u{d7}{} \u{b7} {size}",
            self.format, self.width, self.height
        )
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .map_or_else(String::new, |e| e.to_string_lossy().to_ascii_lowercase())
}

pub fn is_svg(path: &Path) -> bool {
    extension(path) == "svg"
}

/// A picture that is not text.
pub fn is_raster(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
    )
}

fn check_bytes(len: u64) -> Result<(), String> {
    if len > MAX_BYTES {
        return Err(format!(
            "This image is too large to show ({:.1} MB; the limit is 50 MB).",
            len as f64 / 1_000_000.0
        ));
    }
    Ok(())
}

fn check_pixels(width: u32, height: u32) -> Result<(), String> {
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!(
            "This image is too large to show ({width}\u{d7}{height}; the limit is 100 megapixels)."
        ));
    }
    Ok(())
}

fn broken(why: impl std::fmt::Display) -> String {
    format!("This image could not be read: {why}")
}

/// Whether `path` is on a server or a device, not on a local drive.
fn is_remote(path: &Path) -> bool {
    matches!(
        path.components().next(),
        Some(Component::Prefix(p))
            if !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    )
}

/// `path` with its links resolved one by one, so that none is followed to a server or a device.
fn followable(path: &Path) -> Option<PathBuf> {
    let mut path = path.to_path_buf();
    'links: for _ in 0..8 {
        let mut at = PathBuf::new();
        let mut parts = path.components();
        while let Some(part) = parts.next() {
            at.push(part);
            if !matches!(part, Component::Normal(_))
                || !std::fs::symlink_metadata(&at).ok()?.is_symlink()
            {
                continue;
            }
            let target = std::fs::read_link(&at).ok()?;
            if is_remote(&target) {
                return None;
            }
            at.pop();
            path = at.join(target).join(parts.as_path());
            continue 'links;
        }
        return Some(at);
    }
    None
}

fn guarded_stamp(path: &Path) -> Option<Stamp> {
    followable(path).and_then(|p| stamp_of(&p))
}

/// The file a card's evidence names, when it may be shown: cards are written by agents, so only
/// a full path on a local drive. It touches no file, so a render may call it; a link to a server
/// is refused where the file is read.
pub fn card_image(path: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    (path.has_root() && !is_remote(path)).then(|| path.to_path_buf())
}

/// Reads and decodes the picture at `path`. Blocks: call it off the UI thread.
pub fn load(path: &Path, svg: &SvgRenderer) -> Result<Picture, String> {
    let path = &followable(path).ok_or_else(|| broken("no such local file"))?;
    let meta = std::fs::metadata(path).map_err(broken)?;
    if !meta.is_file() {
        return Err(broken("not a file"));
    }
    check_bytes(meta.len())?;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(broken)?;
    decode(&bytes, is_svg(path), svg)
}

/// Decodes a picture already in memory. GPUI's `img` is not given the file: it would animate
/// every frame of a GIF or WebP, with no limit on their size.
///
/// At `let drawn = data.size(0);`: Rendered at twice its size.
///
/// At `let mut picture = …`: The first frame of an animation.
///
/// At `for pixel in rgba.pixels_mut()`: `RenderImage` wants BGRA.
pub fn decode(bytes: &[u8], svg: bool, renderer: &SvgRenderer) -> Result<Picture, String> {
    check_bytes(bytes.len() as u64)?;
    let len = bytes.len() as u64;
    if svg {
        let declared = check_svg(bytes)?;
        if let Some((w, h)) = declared {
            check_pixels(w, h)?;
        }
        let data = renderer.render_single_frame(bytes, 1.0).map_err(broken)?;
        let drawn = data.size(0);
        let (width, height) = declared.unwrap_or_else(|| {
            let half = |v: i32| (u32::try_from(v).unwrap_or(0) / 2).max(1);
            (half(drawn.width.0), half(drawn.height.0))
        });
        return Ok(Picture {
            data,
            width,
            height,
            bytes: len,
            format: "SVG",
            transparent: true,
        });
    }
    let (kind, format) = match image::guess_format(bytes) {
        Ok(ImageFormat::Png) => (ImageFormat::Png, "PNG"),
        Ok(ImageFormat::Jpeg) => (ImageFormat::Jpeg, "JPEG"),
        Ok(ImageFormat::Gif) => (ImageFormat::Gif, "GIF"),
        Ok(ImageFormat::WebP) => (ImageFormat::WebP, "WebP"),
        Ok(ImageFormat::Bmp) => (ImageFormat::Bmp, "BMP"),
        _ => return Err(broken("it is not a PNG, JPEG, GIF, WebP or BMP file")),
    };
    let reader = || {
        let mut reader = ImageReader::with_format(Cursor::new(bytes), kind);
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(640 << 20);
        reader.limits(limits);
        reader
    };
    let (w, h) = reader().into_dimensions().map_err(broken)?;
    check_pixels(w, h)?;
    let mut decoder = reader().into_decoder().map_err(broken)?;
    let orientation = decoder.orientation().map_err(broken)?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(broken)?;
    picture.apply_orientation(orientation);
    let (width, height) = (picture.width(), picture.height());
    if width > MAX_SIDE || height > MAX_SIDE {
        picture = picture.thumbnail(MAX_SIDE, MAX_SIDE);
    }
    let alpha = picture.color().has_alpha();
    let mut rgba = picture.into_rgba8();
    let transparent = alpha && rgba.pixels().any(|p| p.0[3] < 255);
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Picture {
        data: Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])),
        width,
        height,
        bytes: len,
        format,
        transparent,
    })
}

/// Refuses an SVG that names another file: the renderer would read it, and a `\\server\share`
/// name goes to the network. Pictures inside it are held to [`MAX_PIXELS`] together. Returns the
/// size the SVG declares.
fn check_svg(bytes: &[u8]) -> Result<Option<(u32, u32)>, String> {
    check_nested_svg(bytes, 0, &mut 0)
}

/// At `let options = roxmltree::ParsingOptions`: As the renderer parses it, so that entities expand
/// alike.
///
/// At `let Ok(url) = DataUrl::process(href.value()) else`: Told apart as the renderer does it:
/// anything else is a file name to it.
fn check_nested_svg(
    bytes: &[u8],
    depth: u8,
    pixels: &mut u64,
) -> Result<Option<(u32, u32)>, String> {
    if depth > 3 {
        return Err(broken("too many SVGs inside one another"));
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return Err(broken("compressed SVG is not shown"));
    }
    let text = std::str::from_utf8(bytes).map_err(broken)?;
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, options).map_err(broken)?;
    let hrefs = doc
        .descendants()
        .filter(|n| matches!(n.tag_name().name(), "image" | "feImage"))
        .flat_map(|n| n.attributes())
        .filter(|a| a.name() == "href");
    for href in hrefs {
        if href.value().starts_with('#') {
            continue;
        }
        let Ok(url) = DataUrl::process(href.value()) else {
            return Err("This SVG is not shown: it links to another file.".into());
        };
        let (data, _) = url
            .decode_to_vec()
            .map_err(|_| broken("a picture inside it is damaged"))?;
        check_embedded(&data, depth, pixels)?;
    }
    let root = doc.root_element();
    let view: Vec<f64> = root
        .attribute("viewBox")
        .unwrap_or_default()
        .split([' ', ','])
        .filter_map(|v| v.parse().ok())
        .collect();
    let side = |name: &str, at: usize| {
        root.attribute(name)
            .and_then(length)
            .or_else(|| view.get(at).copied())
            .filter(|v| *v >= 0.5)
            .map(|v| v.round() as u32)
    };
    Ok(side("width", 2).zip(side("height", 3)))
}

/// Checks a picture inside an SVG, which the renderer decodes with no limit of its own.
fn check_embedded(data: &[u8], depth: u8, pixels: &mut u64) -> Result<(), String> {
    if data.is_empty() {
        return Ok(());
    }
    match image::guess_format(data) {
        Ok(
            kind @ (ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP),
        ) => {
            let (w, h) = ImageReader::with_format(Cursor::new(data), kind)
                .into_dimensions()
                .map_err(broken)?;
            *pixels = pixels.saturating_add(u64::from(w) * u64::from(h));
            if *pixels > MAX_PIXELS {
                return Err(
                    "This image is too large to show (the pictures inside it pass 100 megapixels)."
                        .into(),
                );
            }
            Ok(())
        }
        _ => check_nested_svg(data, depth + 1, pixels).map(|_| ()),
    }
}

/// An SVG length in pixels; `None` for a relative one.
fn length(v: &str) -> Option<f64> {
    let v = v.trim();
    let digits = v.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
    let scale = match &v[digits.len()..] {
        "" | "px" => 1.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "mm" => 96.0 / 25.4,
        "cm" => 96.0 / 2.54,
        "in" => 96.0,
        _ => return None,
    };
    digits.parse::<f64>().ok().map(|n| n * scale)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| s.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The file a markdown image in a document of folder `dir` names, when it may be shown: a
/// relative path to a picture inside the repository or workspace of the document (else inside
/// `dir`), with no link on the way. Anything else (a URL, a drive or `\\server` path) is turned
/// down before the file system is touched.
///
/// At `if url.starts_with(['/', '\\']) || …`: ':' is a scheme, a drive or a stream.
///
/// At `[".git", ".kiln"]`: Not `exists`, which follows a link.
///
/// At `if …`: A link could point anywhere, a server included.
pub fn local_image(url: &str, dir: &Path) -> Option<PathBuf> {
    let url = url.trim();
    let url = url.split(['#', '?']).next().unwrap_or_default();
    let url = percent_decode(url);
    if url.starts_with(['/', '\\']) || url.contains([':', '\0']) {
        return None;
    }
    let root = dir
        .ancestors()
        .find(|a| {
            [".git", ".kiln"]
                .iter()
                .any(|n| std::fs::symlink_metadata(a.join(n)).is_ok())
        })
        .unwrap_or(dir);
    let mut parts: Vec<_> = dir.strip_prefix(root).ok()?.iter().collect();
    for part in url.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name.as_ref()),
        }
    }
    let mut path = root.to_path_buf();
    for part in parts {
        path.push(part);
        if std::fs::symlink_metadata(&path).ok()?.is_symlink() {
            return None;
        }
    }
    ((is_raster(&path) || is_svg(&path)) && path.is_file()).then_some(path)
}

/// Where a picture of `w` by `h` goes in `area`: centred, scaled down to fit, never up.
pub(crate) fn fit(w: f32, h: f32, area: Bounds<Pixels>) -> Bounds<Pixels> {
    let (aw, ah) = (f32::from(area.size.width), f32::from(area.size.height));
    let scale = (aw / w).min(ah / h).clamp(0.0, 1.0);
    let (w, h) = (w * scale, h * scale);
    Bounds::new(
        area.origin + point(px((aw - w).max(0.0) / 2.0), px((ah - h).max(0.0) / 2.0)),
        size(px(w), px(h)),
    )
}

/// The picture in the space given to it, on a checked ground where it is transparent.
///
/// At `let seen = …`: Only the squares in sight: a full size picture can be far larger.
pub fn surface(picture: &Picture) -> impl IntoElement + use<> {
    let p = picture.clone();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            let at = fit(p.width as f32, p.height as f32, bounds);
            if p.transparent {
                let theme = cx.theme();
                let (light, dark) = (theme.background, theme.muted);
                window.paint_quad(fill(at, light));
                let seen = at.intersect(&window.content_mask().bounds);
                let tile = 10.0;
                let index = |v: Pixels| (f32::from(v).max(0.0) / tile) as u32;
                for row in index(seen.top() - at.top())..=index(seen.bottom() - at.top()) {
                    for col in index(seen.left() - at.left())..=index(seen.right() - at.left()) {
                        if (row + col) % 2 == 0 {
                            continue;
                        }
                        let square = Bounds::new(
                            at.origin + point(px(col as f32 * tile), px(row as f32 * tile)),
                            size(px(tile), px(tile)),
                        );
                        window.paint_quad(fill(square.intersect(&seen), dark));
                    }
                }
            }
            if let Err(e) = window.paint_image(at, at, Corners::default(), p.data.clone(), 0, false)
            {
                eprintln!("kiln: could not draw an image: {e}");
            }
        },
    )
    .size_full()
}

struct Entry {
    stamp: Option<Stamp>,
    /// A change seen once, not yet held still.
    waiting: Option<Option<Stamp>>,
    /// `None` while it loads.
    picture: Option<Result<Picture, String>>,
    used: Instant,
}

/// The markdown images of every window, by file.
#[derive(Default)]
struct Cache {
    entries: HashMap<PathBuf, Entry>,
    polling: bool,
}

impl Global for Cache {}

fn data_bytes(picture: &Picture) -> usize {
    let s = picture.data.size(0);
    (s.width.0.max(0) as usize) * (s.height.0.max(0) as usize) * 4
}

fn pixel_bytes(entry: &Entry) -> usize {
    match &entry.picture {
        Some(Ok(p)) => data_bytes(p),
        _ => 0,
    }
}

/// Loads `path` into the cache and repaints.
fn fetch(path: PathBuf, cx: &mut App) {
    let svg = cx.svg_renderer();
    cx.spawn(async move |cx| {
        let read = path.clone();
        let loaded = cx
            .background_executor()
            .spawn(async move { load(&read, &svg) })
            .await;
        cx.update(|cx| {
            let old = cx
                .default_global::<Cache>()
                .entries
                .get_mut(&path)
                .and_then(|e| e.picture.take());
            if let Some(Ok(old)) = old {
                cx.drop_image(old.data, None);
            }
            let loaded = loaded.and_then(|p| {
                if trim(data_bytes(&p), cx) {
                    Ok(p)
                } else {
                    Err("Too many images are on screen.".into())
                }
            });
            if let Some(e) = cx.default_global::<Cache>().entries.get_mut(&path) {
                e.picture = Some(loaded);
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Drops the picture of `path` from the cache, when it is not needed for a while.
pub fn release(path: &Path, cx: &mut App) {
    let entry = cx.default_global::<Cache>().entries.remove(path);
    if let Some(Ok(p)) = entry.and_then(|e| e.picture) {
        cx.drop_image(p.data, None);
    }
}

/// Whether `path` was asked for and not released (tests).
#[cfg(test)]
pub fn is_cached(path: &Path, cx: &mut App) -> bool {
    cx.default_global::<Cache>().entries.contains_key(path)
}

/// Drops pictures not drawn lately until `need` more bytes fit; false when they do not.
fn trim(need: usize, cx: &mut App) -> bool {
    let cache = cx.default_global::<Cache>();
    let mut total: usize = cache.entries.values().map(pixel_bytes).sum();
    let mut dropped = Vec::new();
    while total + need > CACHE_BYTES {
        let oldest = cache
            .entries
            .iter()
            .filter(|(_, e)| pixel_bytes(e) > 0 && e.used.elapsed() > POLL * 4)
            .min_by_key(|(_, e)| e.used)
            .map(|(path, _)| path.clone());
        let Some(entry) = oldest.and_then(|p| cache.entries.remove(&p)) else {
            break;
        };
        total -= pixel_bytes(&entry);
        if let Some(Ok(p)) = entry.picture {
            dropped.push(p.data);
        }
    }
    for data in dropped {
        cx.drop_image(data, None);
    }
    total + need <= CACHE_BYTES
}

/// Watches the files of the cached pictures: a changed one is read again, as text is (30.2).
fn poll(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(POLL).await;
            let paths: Vec<PathBuf> = cx.update(|cx| {
                cx.default_global::<Cache>()
                    .entries
                    .keys()
                    .cloned()
                    .collect()
            });
            let stamps = cx
                .background_executor()
                .spawn(async move {
                    paths
                        .into_iter()
                        .map(|p| {
                            let stamp = guarded_stamp(&p);
                            (p, stamp)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            cx.update(|cx| {
                for (path, now) in stamps {
                    let Some(e) = cx.default_global::<Cache>().entries.get_mut(&path) else {
                        continue;
                    };
                    if now == e.stamp {
                        e.waiting = None;
                    } else if e.waiting.replace(now) == Some(now) {
                        e.stamp = now;
                        fetch(path, cx);
                    }
                }
            });
        }
    })
    .detach();
}

pub(crate) fn cached(path: &Path, cx: &mut App) -> Option<Picture> {
    let cache = cx.default_global::<Cache>();
    let start_poll = !std::mem::replace(&mut cache.polling, true);
    let found = cache.entries.get_mut(path).map(|e| {
        e.used = Instant::now();
        e.picture.clone()
    });
    if start_poll {
        poll(cx);
    }
    match found {
        Some(picture) => picture?.ok(),
        None => {
            let entry = Entry {
                stamp: guarded_stamp(path),
                waiting: None,
                picture: None,
                used: Instant::now(),
            };
            cx.default_global::<Cache>()
                .entries
                .insert(path.to_path_buf(), entry);
            fetch(path.to_path_buf(), cx);
            None
        }
    }
}

/// An image alone in its paragraph: the picture, at most as wide as the column; `link` while it
/// loads and when it cannot be shown.
#[derive(IntoElement)]
pub struct MarkdownImage {
    pub path: PathBuf,
    pub link: AnyElement,
}

impl RenderOnce for MarkdownImage {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(p) = cached(&self.path, cx) else {
            return self.link;
        };
        let mut frame = div()
            .debug_selector(|| "markdown-image".into())
            .relative()
            .w_full()
            .max_w(px(p.width as f32));
        frame.style().aspect_ratio = Some(p.width as f32 / p.height as f32);
        frame
            .child(img(p.data).absolute().top_0().left_0().size_full())
            .into_any_element()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn renderer() -> SvgRenderer {
        SvgRenderer::new(Arc::new(()))
    }

    fn encoded(format: ImageFormat, w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image::RgbImage::new(w, h))
            .write_to(&mut out, format)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn every_kind_is_decoded() {
        for (format, name) in [
            (ImageFormat::Png, "PNG"),
            (ImageFormat::Jpeg, "JPEG"),
            (ImageFormat::Gif, "GIF"),
            (ImageFormat::WebP, "WebP"),
            (ImageFormat::Bmp, "BMP"),
        ] {
            let p = decode(&encoded(format, 3, 2), false, &renderer()).unwrap();
            assert_eq!((p.format, p.width, p.height), (name, 3, 2));
        }
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="20"/>"#;
        let p = decode(svg, true, &renderer()).unwrap();
        assert_eq!((p.width, p.height, p.data.size(0).width.0), (30, 20, 60));
        assert!(is_raster(Path::new("a.JPG")) && is_svg(Path::new("a.Svg")));
        assert!(!is_raster(Path::new("a.svg")) && !is_raster(Path::new("a.tiff")));
    }

    #[test]
    fn only_the_first_frame_of_a_gif_is_kept() {
        let mut bytes = Vec::new();
        let frame = || image::Frame::new(image::RgbaImage::new(2, 2));
        image::codecs::gif::GifEncoder::new(&mut bytes)
            .encode_frames([frame(), frame()])
            .unwrap();
        let p = decode(&bytes, false, &renderer()).unwrap();
        assert_eq!(p.data.frame_count(), 1);
    }

    /// At `let mut bmp = encoded(ImageFormat::Bmp, 1, 1);`: A BMP header that claims 20000 x 20000
    /// pixels and holds none of them.
    #[test]
    fn limits_are_checked_from_the_header() {
        assert!(check_bytes(MAX_BYTES).is_ok());
        assert!(check_bytes(MAX_BYTES + 1).unwrap_err().contains("50 MB"));
        assert!(check_pixels(10_000, 10_000).is_ok());
        assert!(check_pixels(10_001, 10_000).is_err());
        let mut bmp = encoded(ImageFormat::Bmp, 1, 1);
        bmp[18..22].copy_from_slice(&20_000i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&20_000i32.to_le_bytes());
        let why = decode(&bmp, false, &renderer()).err().unwrap();
        assert!(why.contains("100 megapixels"), "{why}");
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20000 20000"/>"#;
        assert!(decode(svg, true, &renderer()).is_err());
    }

    #[test]
    fn a_broken_file_is_said_to_be() {
        let png = encoded(ImageFormat::Png, 4, 4);
        for bytes in [&png[..20], b"not an image", b""] {
            let why = decode(bytes, false, &renderer()).err().unwrap();
            assert!(why.starts_with("This image could not be read"), "{why}");
        }
        assert!(decode(b"<svg", true, &renderer()).is_err());
        assert!(decode(&[0x1f, 0x8b, 0], true, &renderer()).is_err());
    }

    #[test]
    fn an_svg_that_names_another_file_is_not_rendered() {
        let svg = |body: &str| {
            format!(
                "<!DOCTYPE svg [<!ENTITY s \"&#92;&#92;\">]>\
                 <svg xmlns=\"http://www.w3.org/2000/svg\" \
                 xmlns:x=\"http://www.w3.org/1999/xlink\" width=\"4\" height=\"4\">{body}</svg>"
            )
        };
        for href in [r"\\server\share\a.png", "&s;server/a.png", "a.png", "//h/a"] {
            for body in [
                format!("<image href=\"{href}\"/>"),
                format!("<image x:href=\"{href}\"/>"),
                format!("<filter><feImage href=\"{href}\"/></filter>"),
            ] {
                assert!(check_svg(svg(&body).as_bytes()).is_err(), "{body}");
            }
        }
        let fine = svg("<a href=\"https://x.test\"><image href=\"data:image/png;base64,\"/></a>");
        assert_eq!(check_svg(fine.as_bytes()), Ok(Some((4, 4))));
    }

    #[test]
    fn pictures_inside_an_svg_are_checked() {
        let svg = |href: &str| {
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\">\
                 <image href=\"{href}\"/></svg>"
            )
        };
        let data = |mime: &str, bytes: &[u8]| {
            let body: String = bytes.iter().map(|b| format!("%{b:02x}")).collect();
            format!("data:{mime},{body}")
        };
        let small = data("image/png", &encoded(ImageFormat::Png, 2, 2));
        assert!(check_svg(svg(&small).as_bytes()).is_ok());
        let mut gif = encoded(ImageFormat::Gif, 1, 1);
        gif[6..10].copy_from_slice(&[0x30, 0x75, 0x30, 0x75]);
        let why = check_svg(svg(&data("image/gif", &gif)).as_bytes()).unwrap_err();
        assert!(why.contains("100 megapixels"), "{why}");
        let inner = svg(r"\\host.invalid\s\a.png");
        let nested = svg(&data("image/svg+xml", inner.as_bytes()));
        assert!(check_svg(nested.as_bytes()).is_err());
    }

    #[test]
    fn a_card_image_is_a_local_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::fs::canonicalize(dir.path()).unwrap().join("shot.png");
        std::fs::write(&path, "x").unwrap();
        assert_eq!(card_image(&path.to_string_lossy()), Some(path.clone()));
        let unread = path.with_file_name("not-there.png");
        assert_eq!(card_image(&unread.to_string_lossy()), Some(unread));
        for bad in [
            "",
            "shot.png",
            "file:///shot.png",
            "https://host.invalid/a.png",
        ] {
            assert_eq!(card_image(bad), None, "{bad}");
        }
        #[cfg(windows)]
        for bad in [
            r"\\host.invalid\share\a.svg",
            "//host.invalid/share/a.svg",
            r"\\?\UNC\host.invalid\share\a.svg",
            r"\\.\pipe\a.png",
            r"C:a.png",
        ] {
            assert_eq!(card_image(bad), None, "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn local_links_are_resolved_and_loops_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir(root.join("a")).unwrap();
        std::fs::write(root.join("a/x.png"), "x").unwrap();
        std::os::unix::fs::symlink("a", root.join("l")).unwrap();
        std::os::unix::fs::symlink("loop", root.join("loop")).unwrap();
        assert_eq!(
            followable(&root.join("l/x.png")),
            Some(root.join("a/x.png"))
        );
        assert_eq!(followable(&root.join("loop")), None);
    }

    #[test]
    fn only_relative_paths_inside_the_repository_are_shown() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let docs = root.join("docs");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(docs.join("img")).unwrap();
        for file in [
            "docs/a.png",
            "docs/img/a b.PNG",
            "top.svg",
            "docs/n.txt",
            "../o.png",
        ] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        let got = |url: &str| local_image(url, &docs);
        assert_eq!(got("a.png"), Some(docs.join("a.png")));
        assert_eq!(got("./a.png?raw=true#x"), Some(docs.join("a.png")));
        assert_eq!(got("img/a%20b.PNG"), Some(docs.join("img").join("a b.PNG")));
        assert_eq!(got("../top.svg"), Some(root.join("top.svg")));
        let absolute = docs.join("a.png").to_string_lossy().into_owned();
        for url in [
            "../../o.png",
            "%2e%2e/%2e%2e/o.png",
            "n.txt",
            "none.png",
            "img",
            "",
            &absolute,
            "/a.png",
            "//server/share/a.png",
            r"\\server\share\a.png",
            "%5C%5Cserver%5Cshare%5Ca.png",
            "https://x.test/a.png",
            "file:///a.png",
            "data:image/png;base64,AA",
            "C:a.png",
        ] {
            assert_eq!(got(url), None, "{url}");
        }
    }

    #[test]
    fn a_picture_is_fitted_and_never_scaled_up() {
        let area = Bounds::new(point(px(0.0), px(0.0)), size(px(100.0), px(100.0)));
        let small = fit(10.0, 20.0, area);
        assert_eq!(small.size, size(px(10.0), px(20.0)));
        assert_eq!(small.origin, point(px(45.0), px(40.0)));
        assert_eq!(fit(400.0, 200.0, area).size, size(px(100.0), px(50.0)));
    }

    struct Column {
        path: PathBuf,
        width: f32,
    }

    impl gpui::Render for Column {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div()
                .flex()
                .flex_col()
                .w(px(self.width))
                .child(MarkdownImage {
                    path: self.path.clone(),
                    link: div().child("link").into_any_element(),
                })
        }
    }

    #[gpui::test]
    fn a_markdown_image_is_at_most_as_wide_as_the_column(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wide.png");
        std::fs::write(&path, encoded(ImageFormat::Png, 400, 100)).unwrap();
        for (width, want) in [(200.0, (200.0, 50.0)), (600.0, (400.0, 100.0))] {
            let path = path.clone();
            let (view, cx) = cx.add_window_view(|_, _| Column { path, width });
            cx.run_until_parked();
            view.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            let at = cx.debug_bounds("markdown-image").expect("the image");
            assert_eq!(at.size, size(px(want.0), px(want.1)));
        }
    }
}

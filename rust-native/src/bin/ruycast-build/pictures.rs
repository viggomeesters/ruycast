//! The pictures of README.md and docs/VISUALS.md, made again from the hidden
//! windows of `tests/look_process.rs`: no window, no screen capture, and only
//! the invented commands of that test.
use super::*;
use objc2::AllocAnyThread;
use objc2_app_kit::{NSBitmapFormat, NSBitmapImageRep, NSColorRenderingIntent, NSColorSpace};
use objc2_foundation::NSData;
use std::time::Duration;

const FOLDER: &str = "docs/screenshots";
/// The screens as the test names them. Each has a light and a dark picture.
const SCREENS: [&str; 6] = ["launcher-results", "launcher-home", "launcher-actions", "launcher-arguments", "clipboard", "settings"];

/// The picture in the test's output and the file it becomes.
fn files() -> impl Iterator<Item = (String, String)> {
    SCREENS.into_iter().flat_map(|screen| {
        [("light", ""), ("dark", "-dark")].map(|(theme, ending)| (format!("{screen}-guide-{theme}.png"), format!("{FOLDER}/{screen}{ending}.png")))
    })
}

pub(super) fn run(root: &Path, lease: &BuildLock) -> Result<serde_json::Value> {
    let stage = preparation::ShortPathStage::new()?;
    let cargo = |arguments: &[&str], cli: Option<&Path>| -> Result<Vec<u8>> {
        let mut command = Command::new("cargo");
        command.args(arguments).current_dir(root);
        for (name, _) in std::env::vars_os() {
            if ["DYLD_", "RUYCAST_", "RUSTCAST_"].iter().any(|own| name.to_string_lossy().starts_with(own)) {
                command.env_remove(name);
            }
        }
        command
            .env("CARGO_INCREMENTAL", "0")
            .env("TMPDIR", stage.path())
            .env("RUYCAST_NATIVE_TEST_FIXTURE_DIR", stage.path())
            .env("RUYCAST_NATIVE_EVIDENCE_DIR", stage.path().join("made"));
        if let Some(cli) = cli {
            command.env("RUYCAST_TEST_CLI", cli);
        }
        lease.apply_to_child(&mut command)?;
        let output = process::capture(command, Duration::from_secs(1800), 64 * 1024 * 1024)?;
        if !output.status.success() {
            return Err(format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr)));
        }
        Ok(output.stdout)
    };
    let built = cargo(&["build", "--locked", "--offline", "--manifest-path", "rust/Cargo.toml", "--bin", "ruycast", "--message-format=json"], None)?;
    let cli = String::from_utf8_lossy(&built)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
        .ok_or("Cargo named no command-line tool.")?;
    let test = ["test", "--locked", "--offline", "--manifest-path", "rust-native/Cargo.toml", "--features", "test-tools", "--test", "look_process", "--", "--exact"];
    cargo(&[&test[..], &["the_pictures_in_the_guides_follow_the_design"]].concat(), Some(&cli))?;
    let read = |name: &str| {
        let bytes = regular_bytes(&stage.path().join("made/look").join(name)).map_err(|e| format!("{name}: {e}"))?;
        Picture::read(&bytes).map_err(|e| format!("{name}: {e}"))
    };
    let mut made = BTreeMap::new();
    for (from, to) in files() {
        let mut picture = read(&from)?;
        if from.starts_with("settings") {
            picture.frame_like(&read(&from.replace("settings", "launcher-results"))?);
        }
        made.insert(to, picture.encode(stage.path())?);
    }
    // Only a complete set replaces the pictures.
    replace(root, &made)?;
    let pins = public_source::pins_of(root, false, |name| made.contains_key(name))?;
    lease.validate()?;
    let sizes: BTreeMap<_, _> = made.iter().map(|(to, bytes)| (to, bytes.len())).collect();
    Ok(serde_json::json!({"ok":true,"pictures":sizes,"pins":pins}))
}

/// Puts all files in place, or leaves every old one when one cannot be written.
fn replace(root: &Path, made: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    let mut staged = vec![];
    let written = made.iter().try_for_each(|(to, bytes)| {
        let path = root.join(to);
        staged.push((public_source::stage(&path, bytes)?, path));
        Ok(())
    });
    let placed = written.and_then(|()| staged.iter().try_for_each(|(temporary, path)| fs::rename(temporary, path).map_err(error)));
    if placed.is_err() {
        for (temporary, _) in &staged {
            let _ = fs::remove_file(temporary);
        }
    }
    placed
}

/// Rows of red, green, blue and alpha in sRGB, so a picture does not depend
/// on the display of the Mac that made it.
struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}
impl Picture {
    fn read(png: &[u8]) -> Result<Self> {
        objc2::rc::autoreleasepool(|_| {
            let image = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &NSData::with_bytes(png)).ok_or("The picture could not be read.")?;
            let scale = image.pixelsWide() as f64 / image.size().width;
            if (scale - 2.).abs() > 0.01 {
                return Err(format!("The picture has {scale:.0} pixel for each point and needs 2. Run this on a Retina display. No picture was changed."));
            }
            let image = image
                .bitmapImageRepByConvertingToColorSpace_renderingIntent(&NSColorSpace::sRGBColorSpace(), NSColorRenderingIntent::Default)
                .ok_or("The picture could not be converted to sRGB.")?;
            let (width, height, line) = (image.pixelsWide() as usize, image.pixelsHigh() as usize, image.bytesPerRow() as usize);
            let format = image.bitmapFormat();
            let known = NSBitmapFormat::AlphaNonpremultiplied;
            let data = image.bitmapData();
            if data.is_null() || image.bitsPerPixel() != 32 || image.samplesPerPixel() != 4 || image.isPlanar() || !(format & !known).is_empty() || line < width * 4 {
                return Err(format!("The picture has another pixel layout: {format:?}"));
            }
            // SAFETY: the representation owns `line` bytes for each of its rows
            // and lives until the end of this block.
            let rows = unsafe { std::slice::from_raw_parts(data, line * height) };
            let mut pixels: Vec<u8> = rows.chunks(line).flat_map(|row| &row[..width * 4]).copied().collect();
            if !format.contains(known) {
                for pixel in pixels.chunks_mut(4).filter(|pixel| !matches!(pixel[3], 0 | 255)) {
                    let alpha = u32::from(pixel[3]);
                    for color in &mut pixel[..3] {
                        *color = ((u32::from(*color) * 255 + alpha / 2) / alpha).min(255) as u8;
                    }
                }
            }
            Ok(Self { width, height, pixels })
        })
    }
    /// The round corners of a window and the two lines of the border that
    /// `launcher` has, for a view whose window is drawn by macOS.
    fn frame_like(&mut self, launcher: &Self) {
        const CORNER: f64 = 28.; // `corner::WINDOW` of the theme, in pixels.
        let line = |x: usize| &launcher.pixels[(launcher.height / 2 * launcher.width + x) * 4..][..3];
        let (outer, inner) = (line(0), line(1));
        let (width, height) = (self.width as f64, self.height as f64);
        for (index, pixel) in self.pixels.chunks_mut(4).enumerate() {
            let side = |at: usize, length: f64| (at as f64 + 0.5).min(length - at as f64 - 0.5);
            let (x, y) = (side(index % self.width, width), side(index / self.width, height));
            let depth = if x < CORNER && y < CORNER { CORNER - (CORNER - x).hypot(CORNER - y) } else { x.min(y) };
            if depth >= 2.5 {
                continue;
            }
            for (color, (outer, inner)) in pixel.iter_mut().zip(outer.iter().zip(inner)) {
                let mix = |from: f64, to: u8, share: f64| from + (f64::from(to) - from) * share.clamp(0., 1.);
                *color = mix(mix(f64::from(*color), *inner, 2.5 - depth), *outer, 1.5 - depth).round() as u8;
            }
            pixel[3] = (f64::from(pixel[3]) * (depth + 0.5).clamp(0., 1.)).round() as u8;
        }
    }
    /// A PNG without the profile of the display, and in fewer bytes.
    fn encode(&self, folder: &Path) -> Result<Vec<u8>> {
        // Rows without a filter: flat surfaces repeat exactly and shrink the most.
        let rows: Vec<u8> = self.pixels.chunks(self.width * 4).flat_map(|row| std::iter::once(&0).chain(row)).copied().collect();
        let raw = folder.join("rows");
        fs::write(&raw, &rows).map_err(error)?;
        let mut gzip = Command::new("/usr/bin/gzip");
        gzip.args(["-9", "-n", "-c"]).arg(&raw);
        let packed = process::capture(gzip, Duration::from_secs(60), 64 * 1024 * 1024)?;
        // PNG wants the same packed data between other ends than gzip gives it.
        let body = match packed.stdout.as_slice() {
            [0x1f, 0x8b, 8, 0, _, _, _, _, _, _, rest @ ..] if packed.status.success() && rest.len() > 8 => &rest[..rest.len() - 8],
            _ => return Err("A picture could not be compressed.".into()),
        };
        let (mut low, mut high) = (1u32, 0u32);
        for byte in &rows {
            low = (low + u32::from(*byte)) % 65521;
            high = (high + low) % 65521;
        }
        let data = [&[0x78, 0xda], body, &(high << 16 | low).to_be_bytes()].concat();
        let header = [&(self.width as u32).to_be_bytes()[..], &(self.height as u32).to_be_bytes(), &[8, 6, 0, 0, 0]].concat();
        // 144 pixels per inch: twice the size it has on the page.
        let density = [&5669u32.to_be_bytes()[..], &5669u32.to_be_bytes(), &[1]].concat();
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, content) in [(b"IHDR", header.as_slice()), (b"sRGB", &[0]), (b"pHYs", &density), (b"IDAT", &data), (b"IEND", &[])] {
            out.extend((content.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend(kind);
            out.extend(content);
            let sum = !out[start..].iter().fold(!0u32, |sum, byte| (0..8).fold(sum ^ u32::from(*byte), |sum, _| (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg())));
            out.extend(sum.to_be_bytes());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_picture_is_public_and_belongs_to_the_set() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut made: Vec<_> = files().map(|(_, to)| to).collect();
        made.sort();
        assert!(made.iter().all(|path| source_policy::PATHS.lines().any(|line| line == path)));
        let mut found: Vec<_> = fs::read_dir(root.join(FOLDER)).unwrap().map(|entry| format!("{FOLDER}/{}", entry.unwrap().file_name().to_string_lossy())).collect();
        found.retain(|path| !path.ends_with(".DS_Store"));
        found.sort();
        assert_eq!(found, made);
    }
    fn image(png: &[u8]) -> objc2::rc::Retained<NSBitmapImageRep> {
        NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &NSData::with_bytes(png)).unwrap()
    }
    /// The app icon as AppKit saves it with this many pixels for each point.
    fn icon(scale: f64) -> Vec<u8> {
        let icon = image(&fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/app-icon.png")).unwrap());
        icon.setSize(objc2_foundation::NSSize::new(icon.pixelsWide() as f64 / scale, icon.pixelsHigh() as f64 / scale));
        // SAFETY: the empty properties hold no value of a wrong type.
        unsafe { icon.representationUsingType_properties(objc2_app_kit::NSBitmapImageFileType::PNG, &objc2_foundation::NSDictionary::new()) }.unwrap().to_vec()
    }
    #[test]
    fn a_picture_of_a_display_that_is_not_retina_is_refused() {
        for scale in [1., 3.] {
            let refused = Picture::read(&icon(scale)).err().unwrap();
            assert!(refused.contains("Retina") && refused.contains(&format!("has {scale:.0} pixel")), "{refused}");
        }
        assert!(Picture::read(&icon(2.)).is_ok());
    }
    #[test]
    fn a_smaller_picture_shows_the_same() {
        let stage = preparation::ShortPathStage::new().unwrap();
        let picture = icon(2.);
        let once = Picture::read(&picture).unwrap().encode(stage.path()).unwrap();
        assert!(once == Picture::read(&once).unwrap().encode(stage.path()).unwrap(), "an sRGB picture keeps its pixels");
        let (before, after) = (image(&picture), image(&once));
        assert_eq!((before.pixelsWide(), before.pixelsHigh()), (after.pixelsWide(), after.pixelsHigh()));
        for at in 1..8 {
            let (x, y) = (before.pixelsWide() * at / 8, before.pixelsHigh() * at / 8);
            let color = |image: &NSBitmapImageRep| {
                let color = image.colorAtX_y(x, y).unwrap().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()).unwrap();
                [color.redComponent(), color.greenComponent(), color.blueComponent(), color.alphaComponent()]
            };
            assert!(color(&before).iter().zip(color(&after)).all(|(before, after)| (before - after).abs() < 0.01), "{x}, {y}");
        }
    }
    #[test]
    fn a_frame_changes_only_the_edge() {
        let flat = |color: u8| Picture { width: 80, height: 70, pixels: [color, color, color, 255].repeat(80 * 70) };
        let mut launcher = flat(200);
        for row in launcher.pixels.chunks_mut(80 * 4) {
            row[..8].copy_from_slice(&[10, 10, 10, 255, 90, 90, 90, 255]);
        }
        let mut framed = flat(240);
        framed.frame_like(&launcher);
        let at = |x: usize, y: usize| <[u8; 4]>::try_from(&framed.pixels[(y * 80 + x) * 4..][..4]).unwrap();
        for (x, y) in [(0, 0), (79, 0), (0, 69), (79, 69)] {
            assert_eq!(at(x, y)[3], 0);
        }
        for (depth, color) in [(0, 10), (1, 90), (2, 240)] {
            for (x, y) in [(depth, 35), (79 - depth, 35), (40, depth), (40, 69 - depth)] {
                assert_eq!(at(x, y), [color, color, color, 255], "{x}, {y}");
            }
        }
    }
    #[test]
    fn pictures_are_replaced_together_or_not_at_all() {
        let stage = preparation::ShortPathStage::new().unwrap();
        let made = |second: &str| BTreeMap::from([("a.png".to_owned(), b"new".to_vec()), (second.to_owned(), b"new".to_vec())]);
        fs::write(stage.path().join("a.png"), b"old").unwrap();
        assert!(replace(stage.path(), &made("missing/b.png")).is_err());
        assert_eq!(fs::read(stage.path().join("a.png")).unwrap(), b"old");
        assert_eq!(fs::read_dir(stage.path()).unwrap().count(), 1);
        replace(stage.path(), &made("b.png")).unwrap();
        assert_eq!(fs::read(stage.path().join("a.png")).unwrap(), b"new");
        assert_eq!(fs::read_dir(stage.path()).unwrap().count(), 2);
    }
}

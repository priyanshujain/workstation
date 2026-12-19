use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use objc2::AnyThread;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSCompositingOperation, NSDeviceRGBColorSpace,
    NSGraphicsContext, NSImageInterpolation, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

const SIZES: [u32; 3] = [32, 64, 128];
const PRIVATE_FOLDERS: [&str; 3] = ["Desktop", "Documents", "Downloads"];

static RENDERING: Mutex<()> = Mutex::new(());

pub fn data_url(path: &str, size: u32) -> Result<String, String> {
    if !SIZES.contains(&size) {
        return Err(format!("icons come in {SIZES:?} pixels"));
    }
    let bundle = installed_bundle(path)?;
    let cached = Cached::new(&bundle, size)?;
    let png = match cached.read() {
        Some(png) => png,
        None => {
            let _one_at_a_time = RENDERING
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match cached.read() {
                Some(png) => png,
                None => {
                    let png = autoreleasepool(|_| render(&bundle, size))
                        .ok_or("the icon could not be drawn")?;
                    cached.write(&png);
                    png
                }
            }
        }
    };
    Ok(format!("data:image/png;base64,{}", STANDARD.encode(png)))
}

struct Cached {
    image: PathBuf,
    stamp_file: PathBuf,
    stamp: String,
}

impl Cached {
    fn new(bundle: &Path, size: u32) -> Result<Self, String> {
        let key = fnv(format!("{}\n{size}", bundle.display()).as_bytes());
        let folder = dirs::cache_dir()
            .ok_or("no cache folder")?
            .join("workstation/app-icons");
        Ok(Self {
            image: folder.join(format!("{key:016x}.png")),
            stamp_file: folder.join(format!("{key:016x}.stamp")),
            stamp: stamp(bundle),
        })
    }

    fn read(&self) -> Option<Vec<u8>> {
        let known = std::fs::read_to_string(&self.stamp_file).ok()?;
        (known == self.stamp)
            .then(|| std::fs::read(&self.image).ok())
            .flatten()
    }

    fn write(&self, png: &[u8]) {
        if let Some(folder) = self.image.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        if replace(&self.image, png).is_ok() {
            let _ = replace(&self.stamp_file, self.stamp.as_bytes());
        }
    }
}

fn replace(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let partial = PathBuf::from(format!("{}.partial", file.display()));
    std::fs::write(&partial, bytes)?;
    std::fs::rename(&partial, file)
}

fn stamp(bundle: &Path) -> String {
    let info = apps::plist::read(&bundle.join("Contents/Info.plist"));
    let version = |key: &str| {
        info.as_ref()
            .and_then(|info| info.get(key)?.as_str().map(str::to_string))
            .unwrap_or_default()
    };
    let modified = std::fs::metadata(bundle)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    format!(
        "{}\n{}\n{}.{}",
        version("CFBundleVersion"),
        version("CFBundleShortVersionString"),
        modified.as_secs(),
        modified.subsec_nanos()
    )
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

pub fn installed_bundle(path: &str) -> Result<PathBuf, String> {
    let bundle = Path::new(path);
    let private = dirs::home_dir().is_some_and(|home| {
        PRIVATE_FOLDERS
            .iter()
            .any(|folder| bundle.starts_with(home.join(folder)))
    });
    let plain = !private
        && bundle.is_absolute()
        && bundle
            .components()
            .all(|part| !matches!(part, Component::ParentDir | Component::CurDir));
    let is_app = bundle
        .extension()
        .is_some_and(|extension| extension == "app");
    let installed = || {
        bundle
            .parent()
            .is_some_and(|folder| apps::bundle::search_dirs().iter().any(|dir| dir == folder))
            || known_to_launch_services(bundle)
    };
    if plain && is_app && bundle.is_dir() && installed() {
        Ok(bundle.to_path_buf())
    } else {
        Err(format!("{path} is not an installed app"))
    }
}

fn known_to_launch_services(bundle: &Path) -> bool {
    apps::plist::string_at(&bundle.join("Contents/Info.plist"), "CFBundleIdentifier")
        .and_then(|id| autoreleasepool(|_| apps::launch_services::app_path(&id)))
        .is_some_and(|found| found == bundle)
}

fn render(bundle: &Path, size: u32) -> Option<Vec<u8>> {
    let image =
        NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(&bundle.to_string_lossy()));
    let pixels = size as isize;
    // SAFETY: a null plane pointer asks AppKit to allocate the pixel buffer.
    let canvas = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            pixels,
            pixels,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&canvas)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    context.setImageInterpolation(NSImageInterpolation::High);
    image.drawInRect_fromRect_operation_fraction(
        NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(size.into(), size.into()),
        ),
        NSRect::ZERO,
        NSCompositingOperation::Copy,
        1.0,
    );
    context.flushGraphics();
    NSGraphicsContext::restoreGraphicsState_class();
    // SAFETY: an empty property dictionary is a valid argument for PNG output.
    let png = unsafe {
        canvas.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    Some(png.to_vec())
}

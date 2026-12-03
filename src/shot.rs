//! Everything without a GUI: where screenshots go, running grim, the clipboard and the
//! arithmetic that maps a selection on screen to pixels of the captured image.

use gtk::glib;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// ~/Pictures/Screenshots (the XDG pictures directory when the user has one).
pub fn screenshot_dir() -> PathBuf {
    let pictures = glib::user_special_dir(glib::UserDirectory::Pictures)
        .unwrap_or_else(|| glib::home_dir().join("Pictures"));
    pictures.join("Screenshots")
}

/// A new file name in `dir`: Screenshot_2026-12-03_14-05-09.png, with _2, _3, ...
/// when that second already has one.
pub fn new_path(dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let stamp = glib::DateTime::now_local()
        .and_then(|t| t.format("%Y-%m-%d_%H-%M-%S"))
        .map_err(|e| format!("cannot read the time: {e}"))?;
    Ok(free_name(dir, &format!("Screenshot_{stamp}"), |p| p.exists()))
}

fn free_name(dir: &Path, base: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(format!("{base}.png"));
    if !exists(&first) {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{base}_{n}.png")))
        .find(|p| !exists(p))
        .expect("an unused name")
}

fn grim_error(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        "grim is missing (pacman -S grim)".into()
    } else {
        format!("cannot run grim: {e}")
    }
}

/// All outputs as one image, written straight to `path`.
pub fn grim_all(path: &Path) -> Result<(), String> {
    let out = Command::new("grim").arg(path).output().map_err(grim_error)?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("grim failed: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// Starts grim for one output; the PNG comes on its stdout. Several run at once,
/// see `finish_output`.
pub fn start_output(name: &str) -> Result<std::process::Child, String> {
    Command::new("grim")
        // level 1: fast, the image only lives in memory until the selection is done
        .args(["-t", "png", "-l", "1", "-o", name, "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(grim_error)
}

pub fn finish_output(name: &str, child: std::process::Child) -> Result<Vec<u8>, String> {
    let out = child.wait_with_output().map_err(|e| format!("grim ({name}): {e}"))?;
    if out.status.success() && !out.stdout.is_empty() {
        Ok(out.stdout)
    } else {
        Err(format!("grim ({name}) failed: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// Puts the PNG file on the Wayland clipboard. wl-copy stays in the background and
/// serves it until something else is copied.
pub fn copy_png(path: &Path) -> Result<(), String> {
    let data = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut child = Command::new("wl-copy")
        .args(["--type", "image/png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "wl-copy is missing (pacman -S wl-clipboard), not copied".to_string()
            } else {
                format!("cannot run wl-copy: {e}")
            }
        })?;
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(&data)
        .map_err(|e| format!("wl-copy: {e}"))?;
    // wl-copy forks once it has read everything; the parent exits right away
    let status = child.wait().map_err(|e| format!("wl-copy: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("wl-copy failed ({status})"))
    }
}

/// Tells the user where the screenshot went, when a notification daemon is there.
/// Best effort: nothing waits for it and a missing notify-send is fine.
pub fn notify(path: &Path, copied: bool) {
    let body = if copied {
        format!("Copied to the clipboard and saved to {}", path.display())
    } else {
        format!("Saved to {}", path.display())
    };
    let _ = Command::new("notify-send")
        .args(["--app-name=Screenshot", "--expire-time=4000", "--icon"])
        .arg(path)
        .arg("Screenshot")
        .arg(body)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// A rectangle in image pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Maps a selection between two points on a widget of `view` size (logical pixels) to
/// pixels of an image of `image` size that fills that widget. The result covers every
/// pixel the selection touches and stays inside the image; None when nothing is left.
pub fn to_pixels(
    a: (f64, f64),
    b: (f64, f64),
    view: (f64, f64),
    image: (i32, i32),
) -> Option<Rect> {
    if view.0 <= 0.0 || view.1 <= 0.0 {
        return None;
    }
    let sx = image.0 as f64 / view.0;
    let sy = image.1 as f64 / view.1;
    let x0 = ((a.0.min(b.0) * sx).floor() as i32).clamp(0, image.0);
    let y0 = ((a.1.min(b.1) * sy).floor() as i32).clamp(0, image.1);
    let x1 = ((a.0.max(b.0) * sx).ceil() as i32).clamp(0, image.0);
    let y1 = ((a.1.max(b.1) * sy).ceil() as i32).clamp(0, image.1);
    (x1 > x0 && y1 > y0).then(|| Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_at_scale_one() {
        let r = to_pixels((10.0, 20.0), (110.0, 70.0), (1920.0, 1080.0), (1920, 1080));
        assert_eq!(r, Some(Rect { x: 10, y: 20, w: 100, h: 50 }));
    }

    #[test]
    fn drag_in_any_direction() {
        let a = to_pixels((110.0, 70.0), (10.0, 20.0), (1920.0, 1080.0), (1920, 1080));
        let b = to_pixels((10.0, 20.0), (110.0, 70.0), (1920.0, 1080.0), (1920, 1080));
        assert_eq!(a, b);
    }

    #[test]
    fn fractional_scale_covers_touched_pixels() {
        // 1.25: logical 1536x864 on a 1920x1080 output
        let r = to_pixels((1.0, 1.0), (2.0, 2.0), (1536.0, 864.0), (1920, 1080)).unwrap();
        assert_eq!(r, Rect { x: 1, y: 1, w: 2, h: 2 });
    }

    #[test]
    fn clamped_to_the_image() {
        let r = to_pixels((-50.0, -5.0), (5000.0, 30.0), (1920.0, 1080.0), (1920, 1080));
        assert_eq!(r, Some(Rect { x: 0, y: 0, w: 1920, h: 30 }));
        assert_eq!(to_pixels((5.0, 5.0), (5.0, 9.0), (100.0, 100.0), (100, 100)), None);
        assert_eq!(to_pixels((0.0, 0.0), (1.0, 1.0), (0.0, 100.0), (100, 100)), None);
    }

    #[test]
    fn free_names() {
        let dir = Path::new("/x");
        let taken = ["/x/S.png", "/x/S_2.png"];
        let exists = |p: &Path| taken.iter().any(|t| Path::new(t) == p);
        assert_eq!(free_name(dir, "S", exists), PathBuf::from("/x/S_3.png"));
        assert_eq!(free_name(dir, "T", exists), PathBuf::from("/x/T.png"));
    }
}

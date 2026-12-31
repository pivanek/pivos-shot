//! Everything without a GUI: where screenshots go, running grim, the clipboard, the PivOS
//! palette file, and the geometry of the selection (moving, resizing, mapping to pixels,
//! placing the toolbar).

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

/// Screenshot_2026-12-03_14-05-09.png
pub fn file_name() -> Result<String, String> {
    let stamp = glib::DateTime::now_local()
        .and_then(|t| t.format("%Y-%m-%d_%H-%M-%S"))
        .map_err(|e| format!("cannot read the time: {e}"))?;
    Ok(format!("Screenshot_{stamp}"))
}

/// A new file in `dir` (created when missing), with _2, _3, ... when that second
/// already has a screenshot.
pub fn new_path(dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    Ok(free_name(dir, &file_name()?, |p| p.exists()))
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

/// Puts a PNG on the Wayland clipboard. wl-copy stays in the background and serves it
/// until something else is copied.
pub fn copy_png(png: &[u8]) -> Result<(), String> {
    let mut child = Command::new("wl-copy")
        .args(["--type", "image/png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "Not copied: wl-copy is missing (install the package wl-clipboard)".to_string()
            } else {
                format!("cannot run wl-copy: {e}")
            }
        })?;
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(png)
        .map_err(|e| format!("wl-copy: {e}"))?;
    // wl-copy forks once it has read everything; the parent exits right away
    let status = child.wait().map_err(|e| format!("wl-copy: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("wl-copy failed ({status})"))
    }
}

/// A short notification, when a notification daemon is there. Best effort: nothing
/// waits for it and a missing notify-send is fine.
pub fn notify(body: &str, image: Option<&Path>) {
    let mut cmd = Command::new("notify-send");
    cmd.args(["--app-name=Screenshot", "--expire-time=4000"]);
    if let Some(p) = image {
        cmd.arg("--icon").arg(p);
    }
    let _ = cmd
        .arg("Screenshot")
        .arg(body)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// The palette pivos-settings exports for the PivOS apps:
/// `$XDG_CONFIG_HOME/pivos/theme/gtk.css`, `~/.config/pivos/theme/gtk.css` without it.
pub fn palette_path() -> PathBuf {
    palette_file(std::env::var_os("XDG_CONFIG_HOME").as_deref(), &glib::home_dir())
}

fn palette_file(config_home: Option<&std::ffi::OsStr>, home: &Path) -> PathBuf {
    // the XDG spec: an empty or relative value is ignored
    let config = config_home
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    config.join("pivos/theme/gtk.css")
}

/// The `@define-color pv_* ...;` lines of the palette file, nothing else, so a stray rule
/// cannot restyle the overlay. None when the file is missing, unreadable or has no such
/// line: the built-in colours stay.
pub fn palette_css(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let css: String = text
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("@define-color pv_") && l.ends_with(';'))
        .map(|l| format!("{l}\n"))
        .collect();
    (!css.is_empty()).then_some(css)
}

/// A rectangle in image pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// The selection in logical pixels of the overlay, always x0 <= x1 and y0 <= y1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sel {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

/// Which edges a resize moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

/// What the pointer is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Outside,
    Inside,
    Edge(Edges),
}

impl Hit {
    /// The cursor for it (CSS cursor names).
    pub fn cursor(self) -> &'static str {
        match self {
            Hit::Outside => "crosshair",
            Hit::Inside => "move",
            Hit::Edge(e) => match (e.top, e.bottom, e.left, e.right) {
                (true, _, true, _) => "nw-resize",
                (true, _, _, true) => "ne-resize",
                (_, true, true, _) => "sw-resize",
                (_, true, _, true) => "se-resize",
                (true, ..) => "n-resize",
                (_, true, ..) => "s-resize",
                (_, _, true, _) => "w-resize",
                _ => "e-resize",
            },
        }
    }
}

impl Sel {
    pub fn new(a: (f64, f64), b: (f64, f64)) -> Sel {
        Sel { x0: a.0.min(b.0), y0: a.1.min(b.1), x1: a.0.max(b.0), y1: a.1.max(b.1) }
    }

    pub fn w(&self) -> f64 {
        self.x1 - self.x0
    }

    pub fn h(&self) -> f64 {
        self.y1 - self.y0
    }

    /// Edges within `grip` of the point win over the inside.
    pub fn hit(&self, x: f64, y: f64, grip: f64) -> Hit {
        let in_x = x >= self.x0 - grip && x <= self.x1 + grip;
        let in_y = y >= self.y0 - grip && y <= self.y1 + grip;
        if !(in_x && in_y) {
            return Hit::Outside;
        }
        let e = Edges {
            left: (x - self.x0).abs() <= grip,
            right: (x - self.x1).abs() <= grip && (x - self.x0).abs() > grip,
            top: (y - self.y0).abs() <= grip,
            bottom: (y - self.y1).abs() <= grip && (y - self.y0).abs() > grip,
        };
        if e != Edges::default() {
            Hit::Edge(e)
        } else if x > self.x0 && x < self.x1 && y > self.y0 && y < self.y1 {
            Hit::Inside
        } else {
            Hit::Outside
        }
    }

    /// Moved by (dx, dy), kept inside a view of `size`.
    pub fn moved(&self, dx: f64, dy: f64, size: (f64, f64)) -> Sel {
        let dx = dx.clamp(-self.x0, size.0 - self.x1);
        let dy = dy.clamp(-self.y0, size.1 - self.y1);
        Sel { x0: self.x0 + dx, y0: self.y0 + dy, x1: self.x1 + dx, y1: self.y1 + dy }
    }

    /// The given edges moved by (dx, dy), clamped to the view; dragging an edge past the
    /// opposite one flips the selection.
    pub fn resized(&self, e: Edges, dx: f64, dy: f64, size: (f64, f64)) -> Sel {
        let c = |v: f64, max: f64| v.clamp(0.0, max);
        let (mut a, mut b) = ((self.x0, self.y0), (self.x1, self.y1));
        if e.left {
            a.0 = c(a.0 + dx, size.0);
        }
        if e.right {
            b.0 = c(b.0 + dx, size.0);
        }
        if e.top {
            a.1 = c(a.1 + dy, size.1);
        }
        if e.bottom {
            b.1 = c(b.1 + dy, size.1);
        }
        Sel::new(a, b)
    }
}

/// Maps a selection on a view of `view` size (logical pixels) to pixels of an image of
/// `image` size that fills that view. The result covers every pixel the selection touches
/// and stays inside the image; None when nothing is left.
pub fn to_pixels(s: Sel, view: (f64, f64), image: (i32, i32)) -> Option<Rect> {
    if view.0 <= 0.0 || view.1 <= 0.0 {
        return None;
    }
    let sx = image.0 as f64 / view.0;
    let sy = image.1 as f64 / view.1;
    let x0 = ((s.x0 * sx).floor() as i32).clamp(0, image.0);
    let y0 = ((s.y0 * sy).floor() as i32).clamp(0, image.1);
    let x1 = ((s.x1 * sx).ceil() as i32).clamp(0, image.0);
    let y1 = ((s.y1 * sy).ceil() as i32).clamp(0, image.1);
    (x1 > x0 && y1 > y0).then(|| Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
}

/// Top left corner of a toolbar of `bar` size for the selection: below it, aligned to
/// its right edge; above it when there is no room below; inside at the bottom when there
/// is room on neither side (e.g. the whole screen). Always inside the view.
pub fn toolbar_at(s: Sel, bar: (f64, f64), view: (f64, f64), gap: f64) -> (f64, f64) {
    let x = (s.x1 - bar.0).clamp(gap.min(view.0), (view.0 - bar.0 - gap).max(0.0));
    let y = if s.y1 + gap + bar.1 + gap <= view.1 {
        s.y1 + gap
    } else if s.y0 - gap - bar.1 >= gap {
        s.y0 - gap - bar.1
    } else {
        (s.y1 - gap - bar.1).max(0.0)
    };
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FHD: (f64, f64) = (1920.0, 1080.0);

    #[test]
    fn pixels_at_scale_one() {
        let r = to_pixels(Sel::new((10.0, 20.0), (110.0, 70.0)), FHD, (1920, 1080));
        assert_eq!(r, Some(Rect { x: 10, y: 20, w: 100, h: 50 }));
    }

    #[test]
    fn drag_in_any_direction() {
        assert_eq!(Sel::new((110.0, 70.0), (10.0, 20.0)), Sel::new((10.0, 20.0), (110.0, 70.0)));
    }

    #[test]
    fn fractional_scale_covers_touched_pixels() {
        // 1.25: logical 1536x864 on a 1920x1080 output
        let r = to_pixels(Sel::new((1.0, 1.0), (2.0, 2.0)), (1536.0, 864.0), (1920, 1080)).unwrap();
        assert_eq!(r, Rect { x: 1, y: 1, w: 2, h: 2 });
    }

    #[test]
    fn clamped_to_the_image() {
        let r = to_pixels(Sel::new((-50.0, -5.0), (5000.0, 30.0)), FHD, (1920, 1080));
        assert_eq!(r, Some(Rect { x: 0, y: 0, w: 1920, h: 30 }));
        assert_eq!(to_pixels(Sel::new((5.0, 5.0), (5.0, 9.0)), (100.0, 100.0), (100, 100)), None);
        assert_eq!(to_pixels(Sel::new((0.0, 0.0), (1.0, 1.0)), (0.0, 100.0), (100, 100)), None);
    }

    #[test]
    fn hits() {
        let s = Sel::new((100.0, 100.0), (300.0, 200.0));
        assert_eq!(s.hit(50.0, 50.0, 6.0), Hit::Outside);
        assert_eq!(s.hit(200.0, 150.0, 6.0), Hit::Inside);
        assert_eq!(s.hit(98.0, 150.0, 6.0).cursor(), "w-resize");
        assert_eq!(s.hit(304.0, 204.0, 6.0).cursor(), "se-resize");
        assert_eq!(s.hit(200.0, 97.0, 6.0).cursor(), "n-resize");
        // a tiny selection: the near edges win, not both
        let t = Sel::new((10.0, 10.0), (12.0, 12.0));
        assert_eq!(t.hit(11.0, 11.0, 6.0).cursor(), "nw-resize");
    }

    #[test]
    fn move_stays_inside() {
        let s = Sel::new((100.0, 100.0), (300.0, 200.0));
        assert_eq!(s.moved(-500.0, 20.0, FHD), Sel::new((0.0, 120.0), (200.0, 220.0)));
        assert_eq!(s.moved(5000.0, 5000.0, FHD), Sel::new((1720.0, 980.0), (1920.0, 1080.0)));
    }

    #[test]
    fn resize_and_flip() {
        let s = Sel::new((100.0, 100.0), (300.0, 200.0));
        let right = Edges { right: true, ..Default::default() };
        assert_eq!(s.resized(right, 50.0, 99.0, FHD), Sel::new((100.0, 100.0), (350.0, 200.0)));
        // the right edge dragged past the left one
        assert_eq!(s.resized(right, -250.0, 0.0, FHD), Sel::new((50.0, 100.0), (100.0, 200.0)));
        let corner = Edges { left: true, top: true, ..Default::default() };
        assert_eq!(s.resized(corner, -500.0, -500.0, FHD), Sel::new((0.0, 0.0), (300.0, 200.0)));
    }

    #[test]
    fn toolbar_places() {
        let bar = (300.0, 40.0);
        // below, aligned right
        assert_eq!(toolbar_at(Sel::new((500.0, 100.0), (900.0, 400.0)), bar, FHD, 8.0), (600.0, 408.0));
        // no room below: above
        assert_eq!(toolbar_at(Sel::new((500.0, 600.0), (900.0, 1060.0)), bar, FHD, 8.0), (600.0, 552.0));
        // whole screen: inside at the bottom
        assert_eq!(toolbar_at(Sel::new((0.0, 0.0), FHD), bar, FHD, 8.0), (1612.0, 1032.0));
        // narrow selection at the left edge: kept on screen
        assert_eq!(toolbar_at(Sel::new((0.0, 100.0), (50.0, 200.0)), bar, FHD, 8.0), (8.0, 208.0));
    }

    #[test]
    fn free_names() {
        let dir = Path::new("/x");
        let taken = ["/x/S.png", "/x/S_2.png"];
        let exists = |p: &Path| taken.iter().any(|t| Path::new(t) == p);
        assert_eq!(free_name(dir, "S", exists), PathBuf::from("/x/S_3.png"));
        assert_eq!(free_name(dir, "T", exists), PathBuf::from("/x/T.png"));
    }

    #[test]
    fn palette_location() {
        let home = Path::new("/home/u");
        let at = |c: Option<&str>| palette_file(c.map(std::ffi::OsStr::new), home);
        assert_eq!(at(None), PathBuf::from("/home/u/.config/pivos/theme/gtk.css"));
        assert_eq!(at(Some("")), PathBuf::from("/home/u/.config/pivos/theme/gtk.css"));
        assert_eq!(at(Some("rel/cfg")), PathBuf::from("/home/u/.config/pivos/theme/gtk.css"));
        assert_eq!(at(Some("/x/cfg")), PathBuf::from("/x/cfg/pivos/theme/gtk.css"));
    }

    #[test]
    fn palette_reading() {
        let dir = std::env::temp_dir().join(format!("pivos-shot-palette-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // missing
        assert_eq!(palette_css(&dir.join("none.css")), None);
        // unreadable: a directory
        assert_eq!(palette_css(&dir), None);
        // broken: no @define-color pv_ line
        let broken = dir.join("broken.css");
        std::fs::write(&broken, "window { color: red; }\n@define-color other #fff;\n\0\n").unwrap();
        assert_eq!(palette_css(&broken), None);
        // valid: only the pv_ colours are kept
        let valid = dir.join("gtk.css");
        std::fs::write(
            &valid,
            "/* Generated by pivos-settings */\n@define-color pv_panel #161B22;\n\
             window { background: red; }\n  @define-color pv_text #E6EDF3;\n",
        )
        .unwrap();
        assert_eq!(
            palette_css(&valid).as_deref(),
            Some("@define-color pv_panel #161B22;\n@define-color pv_text #E6EDF3;\n")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

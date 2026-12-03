//! pivos-shot: the PivOS screenshot tool (labwc and other wlroots compositors).
//!
//!   pivos-shot [region]   freeze the screen, drag to select an area, click for the
//!                         whole monitor under the pointer, Esc or right click cancels
//!   pivos-shot full       all monitors at once, no window
//! Options:
//!   --delay SECONDS       wait first (0 to 60, fractions allowed)
//!   --no-copy             only save the file, leave the clipboard alone
//!
//! The screenshot is saved as ~/Pictures/Screenshots/Screenshot_<date>_<time>.png, put on
//! the clipboard (wl-copy) and its path printed. Exit code 1: cancelled, 2: error.
//! Capturing is grim's job (wlr-screencopy); the process exits when it is done, so it
//! costs no memory between screenshots.

mod overlay;
mod shot;

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: pivos-shot [region | full] [--delay SECONDS] [--no-copy]";

#[derive(Debug, PartialEq)]
enum Mode {
    Region,
    Full,
}

#[derive(Debug, PartialEq)]
struct Options {
    mode: Mode,
    delay: f64,
    copy: bool,
}

fn parse(args: &[&str]) -> Result<Options, String> {
    let mut opts = Options { mode: Mode::Region, delay: 0.0, copy: true };
    let mut mode_seen = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match *arg {
            "region" | "full" if !mode_seen => {
                opts.mode = if *arg == "full" { Mode::Full } else { Mode::Region };
                mode_seen = true;
            }
            "--delay" => {
                let value = it.next().ok_or("--delay needs a number of seconds")?;
                opts.delay = value
                    .parse::<f64>()
                    .ok()
                    .filter(|d| (0.0..=60.0).contains(d))
                    .ok_or_else(|| format!("--delay: {value} is not a number of seconds from 0 to 60"))?;
            }
            "--no-copy" => opts.copy = false,
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(opts)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if matches!(args.as_slice(), ["-h"] | ["--help"]) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let opts = match parse(&args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("pivos-shot: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return fail("no Wayland session (WAYLAND_DISPLAY is not set)");
    }
    if opts.delay > 0.0 {
        std::thread::sleep(std::time::Duration::from_secs_f64(opts.delay));
    }
    match opts.mode {
        Mode::Region => overlay::run(opts.copy),
        Mode::Full => {
            let result = shot::new_path(&shot::screenshot_dir())
                .and_then(|path| shot::grim_all(&path).map(|()| path));
            match result {
                Ok(path) => done(&path, opts.copy),
                Err(e) => fail(&e),
            }
        }
    }
}

/// The screenshot is saved: copy it, say where it is.
pub fn done(path: &Path, copy: bool) -> ExitCode {
    let copied = copy
        && match shot::copy_png(path) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("pivos-shot: {e}");
                false
            }
        };
    println!("{}", path.display());
    shot::notify(path, copied);
    ExitCode::SUCCESS
}

pub fn fail(msg: &str) -> ExitCode {
    eprintln!("pivos-shot: {msg}");
    ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        assert_eq!(parse(&[]).unwrap(), Options { mode: Mode::Region, delay: 0.0, copy: true });
        assert_eq!(
            parse(&["full", "--delay", "2.5", "--no-copy"]).unwrap(),
            Options { mode: Mode::Full, delay: 2.5, copy: false }
        );
        assert!(parse(&["--delay"]).is_err());
        assert!(parse(&["--delay", "-1"]).is_err());
        assert!(parse(&["--delay", "nan"]).is_err());
        assert!(parse(&["full", "region"]).is_err());
        assert!(parse(&["window"]).is_err());
    }
}

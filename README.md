# PivOS Screenshot

The screenshot tool of [PivOS](https://github.com/pivanek/PivOS), for labwc and other
wlroots compositors. Rust + GTK 4; capturing is done by `grim`, the clipboard by `wl-copy`.

| Key (PivOS)       | Command                 | What it does                                   |
| ----------------- | ----------------------- | ---------------------------------------------- |
| `Print`           | `pivos-shot full`       | all monitors at once: saved and copied, no questions |
| `Super+Shift+S`   | `pivos-shot region`     | the screen freezes; drag to select an area (a click takes the whole monitor) |

After a selection, it can be moved (drag inside) and resized (drag an edge or a handle),
and a toolbar next to it offers:

| Button     | Key              | Result                                             |
| ---------- | ---------------- | -------------------------------------------------- |
| Copy       | Enter, Ctrl+C    | PNG on the clipboard, no file                      |
| Save       | Ctrl+S           | `~/Pictures/Screenshots/Screenshot_<date>_<time>.png` |
| Save as…   | Ctrl+Shift+S     | a file dialog                                      |
| ✕          | Esc, right click | cancel                                             |

Screenshots go to the XDG pictures directory when the user has one. Options:
`--delay SECONDS`, `--no-copy` (full: only save). Exit code 1 = cancelled, 2 = error.

The hint and the toolbar use the PivOS palette that pivos-settings exports to
`$XDG_CONFIG_HOME/pivos/theme/gtk.css` (`~/.config/...` without it): its `@define-color pv_*`
lines (`pv_panel`, `pv_text`, `pv_hover`, `pv_primary`, `pv_primary_hover`, `pv_on_primary`,
`pv_danger`). Without the file, or for a name it lacks, the built-in dark colours stay.

The process exits as soon as the screenshot is saved: nothing runs between screenshots.
While the selection is on screen it takes about 57 MB RSS (two 720p outputs, GTK's cairo
renderer).

## Build

```
cargo build --release
cargo test --release
tools/test-headless.sh   # tests that need a display + both modes in a headless labwc
tools/build-repo.sh      # package + pacman repository in out/repo/
```

`tools/test-headless.sh` runs everything in a private headless labwc with two outputs and a
temporary HOME, so the desktop and your files are not touched. It needs `labwc`, `grim`,
`wl-clipboard`, `file` and `dbus-run-session` (dbus); `wtype` is optional: without it the
Esc check prints SKIP. Each check prints PASS, FAIL or SKIP; the exit code is 1 on any FAIL.

License: GPL-3.0-only.

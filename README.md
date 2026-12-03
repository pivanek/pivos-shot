# PivOS Screenshot

The screenshot tool of [PivOS](https://github.com/pivanek/PivOS), for labwc and other
wlroots compositors. Rust + GTK 4; capturing is done by `grim`, the clipboard by `wl-copy`.

| Key (PivOS)       | Command                 | What it does                                   |
| ----------------- | ----------------------- | ---------------------------------------------- |
| `Print`           | `pivos-shot full`       | all monitors, at once                          |
| `Super+Shift+S`   | `pivos-shot region`     | the screen freezes; drag to select an area, click for the whole monitor, Esc or right click cancels |

Every screenshot is copied to the clipboard and saved as
`~/Pictures/Screenshots/Screenshot_<date>_<time>.png` (the XDG pictures directory when the
user has one). Options: `--delay SECONDS`, `--no-copy`. Exit code 1 = cancelled, 2 = error.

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

License: GPL-3.0-only.

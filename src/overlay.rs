//! Region mode: every monitor is captured first, then covered by a fullscreen window that
//! shows the frozen picture, dimmed. Dragging selects an area, a click takes the whole
//! monitor. The selection can then be moved and resized, and a toolbar next to it offers
//! Copy (Enter, Ctrl+C), Save (Ctrl+S) and Save as (Ctrl+Shift+S); Esc or a right click
//! cancels. The picture is cut from the frozen capture, so menus and tooltips that were
//! open stay in the screenshot.

use crate::shot::{self, Edges, Hit, Rect, Sel};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;

/// The overlay's look. The colours are the PivOS palette names (see `shot::palette_path`);
/// the defaults here are used when the palette file is missing or lacks a name, because
/// the palette is loaded with a higher priority and its definitions win.
const CSS: &str = "
@define-color pv_panel #181818;
@define-color pv_text #ffffff;
@define-color pv_hover rgba(255, 255, 255, 0.14);
@define-color pv_primary #2d63b8;
@define-color pv_primary_hover #3a73cc;
@define-color pv_on_primary #ffffff;
@define-color pv_danger #961e1e;
window.pivos-shot { background: black; }
.hint, .bar {
  background: alpha(@pv_panel, 0.92);
  color: @pv_text;
  border-radius: 8px;
}
.hint { padding: 8px 14px; font-weight: bold; }
.hint.error { background: alpha(@pv_danger, 0.95); color: white; }
.bar { padding: 4px; }
.bar button {
  color: @pv_text;
  background: none;
  border: none;
  box-shadow: none;
  padding: 4px 12px;
  border-radius: 6px;
  min-height: 24px;
}
.bar button:hover { background: @pv_hover; }
.bar button.primary { background: @pv_primary; color: @pv_on_primary; font-weight: bold; }
.bar button.primary:hover { background: @pv_primary_hover; }
";

/// A drag shorter than this (logical pixels) is a click.
const CLICK: f64 = 3.0;
/// How close to an edge the pointer grabs it for resizing.
const GRIP: f64 = 6.0;
/// Space between the selection and the toolbar.
const GAP: f64 = 8.0;

#[derive(Clone, Copy)]
enum Action {
    Copy,
    Save,
    SaveAs,
}

#[derive(Clone, Copy)]
enum Drag {
    Idle,
    New((f64, f64)),
    Move(Sel),
    Resize(Sel, Edges),
}

/// One monitor: its frozen picture and the selection on it.
struct View {
    window: gtk::Window,
    area: gtk::DrawingArea,
    hint: gtk::Label,
    bar: gtk::Box,
    texture: gdk::Texture,
    sel: Cell<Option<Sel>>,
    /// the selection is finished and the toolbar shows
    chosen: Cell<bool>,
    drag: Cell<Drag>,
    cursor: Cell<&'static str>,
}

impl View {
    fn size(&self) -> (f64, f64) {
        (self.area.width() as f64, self.area.height() as f64)
    }

    fn image(&self) -> (i32, i32) {
        (self.texture.width(), self.texture.height())
    }

    fn clear(&self) {
        self.sel.set(None);
        self.chosen.set(false);
        self.drag.set(Drag::Idle);
        self.bar.set_visible(false);
        self.hint.set_visible(true);
        self.area.queue_draw();
    }

    fn choose(&self, s: Sel) {
        self.sel.set(Some(s));
        self.chosen.set(true);
        let (_, nat) = self.bar.preferred_size();
        let (x, y) =
            shot::toolbar_at(s, (nat.width() as f64, nat.height() as f64), self.size(), GAP);
        self.bar.set_margin_start(x.round() as i32);
        self.bar.set_margin_top(y.round() as i32);
        self.bar.set_visible(true);
        self.area.queue_draw();
    }

    fn set_cursor(&self, name: &'static str) {
        if self.cursor.replace(name) != name {
            self.area.set_cursor_from_name(Some(name));
        }
    }
}

struct Shared {
    views: RefCell<Vec<Rc<View>>>,
    result: Cell<ExitCode>,
    done: Cell<bool>,
}

impl Shared {
    /// Closes all windows; the application quits with the last one.
    fn close(&self) {
        let views = self.views.take();
        for v in views {
            v.window.close();
        }
    }

    fn finish(&self, code: ExitCode) {
        self.result.set(code);
        self.close();
    }

    fn cancel(&self) {
        if !self.done.replace(true) {
            eprintln!("pivos-shot: cancelled");
            self.finish(ExitCode::from(1));
        }
    }

    /// A new selection starts on `view`: the others drop theirs.
    fn only(&self, view: &View) {
        for v in self.views.borrow().iter() {
            if !std::ptr::eq(v.as_ref(), view) && v.sel.get().is_some() {
                v.clear();
            }
        }
    }

    fn active(&self) -> Option<Rc<View>> {
        self.views.borrow().iter().find(|v| v.chosen.get()).cloned()
    }

    fn act(self: &Rc<Self>, action: Action) {
        if self.done.get() {
            return;
        }
        let Some(view) = self.active() else { return };
        let Some(rect) = view.sel.get().and_then(|s| shot::to_pixels(s, view.size(), view.image()))
        else {
            return;
        };
        let png = crop(&view.texture, rect).save_to_png_bytes();
        match action {
            Action::SaveAs => self.save_as(&view, png),
            Action::Copy => self.outcome(&view, copied(&png)),
            Action::Save => {
                let r = shot::new_path(&shot::screenshot_dir()).and_then(|p| saved(&p, &png));
                self.outcome(&view, r)
            }
        }
    }

    /// Done: close and quit. Failed: the overlay stays and says why, so nothing is lost
    /// (started from a key, nobody would see a message on stderr).
    fn outcome(&self, view: &View, r: Result<(), String>) {
        match r {
            Ok(()) => {
                if !self.done.replace(true) {
                    self.finish(ExitCode::SUCCESS);
                }
            }
            Err(e) => {
                eprintln!("pivos-shot: {e}");
                view.hint.set_text(&e);
                view.hint.add_css_class("error");
                view.hint.set_visible(true);
            }
        }
    }

    fn save_as(self: &Rc<Self>, view: &View, png: glib::Bytes) {
        let dir = shot::screenshot_dir();
        let _ = std::fs::create_dir_all(&dir);
        let name = shot::file_name().unwrap_or_else(|_| "Screenshot".into());
        let dialog = gtk::FileDialog::builder()
            .title("Save Screenshot")
            .initial_folder(&gio::File::for_path(&dir))
            .initial_name(format!("{name}.png"))
            .modal(true)
            .build();
        let this = self.clone();
        dialog.save(Some(&view.window), None::<&gio::Cancellable>, move |res| {
            // dismissed: back to the selection
            let Some(path) = res.ok().and_then(|f| f.path()) else { return };
            if let Some(view) = this.active() {
                this.outcome(&view, saved(&path, &png));
            }
        });
    }
}

fn copied(png: &[u8]) -> Result<(), String> {
    shot::copy_png(png)?;
    println!("copied to the clipboard");
    shot::notify("Copied to the clipboard", None);
    Ok(())
}

fn saved(path: &Path, png: &[u8]) -> Result<(), String> {
    std::fs::write(path, png).map_err(|e| format!("Cannot save {}: {e}", path.display()))?;
    println!("{}", path.display());
    shot::notify(&format!("Saved to {}", path.display()), Some(path));
    Ok(())
}

pub fn run() -> ExitCode {
    // GL and Vulkan renderers cost several times the memory of cairo
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }
    let app = gtk::Application::builder().application_id("org.pivos.Shot").build();
    let shared = Rc::new(Shared {
        views: RefCell::new(Vec::new()),
        result: Cell::new(ExitCode::from(2)),
        done: Cell::new(false),
    });
    let started = Cell::new(false);
    let s = shared.clone();
    app.connect_activate(move |app| {
        // a second pivos-shot while the overlay is up only activates this one
        if started.replace(true) {
            return;
        }
        if let Err(e) = start(app, &s) {
            eprintln!("pivos-shot: {e}");
        }
    });
    // GTK must not see our arguments
    app.run_with_args::<&str>(&[]);
    shared.result.get()
}

fn start(app: &gtk::Application, shared: &Rc<Shared>) -> Result<(), String> {
    let display = gdk::Display::default().ok_or("cannot open the display")?;
    let monitors: Vec<gdk::Monitor> =
        display.monitors().iter::<gdk::Monitor>().filter_map(Result::ok).collect();
    if monitors.is_empty() {
        return Err("no monitors".into());
    }
    // capture every output (in parallel) before any window of ours is on screen
    let mut running = Vec::new();
    for m in monitors {
        let name = m.connector().ok_or("a monitor without a connector name")?.to_string();
        let child = shot::start_output(&name)?;
        running.push((m, name, child));
    }
    let mut frozen = Vec::new();
    for (m, name, child) in running {
        let png = shot::finish_output(&name, child)?;
        let texture = gdk::Texture::from_bytes(&glib::Bytes::from_owned(png))
            .map_err(|e| format!("grim ({name}): unreadable image: {e}"))?;
        frozen.push((m, texture));
    }

    // the PivOS palette first, above the built-in defaults (below the user's gtk.css)
    if let Some(palette) = shot::palette_css(&shot::palette_path()) {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(&palette);
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
    }
    let css = gtk::CssProvider::new();
    css.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(
        &display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    for (m, texture) in frozen {
        let v = view(app, &m, texture, shared);
        shared.views.borrow_mut().push(v);
    }
    Ok(())
}

fn button(label: &str, tip: &str, shared: &Rc<Shared>, action: Action) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.set_tooltip_text(Some(tip));
    // keys go to the window, Enter must not press a focused button a second time
    b.set_focusable(false);
    let shared = shared.clone();
    b.connect_clicked(move |_| shared.act(action));
    b
}

fn toolbar(shared: &Rc<Shared>) -> gtk::Box {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    bar.add_css_class("bar");
    let copy = button("Copy", "Copy to the clipboard (Enter)", shared, Action::Copy);
    copy.add_css_class("primary");
    bar.append(&copy);
    bar.append(&button("Save", "Save to Pictures/Screenshots (Ctrl+S)", shared, Action::Save));
    bar.append(&button("Save as…", "Choose where to save (Ctrl+Shift+S)", shared, Action::SaveAs));
    let cancel = gtk::Button::with_label("✕");
    cancel.set_tooltip_text(Some("Cancel (Esc)"));
    cancel.set_focusable(false);
    {
        let shared = shared.clone();
        cancel.connect_clicked(move |_| shared.cancel());
    }
    bar.append(&cancel);
    bar.set_halign(gtk::Align::Start);
    bar.set_valign(gtk::Align::Start);
    bar.set_visible(false);
    bar
}

fn view(
    app: &gtk::Application,
    monitor: &gdk::Monitor,
    texture: gdk::Texture,
    shared: &Rc<Shared>,
) -> Rc<View> {
    let picture = gtk::Picture::for_paintable(&texture);
    picture.set_content_fit(gtk::ContentFit::Fill);
    picture.set_can_shrink(true);

    let area = gtk::DrawingArea::new();
    area.set_cursor_from_name(Some("crosshair"));
    let hint = gtk::Label::new(Some(
        "Drag to select an area  ·  Click for the whole screen  ·  Esc to cancel",
    ));
    hint.add_css_class("hint");
    hint.set_halign(gtk::Align::Center);
    hint.set_valign(gtk::Align::Start);
    hint.set_margin_top(32);
    hint.set_can_target(false);
    let bar = toolbar(shared);

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&picture));
    overlay.add_overlay(&area);
    overlay.add_overlay(&hint);
    overlay.add_overlay(&bar);

    let window = gtk::Window::builder()
        .application(app)
        .title("Screenshot")
        .decorated(false)
        .child(&overlay)
        .build();
    window.add_css_class("pivos-shot");

    let v = Rc::new(View {
        window,
        area,
        hint,
        bar,
        texture,
        sel: Cell::new(None),
        chosen: Cell::new(false),
        drag: Cell::new(Drag::Idle),
        cursor: Cell::new("crosshair"),
    });

    {
        let weak = Rc::downgrade(&v);
        v.area.set_draw_func(move |_, cr, w, h| {
            if let Some(v) = weak.upgrade() {
                draw(cr, (w as f64, h as f64), v.sel.get(), v.chosen.get(), v.image());
            }
        });
    }

    let drag = gtk::GestureDrag::new();
    drag.set_button(gdk::BUTTON_PRIMARY);
    {
        let (v, shared) = (v.clone(), shared.clone());
        drag.connect_drag_begin(move |_, x, y| {
            let hit = match v.sel.get() {
                Some(s) if v.chosen.get() => s.hit(x, y, GRIP),
                _ => Hit::Outside,
            };
            let d = match (hit, v.sel.get()) {
                (Hit::Inside, Some(s)) => Drag::Move(s),
                (Hit::Edge(e), Some(s)) => Drag::Resize(s, e),
                _ => {
                    shared.only(&v);
                    v.sel.set(None);
                    Drag::New((x, y))
                }
            };
            v.drag.set(d);
            v.chosen.set(false);
            v.bar.set_visible(false);
            v.hint.set_visible(false);
            v.area.queue_draw();
        });
    }
    {
        let v = v.clone();
        drag.connect_drag_update(move |_, dx, dy| {
            let size = v.size();
            let s = match v.drag.get() {
                Drag::Idle => return,
                Drag::New(a) => {
                    let b = (a.0 + dx, a.1 + dy);
                    Sel::new(
                        (a.0.clamp(0.0, size.0), a.1.clamp(0.0, size.1)),
                        (b.0.clamp(0.0, size.0), b.1.clamp(0.0, size.1)),
                    )
                }
                Drag::Move(s) => s.moved(dx, dy, size),
                Drag::Resize(s, e) => s.resized(e, dx, dy, size),
            };
            v.sel.set(Some(s));
            v.area.queue_draw();
        });
    }
    {
        let v = v.clone();
        drag.connect_drag_end(move |_, dx, dy| {
            let click = dx.abs() < CLICK && dy.abs() < CLICK;
            let size = v.size();
            let usable = |s: Sel| s.w() >= 1.0 && s.h() >= 1.0;
            let chosen = match (v.drag.replace(Drag::Idle), v.sel.get()) {
                (Drag::Idle, _) => return,
                // a click without a selection: the whole monitor
                (Drag::New(_), _) if click => Some(Sel::new((0.0, 0.0), size)),
                (Drag::New(_), s) => s.filter(|s| usable(*s)),
                // a move or resize that left nothing keeps the old selection
                (Drag::Move(old) | Drag::Resize(old, _), s) => {
                    Some(s.filter(|s| usable(*s) && !click).unwrap_or(old))
                }
            };
            match chosen {
                Some(s) => v.choose(s),
                None => v.clear(),
            }
        });
    }
    v.area.add_controller(drag);

    let motion = gtk::EventControllerMotion::new();
    {
        let v = v.clone();
        motion.connect_motion(move |_, x, y| {
            if matches!(v.drag.get(), Drag::Idle) {
                let hit = match v.sel.get() {
                    Some(s) if v.chosen.get() => s.hit(x, y, GRIP),
                    _ => Hit::Outside,
                };
                v.set_cursor(hit.cursor());
            }
        });
    }
    v.area.add_controller(motion);

    let right = gtk::GestureClick::new();
    right.set_button(gdk::BUTTON_SECONDARY);
    {
        let shared = shared.clone();
        right.connect_pressed(move |_, _, _, _| shared.cancel());
    }
    v.area.add_controller(right);

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let shared = shared.clone();
        keys.connect_key_pressed(move |_, key, _, state| {
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
            let action = match key.to_lower() {
                gdk::Key::Escape => {
                    shared.cancel();
                    return glib::Propagation::Stop;
                }
                gdk::Key::Return | gdk::Key::KP_Enter => Action::Copy,
                gdk::Key::c if ctrl => Action::Copy,
                gdk::Key::s if ctrl && shift => Action::SaveAs,
                gdk::Key::s if ctrl => Action::Save,
                _ => return glib::Propagation::Proceed,
            };
            shared.act(action);
            glib::Propagation::Stop
        });
    }
    v.window.add_controller(keys);
    {
        // closing one overlay (Alt+F4, the compositor) cancels the screenshot
        let shared = shared.clone();
        v.window.connect_close_request(move |_| {
            shared.cancel();
            glib::Propagation::Proceed
        });
    }
    v.window.fullscreen_on_monitor(monitor);
    v.window.present();
    v
}

/// Dims everything but the selection, outlines it, shows its size in pixels and, once it
/// is chosen, the handles for resizing.
fn draw(
    cr: &gtk::cairo::Context,
    (w, h): (f64, f64),
    sel: Option<Sel>,
    chosen: bool,
    image: (i32, i32),
) {
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.4);
    cr.rectangle(0.0, 0.0, w, h);
    let Some(s) = sel else {
        let _ = cr.fill();
        return;
    };
    cr.rectangle(s.x0, s.y0, s.w(), s.h());
    cr.set_fill_rule(gtk::cairo::FillRule::EvenOdd);
    let _ = cr.fill();
    if s.w() < 1.0 || s.h() < 1.0 {
        return;
    }

    cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
    cr.set_line_width(1.0);
    cr.rectangle(s.x0.floor() + 0.5, s.y0.floor() + 0.5, s.w().round() - 1.0, s.h().round() - 1.0);
    let _ = cr.stroke();
    if chosen {
        let (xm, ym) = ((s.x0 + s.x1) / 2.0, (s.y0 + s.y1) / 2.0);
        for (x, y) in [
            (s.x0, s.y0), (xm, s.y0), (s.x1, s.y0), (s.x1, ym),
            (s.x1, s.y1), (xm, s.y1), (s.x0, s.y1), (s.x0, ym),
        ] {
            cr.rectangle((x - 3.5).round(), (y - 3.5).round(), 7.0, 7.0);
        }
        cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.6);
        let _ = cr.stroke();
    }

    let Some(px) = shot::to_pixels(s, (w, h), image) else { return };
    let text = format!("{} × {}", px.w, px.h);
    cr.select_font_face("Sans", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
    cr.set_font_size(13.0);
    let Ok(ext) = cr.text_extents(&text) else { return };
    let (pad, box_h) = (6.0, 22.0);
    let box_w = ext.width() + 2.0 * pad;
    // above the selection, or inside it at the top when there is no room
    let bx = s.x0.min(w - box_w).max(0.0);
    let by = if s.y0 - 6.0 - box_h >= 0.0 { s.y0 - 6.0 - box_h } else { s.y0 + 6.0 };
    cr.set_source_rgba(0.09, 0.09, 0.09, 0.88);
    cr.rectangle(bx, by, box_w, box_h);
    let _ = cr.fill();
    cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
    cr.move_to(bx + pad - ext.x_bearing(), by + box_h / 2.0 - ext.height() / 2.0 - ext.y_bearing());
    let _ = cr.show_text(&text);
}

/// The part of the frozen picture inside `r` (pixels), without copying the pixels twice.
fn crop(texture: &gdk::Texture, r: Rect) -> gdk::Texture {
    let (w, h) = (texture.width(), texture.height());
    if r == (Rect { x: 0, y: 0, w, h }) {
        return texture.clone();
    }
    let stride = w as usize * 4;
    let mut data = vec![0u8; stride * h as usize];
    // GDK_MEMORY_DEFAULT: B8G8R8A8 premultiplied on little-endian machines
    texture.download(&mut data, stride);
    let all = glib::Bytes::from_owned(data);
    let start = r.y as usize * stride + r.x as usize * 4;
    let len = (r.h as usize - 1) * stride + r.w as usize * 4;
    let part = glib::Bytes::from_bytes(&all, start..start + len);
    gdk::MemoryTexture::new(r.w, r.h, gdk::MemoryFormat::B8g8r8a8Premultiplied, &part, stride)
        .upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a Wayland display (GTK must start): run inside labwc, e.g. tools/test-headless.sh.
    #[test]
    fn crop_keeps_the_right_pixels() {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() || gtk::init().is_err() {
            eprintln!("no display, crop test skipped");
            return;
        }
        // 4x3, pixel (x, y) = B x*10, G y*10, R 7, opaque
        let (w, h) = (4usize, 3usize);
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&[(x * 10) as u8, (y * 10) as u8, 7, 255]);
            }
        }
        let tex: gdk::Texture = gdk::MemoryTexture::new(
            w as i32,
            h as i32,
            gdk::MemoryFormat::B8g8r8a8Premultiplied,
            &glib::Bytes::from_owned(data),
            w * 4,
        )
        .upcast();
        let part = crop(&tex, Rect { x: 1, y: 1, w: 2, h: 2 });
        let back = gdk::Texture::from_bytes(&part.save_to_png_bytes()).unwrap();
        assert_eq!((back.width(), back.height()), (2, 2));
        let mut px = vec![0u8; 16];
        back.download(&mut px, 8);
        assert_eq!(px, [10, 10, 7, 255, 20, 10, 7, 255, 10, 20, 7, 255, 20, 20, 7, 255]);
        // the whole picture is not copied
        assert_eq!(crop(&tex, Rect { x: 0, y: 0, w: 4, h: 3 }), tex);
    }
}

//! Region mode: every monitor is captured first, then covered by a fullscreen window that
//! shows the frozen picture, dimmed. Dragging selects an area, a click takes the whole
//! monitor, Esc or a right click cancels. The selection is cut from the frozen picture,
//! so menus and tooltips that were open stay in the screenshot.

use crate::shot::{self, Rect};
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::process::ExitCode;
use std::rc::Rc;

const CSS: &str = "
window.pivos-shot { background: black; }
.hint {
  background: rgba(24, 24, 24, 0.88);
  color: white;
  padding: 8px 14px;
  border-radius: 6px;
  font-weight: bold;
}
";

/// A drag shorter than this (logical pixels) is a click.
const CLICK: f64 = 3.0;

struct Shared {
    copy: bool,
    windows: RefCell<Vec<gtk::Window>>,
    result: Cell<ExitCode>,
    done: Cell<bool>,
}

impl Shared {
    /// Closes all windows; the application quits with the last one.
    fn close(&self) {
        for w in self.windows.take() {
            w.close();
        }
    }

    fn cancel(self: &Rc<Self>) {
        if !self.done.replace(true) {
            eprintln!("pivos-shot: cancelled");
            self.result.set(ExitCode::from(1));
            self.close();
        }
    }

    fn take(self: &Rc<Self>, texture: &gdk::Texture, rect: Rect) {
        if self.done.replace(true) {
            return;
        }
        // hide first so the screen comes back at once, then save and copy
        for w in self.windows.borrow().iter() {
            w.set_visible(false);
        }
        let this = self.clone();
        let image = crop(texture, rect);
        glib::idle_add_local_once(move || {
            let saved = shot::new_path(&shot::screenshot_dir()).and_then(|path| {
                image
                    .save_to_png(&path)
                    .map(|()| path.clone())
                    .map_err(|e| format!("cannot save {}: {e}", path.display()))
            });
            this.result.set(match saved {
                Ok(path) => crate::done(&path, this.copy),
                Err(e) => crate::fail(&e),
            });
            this.close();
        });
    }
}

pub fn run(copy: bool) -> ExitCode {
    // GL and Vulkan renderers cost several times the memory of cairo
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }
    let app = gtk::Application::builder().application_id("org.pivos.Shot").build();
    let shared = Rc::new(Shared {
        copy,
        windows: RefCell::new(Vec::new()),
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

    let css = gtk::CssProvider::new();
    css.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(
        &display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    for (m, texture) in frozen {
        let w = window(app, &m, texture, shared);
        shared.windows.borrow_mut().push(w);
    }
    Ok(())
}

type Selection = Rc<Cell<Option<((f64, f64), (f64, f64))>>>;

fn window(
    app: &gtk::Application,
    monitor: &gdk::Monitor,
    texture: gdk::Texture,
    shared: &Rc<Shared>,
) -> gtk::Window {
    let image = (texture.width(), texture.height());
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

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&picture));
    overlay.add_overlay(&area);
    overlay.add_overlay(&hint);

    let sel: Selection = Rc::new(Cell::new(None));
    {
        let sel = sel.clone();
        area.set_draw_func(move |_, cr, w, h| draw(cr, w as f64, h as f64, sel.get(), image));
    }

    let drag = gtk::GestureDrag::new();
    drag.set_button(gdk::BUTTON_PRIMARY);
    {
        let (sel, area, hint) = (sel.clone(), area.clone(), hint.clone());
        drag.connect_drag_begin(move |_, x, y| {
            sel.set(Some(((x, y), (x, y))));
            hint.set_visible(false);
            area.queue_draw();
        });
    }
    {
        let (sel, area) = (sel.clone(), area.clone());
        drag.connect_drag_update(move |_, dx, dy| {
            if let Some((a, _)) = sel.get() {
                sel.set(Some((a, (a.0 + dx, a.1 + dy))));
                area.queue_draw();
            }
        });
    }
    {
        let (area, hint, shared) = (area.clone(), hint.clone(), shared.clone());
        drag.connect_drag_end(move |_, dx, dy| {
            let Some((a, _)) = sel.get() else { return };
            let rect = if dx.abs() < CLICK && dy.abs() < CLICK {
                Some(Rect { x: 0, y: 0, w: image.0, h: image.1 })
            } else {
                let view = (area.width() as f64, area.height() as f64);
                shot::to_pixels(a, (a.0 + dx, a.1 + dy), view, image)
            };
            match rect {
                Some(r) => shared.take(&texture, r),
                None => {
                    sel.set(None);
                    hint.set_visible(true);
                    area.queue_draw();
                }
            }
        });
    }
    area.add_controller(drag);

    let right = gtk::GestureClick::new();
    right.set_button(gdk::BUTTON_SECONDARY);
    {
        let shared = shared.clone();
        right.connect_pressed(move |_, _, _, _| shared.cancel());
    }
    area.add_controller(right);

    let window = gtk::Window::builder()
        .application(app)
        .title("Screenshot")
        .decorated(false)
        .child(&overlay)
        .build();
    window.add_css_class("pivos-shot");
    let keys = gtk::EventControllerKey::new();
    {
        let shared = shared.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                shared.cancel();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
    window.add_controller(keys);
    {
        // closing one overlay (Alt+F4, the compositor) cancels the screenshot
        let shared = shared.clone();
        window.connect_close_request(move |_| {
            shared.cancel();
            glib::Propagation::Proceed
        });
    }
    window.fullscreen_on_monitor(monitor);
    window.present();
    window
}

/// Dims everything but the selection, outlines it and shows its size in pixels.
fn draw(
    cr: &gtk::cairo::Context,
    w: f64,
    h: f64,
    sel: Option<((f64, f64), (f64, f64))>,
    image: (i32, i32),
) {
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.4);
    cr.rectangle(0.0, 0.0, w, h);
    let Some((a, b)) = sel else {
        let _ = cr.fill();
        return;
    };
    let (x, y) = (a.0.min(b.0), a.1.min(b.1));
    let (sw, sh) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
    cr.rectangle(x, y, sw, sh);
    cr.set_fill_rule(gtk::cairo::FillRule::EvenOdd);
    let _ = cr.fill();

    if sw >= 1.0 && sh >= 1.0 {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
        cr.set_line_width(1.0);
        cr.rectangle(x.floor() + 0.5, y.floor() + 0.5, sw.round().max(1.0) - 1.0, sh.round().max(1.0) - 1.0);
        let _ = cr.stroke();
    }

    let Some(px) = shot::to_pixels(a, b, (w, h), image) else { return };
    let text = format!("{} × {}", px.w, px.h);
    cr.select_font_face("Sans", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
    cr.set_font_size(13.0);
    let Ok(ext) = cr.text_extents(&text) else { return };
    let (pad, box_h) = (6.0, 22.0);
    let box_w = ext.width() + 2.0 * pad;
    // below the selection, or inside it at the bottom when there is no room
    let bx = x.min(w - box_w).max(0.0);
    let by = if y + sh + 6.0 + box_h <= h { y + sh + 6.0 } else { (y + sh - box_h - 6.0).max(0.0) };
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
        let file = std::env::temp_dir().join(format!("pivos-shot-test-{}.png", std::process::id()));
        part.save_to_png(&file).unwrap();
        let back = gdk::Texture::from_filename(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!((back.width(), back.height()), (2, 2));
        let mut px = vec![0u8; 16];
        back.download(&mut px, 8);
        assert_eq!(px, [10, 10, 7, 255, 20, 10, 7, 255, 10, 20, 7, 255, 20, 20, 7, 255]);
        // the whole picture is not copied
        assert_eq!(crop(&tex, Rect { x: 0, y: 0, w: 4, h: 3 }), tex);
    }
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod cli;
mod icones;
mod model;
mod tray;
mod veille;

use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Window, WindowId, WindowLevel};

/// Rendu CPU (comme les autres apps) : pas de contexte GPU, ~0 % au repos.
struct Gfx {
    window: Rc<Window>,
    egui: egui_winit::State,
    _context: softbuffer::Context<Rc<Window>>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    renderer: EguiSoftwareRender,
}

enum UserEvent {
    RepaintAt(Instant),
    Tray(tray::Event),
    Veille(veille::Signal),
    Args(Vec<String>),
}

struct Runner {
    ctx: egui::Context,
    gfx: Option<Gfx>,
    app: Option<app::App>,
    next_repaint: Option<Instant>,
    visible: bool,
    start_hidden: bool,
    /// fermée par perte du focus (le clic sur l'icône qui suit ne doit pas la rouvrir)
    cachee_a: Option<Instant>,
    hauteur: f32,
    frames: u32,
}

fn hwnd_of(w: &Window) -> isize {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match w.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

impl Runner {
    fn paint(&mut self) {
        let (Some(gfx), Some(app)) = (self.gfx.as_mut(), self.app.as_mut()) else { return };
        let size = gfx.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        let mut raw = gfx.egui.take_egui_input(&gfx.window);
        socle::testmode::prepare_input(&mut raw);
        let out = self.ctx.run_ui(raw, |ui| app.frame(ui));
        gfx.egui.handle_platform_output(&gfx.window, out.platform_output);
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        if gfx.surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = gfx.surface.buffer_mut() else { return };
        buf.fill(app.pal.clear_u32());
        {
            let px: &mut [[u8; 4]] = bytemuck::cast_slice_mut(&mut buf[..]);
            let mut target = BufferMutRef::new(px, w.get() as usize, h.get() as usize);
            gfx.renderer.render(&mut target, &prims, &out.textures_delta, out.pixels_per_point);
        }
        let _ = buf.present();
        self.frames += 1;
        // essais : `MIXEUR_CAPTURE=fichier.png` avec le mode test → capture PrintWindow puis sortie
        if socle::testmode::enabled() {
            if let Some(f) = std::env::var_os("MIXEUR_CAPTURE") {
                if self.frames == 8 {
                    if let Some(g) = &self.gfx {
                        if let Some((w, h, px)) = socle::testmode::capture(hwnd_of(&g.window)) {
                            let _ = image::save_buffer(&f, &px, w, h, image::ColorType::Rgba8);
                        }
                    }
                    std::process::exit(0);
                }
                self.redraw();
            }
        }
        self.after();
    }

    fn after(&mut self) {
        let Some(app) = self.app.as_mut() else { return };
        let out = std::mem::take(&mut app.out);
        if out.quit {
            self.quit();
        }
        if out.hide {
            self.hide();
        }
        if let Some(h) = out.hauteur {
            self.hauteur = h;
            self.placer();
        }
    }

    /// Taille au contenu et coin bas-droit, au-dessus de l'horloge.
    fn placer(&self) {
        let Some(g) = &self.gfx else { return };
        let k = g.window.scale_factor();
        let h = self.hauteur.clamp(120.0, 900.0) as f64;
        let _ = g.window.request_inner_size(LogicalSize::new(app::LARGEUR as f64, h));
        let (_, _, r, b) = tray::zone_travail();
        let m = (12.0 * k) as i32;
        let (pw, ph) = ((app::LARGEUR as f64 * k) as i32, (h * k) as i32);
        g.window.set_outer_position(PhysicalPosition::new(r - pw - m, b - ph - m));
    }

    fn quit(&mut self) {
        if let Some(a) = self.app.as_mut() {
            a.flush();
        }
        tray::stop();
        std::process::exit(0);
    }

    fn hide(&mut self) {
        if let Some(g) = &self.gfx {
            if !socle::testmode::enabled() {
                g.window.set_visible(false);
            }
        }
        if let Some(a) = self.app.as_mut() {
            a.flush();
        }
        self.visible = false;
    }

    fn show(&mut self) {
        let Some(g) = &self.gfx else { return };
        if let Some(a) = self.app.as_mut() {
            a.on_show();
        }
        self.placer();
        if !socle::testmode::enabled() {
            g.window.set_visible(true);
            g.window.focus_window();
        }
        self.visible = true;
        g.window.request_redraw();
    }

    fn basculer(&mut self) {
        if self.visible {
            self.hide();
        } else if self.cachee_a.is_none_or(|t| t.elapsed() > Duration::from_millis(300)) {
            self.show();
        }
    }

    fn redraw(&self) {
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }
}

impl ApplicationHandler<UserEvent> for Runner {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let test = socle::testmode::enabled();
        let attrs = Window::default_attributes()
            .with_title("Mixeur")
            .with_inner_size(LogicalSize::new(app::LARGEUR as f64, 320.0))
            .with_decorations(false)
            .with_resizable(false)
            .with_skip_taskbar(true)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_window_icon(window_icon())
            .with_visible(false)
            .with_active(false);
        let window = Rc::new(el.create_window(attrs).expect("création de la fenêtre"));
        if test {
            socle::testmode::hide(hwnd_of(&window));
        }
        let context = softbuffer::Context::new(window.clone()).expect("softbuffer");
        let surface = softbuffer::Surface::new(&context, window.clone()).expect("surface");
        let egui = egui_winit::State::new(self.ctx.clone(), egui::ViewportId::ROOT, &*window, Some(window.scale_factor() as f32), None, Some(4096));
        let renderer = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
        let reglages: model::Reglages = socle::settings::load_from(&model::chemin());
        // règle n° 0 : en mode test, jamais l'audio réel
        let audio: Box<dyn audio::Audio> = if test {
            Box::new(audio::Faux::demo())
        } else {
            match audio::wasapi::Wasapi::new() {
                Ok(w) => Box::new(w),
                Err(e) => {
                    eprintln!("audio indisponible : {e}");
                    Box::new(audio::Faux(Default::default()))
                }
            }
        };
        let mut a = app::App::new(&self.ctx, audio, reglages);
        if let Some(msg) = socle::crash::pending("Mixeur") {
            a.toasts.error(msg);
        }
        if !test {
            tray::autostart(a.moteur.reglages.demarrage_windows);
            if let Some((m, vk)) = model::parse_raccourci(&a.moteur.reglages.raccourci) {
                tray::set_hotkey(m, vk);
            }
        }
        self.app = Some(a);
        self.gfx = Some(Gfx { window, egui, _context: context, surface, renderer });
        socle::update::confirm_started();
        if test || !self.start_hidden {
            self.show();
        }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(gfx) = self.gfx.as_mut() else { return };
        let resp = gfx.egui.on_window_event(&gfx.window, &event);
        match event {
            WindowEvent::CloseRequested => self.hide(),
            WindowEvent::Focused(false) if self.visible && !socle::testmode::enabled() => {
                self.cachee_a = Some(Instant::now());
                self.hide();
            }
            WindowEvent::RedrawRequested => self.paint(),
            _ => {
                if resp.repaint {
                    gfx.window.request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, ev: UserEvent) {
        let Some(a) = self.app.as_mut() else { return };
        match ev {
            UserEvent::RepaintAt(t) => {
                if self.visible {
                    if t <= Instant::now() {
                        self.redraw();
                    } else {
                        self.next_repaint = Some(self.next_repaint.map_or(t, |n| n.min(t)));
                    }
                }
            }
            UserEvent::Tray(e) => match e {
                tray::Event::Basculer => self.basculer(),
                tray::Event::Molette(n) => {
                    let t = a.molette_icone(n);
                    if !self.visible {
                        tray::toast(&t);
                    }
                    self.redraw();
                }
                tray::Event::Raccourci | tray::Event::SortieSuivante => {
                    let t = a.sortie_suivante();
                    tray::toast(&t);
                    self.redraw();
                }
                tray::Event::RaccourciRefuse => {
                    a.toasts.error(format!("Raccourci {} déjà pris par une autre app", a.moteur.reglages.raccourci));
                    tray::toast("Raccourci de Mixeur déjà pris");
                }
                tray::Event::PremierPlan(pid, app) => {
                    if let Some(t) = a.premier_plan(pid, &app) {
                        tray::toast(&t);
                    }
                }
                tray::Event::Fin(pid) => a.fin(pid),
                tray::Event::Quitter => self.quit(),
            },
            UserEvent::Veille(s) => {
                match s {
                    veille::Signal::NouvelleSession => a.rafraichir(),
                    veille::Signal::Peripheriques => a.peripheriques(),
                }
                self.redraw();
            }
            UserEvent::Args(args) => {
                if args.iter().any(|x| x == "--demarrage") {
                    return;
                }
                self.show();
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let mut next = self.next_repaint;
        if let Some(a) = self.app.as_mut() {
            if let Some(w) = a.tick() {
                let t = Instant::now() + w;
                next = Some(next.map_or(t, |n| n.min(t)));
            }
        }
        if let Some(t) = self.next_repaint {
            if t <= Instant::now() {
                self.next_repaint = None;
                if self.visible {
                    self.redraw();
                }
            }
        }
        match next {
            Some(t) if t > Instant::now() => el.set_control_flow(ControlFlow::WaitUntil(t)),
            Some(_) => el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(16))),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        if let Some(a) = self.app.as_mut() {
            a.flush();
        }
        tray::stop();
    }
}

fn window_icon() -> Option<winit::window::Icon> {
    let img = image::load_from_memory(include_bytes!("../assets/icon64.png")).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    winit::window::Icon::from_rgba(img.into_raw(), w, h).ok()
}

/// Sortie console pour la CLI (l'exe est en sous-système « windows »).
fn console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn main() {
    socle::crash::install("Mixeur", env!("CARGO_PKG_VERSION"));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let test = socle::testmode::enabled();
    // commandes sans fenêtre (Stream Deck, Lanceur) : jamais d'interface ici
    if cli::est_commande(&args) {
        console();
        let r = if test {
            cli::run(&args, &audio::Faux::demo(), &model::chemin())
        } else {
            match audio::wasapi::Wasapi::new() {
                Ok(w) => cli::run(&args, &w, &model::chemin()),
                Err(e) => (1, format!("audio indisponible : {e}")),
            }
        };
        if r.0 == 0 { println!("{}", r.1) } else { eprintln!("{}", r.1) }
        std::process::exit(r.0);
    }
    socle::update::rollback_on_panic();
    if socle::update::startup() == socle::update::Startup::RolledBack {
        return;
    }
    socle::update::cleanup_old();
    let start_hidden = args.iter().any(|a| a == "--demarrage");
    let mut instance = None;
    if test {
        socle::testmode::low_priority();
    } else {
        match socle::instance::start("Mixeur", &args) {
            socle::instance::Start::Forwarded => return,
            socle::instance::Start::Primary(i) => instance = Some(i),
            socle::instance::Start::Alone => {}
        }
    }
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().expect("boucle d’événements");
    let proxy = event_loop.create_proxy();
    if let Some(i) = instance {
        let p = proxy.clone();
        i.listen(move |a| {
            let _ = p.send_event(UserEvent::Args(a));
        });
    }
    if !test {
        let p = proxy.clone();
        tray::start(Box::new(move |e| {
            let _ = p.send_event(UserEvent::Tray(e));
        }));
        let p = std::sync::Mutex::new(proxy.clone());
        veille::start(move |s| {
            if let Ok(p) = p.lock() {
                let _ = p.send_event(UserEvent::Veille(s));
            }
        });
    }
    let ctx = egui::Context::default();
    let p2 = proxy.clone();
    ctx.set_request_repaint_callback(move |info| {
        let _ = p2.send_event(UserEvent::RepaintAt(Instant::now() + info.delay));
    });
    let mut runner = Runner { ctx, gfx: None, app: None, next_repaint: None, visible: false, start_hidden, cachee_a: None, hauteur: 320.0, frames: 0 };
    let _ = event_loop.run_app(&mut runner);
}

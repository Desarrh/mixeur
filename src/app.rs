//! Fenêtre compacte : sortie, volume général, une ligne par app, réglages et profils.
//! Le dessin collecte des actions, appliquées ensuite (convention des apps).

use crate::audio::{Audio, Session, Sortie};
use crate::model::*;
use crate::tray;
use egui::{CornerRadius, Rect, Sense, TextureHandle, Ui, vec2};
use socle::icons::{self, Icon, Look};
use socle::theme::{self, Palette as Colors};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub static UPDATER: socle::update::Updater = socle::update::Updater { repo: "Desarrh/mixeur", current: env!("CARGO_PKG_VERSION"), asset_suffix: "windows-x64.zip", exe_name: Some("Mixeur.exe") };

pub const LARGEUR: f32 = 380.0;
const PAS: f32 = 0.02;

/// Ce que l'app demande à la boucle de fenêtre.
#[derive(Default)]
pub struct Out {
    pub hide: bool,
    pub quit: bool,
    pub hauteur: Option<f32>,
}

enum Action {
    Sortie(String),
    General(f32),
    GeneralMuet(bool),
    Volume(String, f32),
    Muet(String, bool),
    Theme,
    Reglages,
    Raccourci,
    Demarrage(bool),
    NouveauProfil,
    SupprimerProfil(usize),
    ProfilModifie(usize),
    Installer,
    Quitter,
}

pub struct App {
    pub audio: Box<dyn Audio>,
    pub moteur: Moteur,
    pub pal: Colors,
    dark: bool,
    pub toasts: socle::ui::Toasts,
    pub out: Out,
    sessions: Vec<Session>,
    sorties: Vec<Sortie>,
    general: (f32, bool),
    cretes: (f32, Vec<(String, f32)>),
    vues: Vec<String>,
    icones: HashMap<String, Option<TextureHandle>>,
    dernier_lu: Instant,
    reglages_ouverts: bool,
    raccourci: String,
    regles: Vec<String>,
    molette: f32,
    sale_depuis: Option<Instant>,
    /// dernière app au premier plan (pour pré-remplir un nouveau profil)
    pub dernier_premier_plan: String,
    maj: Option<socle::update::Release>,
    maj_rx: Option<std::sync::mpsc::Receiver<Option<socle::update::Release>>>,
    bas: f32,
}

fn arrondi_pct(v: f32) -> String {
    format!("{} %", pct(v))
}

impl App {
    pub fn new(ctx: &egui::Context, audio: Box<dyn Audio>, reglages: Reglages) -> Self {
        theme::install_fonts(ctx);
        let dark = reglages.sombre.unwrap_or_else(|| theme::system_dark(ctx));
        let pal = theme::palette(dark);
        theme::apply(ctx, &pal);
        let raccourci = reglages.raccourci.clone();
        let regles = reglages.profils.iter().map(|p| regles_texte(&p.regles)).collect();
        let mut a = App {
            audio,
            moteur: Moteur::new(reglages),
            pal,
            dark,
            toasts: Default::default(),
            out: Out::default(),
            sessions: vec![],
            sorties: vec![],
            general: (0.0, false),
            cretes: (0.0, vec![]),
            vues: vec![],
            icones: HashMap::new(),
            dernier_lu: Instant::now(),
            reglages_ouverts: false,
            raccourci,
            regles,
            molette: 0.0,
            sale_depuis: None,
            dernier_premier_plan: String::new(),
            maj: None,
            maj_rx: None,
            bas: 0.0,
        };
        // essais : `MIXEUR_REGLAGES=1` avec le mode test ouvre les réglages
        a.reglages_ouverts = socle::testmode::enabled() && std::env::var_os("MIXEUR_REGLAGES").is_some();
        a.rafraichir();
        a
    }

    /// Relit l'état audio et applique mémoire et profils aux nouvelles sessions.
    pub fn rafraichir(&mut self) {
        match self.audio.sessions() {
            Ok(s) => {
                self.moteur.synchroniser(&*self.audio, &s, &mut self.vues);
                // relire si on vient d'appliquer un volume mémorisé
                self.sessions = self.audio.sessions().unwrap_or(s);
            }
            Err(e) => self.toasts.error(format!("Sessions audio : {e}")),
        }
        self.sorties = self.audio.sorties().unwrap_or_default();
        self.general = self.audio.general().unwrap_or((0.0, false));
        self.dernier_lu = Instant::now();
        self.maj_tip();
    }

    pub fn peripheriques(&mut self) {
        self.audio.oublier();
        self.rafraichir();
    }

    fn maj_tip(&self) {
        let s = self.sorties.iter().find(|s| s.defaut).map(|s| nom_court(&s.nom)).unwrap_or("aucune sortie");
        let m = if self.general.1 { " (muet)" } else { "" };
        tray::set_tip(&format!("Mixeur — {s} · {}{m}", arrondi_pct(self.general.0)));
    }

    pub fn on_show(&mut self) {
        self.rafraichir();
        if socle::update::due(0) && self.maj_rx.is_none() && !socle::testmode::enabled() {
            let (tx, rx) = std::sync::mpsc::channel();
            self.maj_rx = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(UPDATER.check().ok().flatten());
            });
        }
    }

    /// Molette sur l'icône : volume général.
    pub fn molette_icone(&mut self, crans: i32) -> String {
        let (g, _) = self.audio.general().unwrap_or(self.general);
        let v = (g + crans as f32 * PAS).clamp(0.0, 1.0);
        if let Err(e) = self.audio.set_general(v) {
            return format!("Volume : {e}");
        }
        self.general = (v, false);
        self.maj_tip();
        format!("Volume {}", arrondi_pct(v))
    }

    /// Raccourci ou menu : sortie suivante. Renvoie le texte du toast.
    pub fn sortie_suivante(&mut self) -> String {
        let sorties = self.audio.sorties().unwrap_or_default();
        let Some(s) = choisir_sortie(&sorties, "suivante").cloned() else {
            return "Une seule sortie audio".into();
        };
        match self.audio.set_sortie(&s.id) {
            Ok(()) => {
                self.rafraichir();
                format!("Sortie : {}", nom_court(&s.nom))
            }
            Err(e) => e,
        }
    }

    pub fn premier_plan(&mut self, pid: u32, app: &str) -> Option<String> {
        if !matches!(app, "mixeur" | "explorer" | "shellexperiencehost" | "searchhost" | "startmenuexperiencehost") {
            self.dernier_premier_plan = app.to_string();
        }
        let nom = self.moteur.premier_plan(&*self.audio, app, pid)?;
        tray::attendre_fin(pid);
        self.rafraichir();
        Some(format!("Profil {nom}"))
    }

    pub fn fin(&mut self, pid: u32) {
        if self.moteur.fin(&*self.audio, pid).is_some() {
            self.rafraichir();
        }
    }

    /// Enregistre les réglages une seconde après le dernier changement. Renvoie le prochain réveil.
    pub fn tick(&mut self) -> Option<Duration> {
        if !self.moteur.sale {
            return None;
        }
        let t = *self.sale_depuis.get_or_insert_with(Instant::now);
        let reste = Duration::from_secs(1).saturating_sub(t.elapsed());
        if reste.is_zero() {
            self.flush();
            None
        } else {
            Some(reste)
        }
    }

    pub fn flush(&mut self) {
        if !self.moteur.sale {
            return;
        }
        self.moteur.sale = false;
        self.sale_depuis = None;
        if let Err(e) = socle::settings::save_to(&chemin(), &self.moteur.reglages) {
            self.toasts.error(format!("Réglages non enregistrés : {e}"));
        }
    }

    fn icone(&mut self, ctx: &egui::Context, s: &Session) -> Option<TextureHandle> {
        let exe = s.exe.as_ref()?;
        self.icones
            .entry(s.app.clone())
            .or_insert_with(|| {
                let (w, h, px) = crate::icones::exe(exe)?;
                Some(ctx.load_texture(&s.app, egui::ColorImage::from_rgba_unmultiplied([w, h], &px), egui::TextureOptions::LINEAR))
            })
            .clone()
    }

    // --- dessin ------------------------------------------------------------------------------

    pub fn frame(&mut self, ui: &mut Ui) {
        if self.dernier_lu.elapsed() > Duration::from_secs(1) {
            self.rafraichir();
        }
        if let Some(rx) = &self.maj_rx {
            if let Ok(r) = rx.try_recv() {
                self.maj = r;
            }
        }
        self.cretes = self.audio.cretes();
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.out.hide = true;
        }
        let mut actions = vec![];
        let pal = self.pal.clone();
        let haut = ui.cursor().top();
        egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
            ui.set_width(LARGEUR - 20.0);
            self.dessiner(ui, &ctx, &mut actions);
        });
        let h = ui.min_rect().bottom() - haut;
        if (h - self.bas).abs() > 0.5 {
            self.bas = h;
            self.out.hauteur = Some(h);
        }
        self.toasts.ui(ui, &pal);
        for a in actions {
            let theme = matches!(a, Action::Theme);
            self.appliquer(a);
            if theme {
                theme::apply(&ctx, &self.pal);
            }
        }
        // vumètre : ~20 images/s, seulement fenêtre ouverte
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    fn dessiner(&mut self, ui: &mut Ui, ctx: &egui::Context, act: &mut Vec<Action>) {
        let pal = self.pal.clone();
        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
        // sorties
        socle::ui::section_header(ui, &pal, "SORTIE");
        for s in &self.sorties {
            let r = ui.add_sized([LARGEUR - 20.0, 26.0], egui::Button::selectable(s.defaut, nom_court(&s.nom)).right_text(""));
            if r.on_hover_text(&s.nom).clicked() && !s.defaut {
                act.push(Action::Sortie(s.id.clone()));
            }
        }
        if self.sorties.is_empty() {
            ui.label(egui::RichText::new("Aucune sortie audio active").color(pal.muted));
        }
        ui.add_space(6.0);
        // général
        let (g, gm) = self.general;
        let r = ligne(ui, &pal, None, Icon::Volume, "Général", g, gm, self.cretes.0, &mut self.molette);
        if let Some(v) = r.0 {
            act.push(Action::General(v));
        }
        if r.1 {
            act.push(Action::GeneralMuet(!gm));
        }
        ui.add_space(6.0);
        socle::ui::section_header(ui, &pal, "APPLICATIONS");
        if self.sessions.is_empty() {
            ui.label(egui::RichText::new("Aucune app ne joue de son").color(pal.muted));
        }
        let sessions = self.sessions.clone();
        for s in &sessions {
            let tex = self.icone(ctx, s);
            let crete = self.cretes.1.iter().find(|(a, _)| *a == s.app).map_or(0.0, |x| x.1);
            let ic = if s.app == "systeme" { Icon::Settings } else { Icon::Audio };
            let r = ligne(ui, &pal, tex.as_ref(), ic, &s.nom, s.volume, s.muet, crete, &mut self.molette);
            if let Some(v) = r.0 {
                act.push(Action::Volume(s.app.clone(), v));
            }
            if r.1 {
                act.push(Action::Muet(s.app.clone(), !s.muet));
            }
        }
        ui.add_space(4.0);
        // pied
        ui.horizontal(|ui| {
            let look = if self.reglages_ouverts { Look::active(&pal) } else { Look::tool(&pal) };
            if icons::button(ui, Icon::Settings, 26.0, look, "Réglages et profils").clicked() {
                act.push(Action::Reglages);
            }
            if icons::button(ui, if self.dark { Icon::Sun } else { Icon::Moon }, 26.0, Look::tool(&pal), "Thème clair / sombre").clicked() {
                act.push(Action::Theme);
            }
            if let Some(a) = &self.moteur.actif {
                ui.label(egui::RichText::new(format!("Profil : {}", a.nom)).color(pal.live).size(12.5));
            }
            if let Some(m) = &self.maj {
                if ui.small_button(format!("Mettre à jour ({})", m.tag)).clicked() {
                    act.push(Action::Installer);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icons::button(ui, Icon::Power, 26.0, Look::tool(&pal), "Quitter Mixeur").clicked() {
                    act.push(Action::Quitter);
                }
            });
        });
        if self.reglages_ouverts {
            self.dessiner_reglages(ui, act);
        }
    }

    fn dessiner_reglages(&mut self, ui: &mut Ui, act: &mut Vec<Action>) {
        let pal = self.pal.clone();
        socle::ui::section_header(ui, &pal, "RÉGLAGES");
        ui.horizontal(|ui| {
            ui.label("Sortie suivante :");
            let r = ui.add(egui::TextEdit::singleline(&mut self.raccourci).desired_width(110.0));
            if r.lost_focus() && self.raccourci != self.moteur.reglages.raccourci {
                act.push(Action::Raccourci);
            }
        });
        let mut d = self.moteur.reglages.demarrage_windows;
        if ui.checkbox(&mut d, "Démarrer avec Windows").changed() {
            act.push(Action::Demarrage(d));
        }
        socle::ui::section_header(ui, &pal, "PROFILS (APP AU PREMIER PLAN)");
        ui.label(egui::RichText::new("Nom · exe déclencheur · règles « discord 80, valorant 60 »").color(pal.muted).size(12.0));
        let n = self.moteur.reglages.profils.len();
        self.regles.resize(n, String::new());
        for i in 0..n {
            let mut change = false;
            ui.horizontal(|ui| {
                let p = &mut self.moteur.reglages.profils[i];
                change |= ui.add(egui::TextEdit::singleline(&mut p.nom).desired_width(90.0).hint_text("Nom")).lost_focus();
                change |= ui.add(egui::TextEdit::singleline(&mut p.declencheur).desired_width(90.0).hint_text("valorant")).lost_focus();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icons::button(ui, Icon::Trash, 22.0, Look::tool(&pal), "Supprimer le profil").clicked() {
                        act.push(Action::SupprimerProfil(i));
                    }
                });
            });
            change |= ui.add(egui::TextEdit::singleline(&mut self.regles[i]).desired_width(LARGEUR - 20.0).hint_text("discord 80, valorant 60")).lost_focus();
            if change {
                act.push(Action::ProfilModifie(i));
            }
            ui.add_space(4.0);
        }
        if ui.button("+ Nouveau profil").clicked() {
            act.push(Action::NouveauProfil);
        }
    }

    fn appliquer(&mut self, a: Action) {
        let r = match a {
            Action::Sortie(id) => self.audio.set_sortie(&id).map(|_| self.rafraichir()),
            Action::General(v) => self.audio.set_general(v).map(|_| {
                self.general = (v, if v > 0.0 { false } else { self.general.1 });
                self.maj_tip();
            }),
            Action::GeneralMuet(m) => self.audio.set_general_muet(m).map(|_| {
                self.general.1 = m;
                self.maj_tip();
            }),
            Action::Volume(app, v) => self.moteur.regler(&*self.audio, &app, v).map(|_| {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.app == app) {
                    s.volume = v;
                }
            }),
            Action::Muet(app, m) => self.audio.set_muet(&app, m).map(|_| {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.app == app) {
                    s.muet = m;
                }
            }),
            Action::Theme => {
                self.dark = !self.dark;
                self.pal = theme::palette(self.dark);
                self.moteur.reglages.sombre = Some(self.dark);
                self.moteur.sale = true;
                Ok(())
            }
            Action::Reglages => {
                self.reglages_ouverts = !self.reglages_ouverts;
                Ok(())
            }
            Action::Raccourci => match parse_raccourci(&self.raccourci) {
                Some((m, vk)) => {
                    tray::set_hotkey(m, vk);
                    self.moteur.reglages.raccourci = self.raccourci.clone();
                    self.moteur.sale = true;
                    self.toasts.ok(format!("Raccourci : {}", self.raccourci));
                    Ok(())
                }
                None => Err(format!("Raccourci invalide : « {} » (ex. Ctrl+Alt+S)", self.raccourci)),
            },
            Action::Demarrage(on) => {
                self.moteur.reglages.demarrage_windows = on;
                self.moteur.sale = true;
                if !socle::testmode::enabled() {
                    tray::autostart(on);
                }
                Ok(())
            }
            Action::NouveauProfil => {
                let d = self.dernier_premier_plan.clone();
                let nom = if d.is_empty() { "Profil".to_string() } else { d.clone() };
                self.moteur.reglages.profils.push(Profil { nom, declencheur: d, regles: vec![] });
                self.regles.push(String::new());
                self.moteur.sale = true;
                Ok(())
            }
            Action::SupprimerProfil(i) => {
                if i < self.moteur.reglages.profils.len() {
                    self.moteur.reglages.profils.remove(i);
                    self.regles.remove(i);
                    self.moteur.sale = true;
                }
                Ok(())
            }
            Action::ProfilModifie(i) => {
                self.moteur.sale = true;
                match parse_regles(&self.regles[i]) {
                    Ok(r) => {
                        let p = &mut self.moteur.reglages.profils[i];
                        p.declencheur = crate::audio::cle(p.declencheur.trim());
                        p.regles = r;
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            }
            Action::Installer => {
                if let Some(m) = self.maj.take() {
                    self.flush();
                    match UPDATER.install(&m, &|_| {}).and_then(|exe| socle::update::relaunch(&exe)) {
                        Ok(()) => {
                            self.out.quit = true;
                            Ok(())
                        }
                        Err(e) => Err(format!("Mise à jour : {e}")),
                    }
                } else {
                    Ok(())
                }
            }
            Action::Quitter => {
                self.out.quit = true;
                Ok(())
            }
        };
        if let Err(e) = r {
            self.toasts.error(e);
        }
    }
}

/// Une ligne : icône, nom, curseur avec vumètre, pourcentage, sourdine.
/// Renvoie (nouveau volume, clic sur sourdine). Molette sur la ligne = ±2 %.
#[allow(clippy::too_many_arguments)]
fn ligne(ui: &mut Ui, pal: &Colors, tex: Option<&TextureHandle>, ic: Icon, nom: &str, vol: f32, muet: bool, crete: f32, accu: &mut f32) -> (Option<f32>, bool) {
    let mut out = (None, false);
    let r = ui.horizontal(|ui| {
        ui.set_height(32.0);
        let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
        match tex {
            Some(t) => {
                egui::Image::new(t).paint_at(ui, rect);
            }
            None => icons::paint(ui.painter(), rect, ic, pal.muted),
        }
        let couleur = if muet { pal.muted } else { pal.text };
        ui.allocate_ui_with_layout(vec2(92.0, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_width(92.0);
            ui.add(egui::Label::new(egui::RichText::new(nom).color(couleur)).truncate()).on_hover_text(nom);
        });
        let mut p = vol * 100.0;
        ui.spacing_mut().slider_width = 150.0;
        let s = ui.add(egui::Slider::new(&mut p, 0.0..=100.0).show_value(false));
        if s.changed() {
            out.0 = Some(p / 100.0);
        }
        // vumètre fin sous le curseur
        let b = s.rect;
        let barre = Rect::from_min_size(egui::pos2(b.left(), b.bottom() + 1.0), vec2(b.width(), 3.0));
        ui.painter().rect_filled(barre, CornerRadius::same(1), pal.soft);
        let c = if muet { 0.0 } else { crete.clamp(0.0, 1.0) };
        if c > 0.005 {
            let plein = Rect::from_min_size(barre.min, vec2(b.width() * c, 3.0));
            ui.painter().rect_filled(plein, CornerRadius::same(1), if c > 0.95 { pal.live } else { pal.accent });
        }
        ui.add_sized([38.0, 24.0], egui::Label::new(egui::RichText::new(arrondi_pct(vol)).color(pal.muted).size(12.5)));
        let ic = if muet { Icon::Mute } else { Icon::Volume };
        let look = if muet { Look::active(pal) } else { Look::tool(pal) };
        if icons::button(ui, ic, 24.0, look, if muet { "Rétablir le son" } else { "Couper le son" }).clicked() {
            out.1 = true;
        }
    });
    // molette sur la ligne
    if r.response.contains_pointer() {
        let d: f32 = ui.input(|i| {
            i.events
                .iter()
                .map(|e| match e {
                    egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta, .. } => delta.y,
                    egui::Event::MouseWheel { delta, .. } => delta.y / 50.0,
                    _ => 0.0,
                })
                .sum()
        });
        *accu += d;
        let crans = accu.trunc();
        if crans != 0.0 {
            *accu -= crans;
            out.0 = Some((out.0.unwrap_or(vol) + crans * PAS).clamp(0.0, 1.0));
        }
    }
    out
}

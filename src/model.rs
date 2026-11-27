//! Réglages, analyse des commandes et moteur de profils. Aucun appel système : tout passe
//! par le trait `Audio`, ce qui permet de tout tester avec `Faux`.

use crate::audio::{Audio, Session, Sortie};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Regle {
    pub app: String,
    pub volume: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profil {
    pub nom: String,
    /// exe qui déclenche le profil quand il passe au premier plan (ex. `valorant`)
    pub declencheur: String,
    pub regles: Vec<Regle>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reglages {
    /// volume mémorisé de chaque app (0..100)
    pub volumes: BTreeMap<String, u8>,
    pub profils: Vec<Profil>,
    pub raccourci: String,
    pub demarrage_windows: bool,
    /// None = suivre Windows
    pub sombre: Option<bool>,
}

impl Default for Reglages {
    fn default() -> Self {
        Reglages {
            volumes: BTreeMap::new(),
            profils: vec![],
            raccourci: "Ctrl+Alt+S".into(),
            demarrage_windows: true,
            sombre: None,
        }
    }
}

/// `%APPDATA%\Mixeur\settings.json` ; `MIXEUR_DIR` pour les tests et essais.
pub fn chemin() -> PathBuf {
    let dir = std::env::var_os("MIXEUR_DIR").map(PathBuf::from).unwrap_or_else(|| socle::paths::config_dir("Mixeur"));
    dir.join("settings.json")
}

pub fn pct(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// `50` → 0,5 ; `+5` / `-5` relatifs à `actuel`. Borné à 0..1.
pub fn parse_volume(s: &str, actuel: f32) -> Option<f32> {
    let s = s.trim().trim_end_matches('%');
    let rel = s.starts_with('+') || s.starts_with('-');
    let n: f32 = s.parse().ok()?;
    if !n.is_finite() {
        return None;
    }
    let v = if rel { actuel + n / 100.0 } else { n / 100.0 };
    Some(v.clamp(0.0, 1.0))
}

pub fn plier(s: &str) -> String {
    socle::fuzzy::fold(s)
}

/// App désignée par l'utilisateur : clé exacte, puis début, puis contenu (clé ou nom affiché).
pub fn trouver_app<'a>(sessions: &'a [Session], q: &str) -> Option<&'a Session> {
    let q = plier(q.trim().trim_end_matches(".exe"));
    if q.is_empty() {
        return None;
    }
    sessions
        .iter()
        .find(|s| plier(&s.app) == q)
        .or_else(|| sessions.iter().find(|s| plier(&s.app).starts_with(&q) || plier(&s.nom).starts_with(&q)))
        .or_else(|| sessions.iter().find(|s| plier(&s.app).contains(&q) || plier(&s.nom).contains(&q)))
}

/// `suivante` : la sortie après celle par défaut (en boucle) ; sinon recherche par nom.
pub fn choisir_sortie<'a>(sorties: &'a [Sortie], q: &str) -> Option<&'a Sortie> {
    let q = plier(q.trim());
    if q == "suivante" || q == "next" {
        if sorties.len() < 2 {
            return None;
        }
        let i = sorties.iter().position(|s| s.defaut).map_or(0, |i| (i + 1) % sorties.len());
        return sorties.get(i);
    }
    sorties.iter().find(|s| plier(&s.nom) == q).or_else(|| sorties.iter().find(|s| plier(&s.nom).contains(&q)))
}

/// Nom court d'une sortie : « Casque (USB Audio) » → « Casque ».
pub fn nom_court(nom: &str) -> &str {
    nom.split(" (").next().unwrap_or(nom).trim()
}

/// Règles d'un profil en texte : `discord 80, valorant 60`.
pub fn regles_texte(r: &[Regle]) -> String {
    r.iter().map(|r| format!("{} {}", r.app, r.volume)).collect::<Vec<_>>().join(", ")
}

pub fn parse_regles(s: &str) -> Result<Vec<Regle>, String> {
    s.split([',', ';'])
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(|x| {
            let (app, v) = x.rsplit_once([' ', '=', ':']).ok_or_else(|| format!("« {x} » : il faut « app volume »"))?;
            let v: u8 = v.trim().trim_end_matches('%').parse().map_err(|_| format!("« {x} » : volume invalide"))?;
            let app = crate::audio::cle(app.trim());
            if app.is_empty() || v > 100 {
                return Err(format!("« {x} » : volume de 0 à 100"));
            }
            Ok(Regle { app, volume: v })
        })
        .collect()
}

/// Raccourci global : `Ctrl+Alt+S` → (modificateurs MOD_*, code de touche virtuelle).
pub fn parse_raccourci(s: &str) -> Option<(u32, u32)> {
    const ALT: u32 = 1;
    const CTRL: u32 = 2;
    const SHIFT: u32 = 4;
    const WIN: u32 = 8;
    let mut m = 0;
    let mut vk = None;
    for p in s.split('+').map(|p| p.trim().to_uppercase()) {
        match p.as_str() {
            "CTRL" | "CTL" | "CONTROL" => m |= CTRL,
            "ALT" => m |= ALT,
            "SHIFT" | "MAJ" => m |= SHIFT,
            "WIN" => m |= WIN,
            k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => vk = Some(k.as_bytes()[0] as u32),
            k if k.starts_with('F') && k[1..].parse::<u32>().is_ok_and(|n| (1..=24).contains(&n)) => vk = Some(0x6F + k[1..].parse::<u32>().ok()?),
            _ => return None,
        }
    }
    (m != 0).then_some(())?;
    vk.map(|v| (m, v))
}

// ---------------------------------------------------------------------------------------------

/// Profil appliqué automatiquement, avec les volumes à rétablir.
#[derive(Clone, Debug, PartialEq)]
pub struct Actif {
    pub nom: String,
    pub pid: u32,
    /// volume d'avant de chaque app touchée (None : pas de session à ce moment-là)
    pub avant: Vec<(String, Option<f32>)>,
}

#[derive(Default)]
pub struct Moteur {
    pub reglages: Reglages,
    pub actif: Option<Actif>,
    /// le réglage a changé et doit être enregistré
    pub sale: bool,
}

impl Moteur {
    pub fn new(reglages: Reglages) -> Self {
        Moteur { reglages, actif: None, sale: false }
    }

    fn sous_profil(&self, app: &str) -> Option<u8> {
        let a = self.actif.as_ref()?;
        let p = self.reglages.profils.iter().find(|p| p.nom == a.nom)?;
        p.regles.iter().find(|r| r.app == app).map(|r| r.volume)
    }

    /// Volume choisi par l'utilisateur (curseur, molette, CLI) : appliqué et mémorisé.
    pub fn regler(&mut self, audio: &dyn Audio, app: &str, v: f32) -> Result<(), String> {
        audio.set_volume(app, v)?;
        if self.sous_profil(app).is_none() {
            self.memoriser(app, v);
        }
        Ok(())
    }

    fn memoriser(&mut self, app: &str, v: f32) {
        let p = pct(v);
        if self.reglages.volumes.get(app) != Some(&p) {
            self.reglages.volumes.insert(app.to_string(), p);
            self.sale = true;
        }
    }

    /// Nouvelles sessions : volume du profil actif, sinon volume mémorisé.
    /// Les apps déjà connues dont le volume a changé ailleurs (mixeur Windows) sont re-mémorisées.
    pub fn synchroniser(&mut self, audio: &dyn Audio, sessions: &[Session], vues: &mut Vec<String>) {
        for s in sessions {
            let nouvelle = !vues.contains(&s.app);
            if let Some(v) = self.sous_profil(&s.app) {
                if nouvelle && pct(s.volume) != v {
                    let _ = audio.set_volume(&s.app, v as f32 / 100.0);
                }
                if let Some(a) = self.actif.as_mut() {
                    if !a.avant.iter().any(|(x, _)| *x == s.app) {
                        a.avant.push((s.app.clone(), None));
                    }
                }
            } else if nouvelle {
                match self.reglages.volumes.get(&s.app) {
                    Some(&m) if m != pct(s.volume) => {
                        let _ = audio.set_volume(&s.app, m as f32 / 100.0);
                    }
                    Some(_) => {}
                    None => self.memoriser(&s.app, s.volume),
                }
            } else {
                self.memoriser(&s.app, s.volume);
            }
        }
        *vues = sessions.iter().map(|s| s.app.clone()).collect();
    }

    /// App au premier plan : déclenche un profil si son exe correspond. Renvoie le nom du profil.
    pub fn premier_plan(&mut self, audio: &dyn Audio, app: &str, pid: u32) -> Option<String> {
        if self.actif.is_some() {
            return None;
        }
        let p = self.reglages.profils.iter().find(|p| !p.declencheur.is_empty() && crate::audio::cle(&p.declencheur) == app)?.clone();
        self.appliquer(audio, &p, pid);
        Some(p.nom)
    }

    /// Applique un profil ; `pid` = processus dont la fin rétablit les volumes (0 : jamais).
    pub fn appliquer(&mut self, audio: &dyn Audio, p: &Profil, pid: u32) {
        let sessions = audio.sessions().unwrap_or_default();
        let mut avant = vec![];
        for r in &p.regles {
            let s = sessions.iter().find(|s| s.app == r.app);
            avant.push((r.app.clone(), s.map(|s| s.volume)));
            if s.is_some() {
                let _ = audio.set_volume(&r.app, r.volume as f32 / 100.0);
            }
        }
        if pid != 0 {
            self.actif = Some(Actif { nom: p.nom.clone(), pid, avant });
        }
    }

    /// Le déclencheur s'est fermé : volumes d'avant (ou mémorisés).
    pub fn fin(&mut self, audio: &dyn Audio, pid: u32) -> Option<String> {
        if self.actif.as_ref().map(|a| a.pid) != Some(pid) {
            return None;
        }
        let a = self.actif.take()?;
        let sessions = audio.sessions().unwrap_or_default();
        for (app, v) in &a.avant {
            if !sessions.iter().any(|s| s.app == *app) {
                continue;
            }
            let v = v.or_else(|| self.reglages.volumes.get(app).map(|&m| m as f32 / 100.0)).unwrap_or(1.0);
            let _ = audio.set_volume(app, v);
        }
        Some(a.nom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Faux;

    fn vol(f: &Faux, app: &str) -> u8 {
        pct(f.sessions().unwrap().iter().find(|s| s.app == app).unwrap().volume)
    }

    #[test]
    fn volumes_relatifs_et_bornes() {
        assert_eq!(parse_volume("50", 0.2), Some(0.5));
        assert_eq!(parse_volume("+5", 0.5).map(pct), Some(55));
        assert_eq!(parse_volume("-5", 0.02), Some(0.0));
        assert_eq!(parse_volume("150", 0.0), Some(1.0));
        assert_eq!(parse_volume("80%", 0.0), Some(0.8));
        assert_eq!(parse_volume("abc", 0.0), None);
        assert_eq!(parse_volume("NaN", 0.0), None);
    }

    #[test]
    fn recherche_app_et_sortie() {
        let f = Faux::demo();
        let s = f.sessions().unwrap();
        assert_eq!(trouver_app(&s, "Discord.exe").unwrap().app, "discord");
        assert_eq!(trouver_app(&s, "valo").unwrap().app, "valorant");
        assert_eq!(trouver_app(&s, "internet").unwrap().app, "opera");
        assert!(trouver_app(&s, "spotify").is_none());
        let o = f.sorties().unwrap();
        assert_eq!(choisir_sortie(&o, "suivante").unwrap().id, "enceintes");
        assert_eq!(choisir_sortie(&o, "casque").unwrap().id, "casque");
        assert_eq!(choisir_sortie(&o, "realtek").unwrap().id, "enceintes");
        assert_eq!(nom_court("Casque (USB Audio)"), "Casque");
    }

    #[test]
    fn regles_et_raccourci() {
        let r = parse_regles("Discord 80, valorant.exe=60").unwrap();
        assert_eq!(r, vec![Regle { app: "discord".into(), volume: 80 }, Regle { app: "valorant".into(), volume: 60 }]);
        assert_eq!(regles_texte(&r), "discord 80, valorant 60");
        assert!(parse_regles("discord 180").is_err());
        assert!(parse_regles("discord").is_err());
        assert_eq!(parse_raccourci("Ctrl+Alt+S"), Some((3, b'S' as u32)));
        assert_eq!(parse_raccourci("win+shift+f9"), Some((12, 0x78)));
        assert_eq!(parse_raccourci("S"), None);
        assert_eq!(parse_raccourci("Ctrl+Truc"), None);
    }

    #[test]
    fn profil_applique_puis_retabli() {
        let f = Faux::demo();
        let mut m = Moteur::new(Reglages::default());
        m.reglages.profils.push(Profil { nom: "Valorant".into(), declencheur: "valorant".into(), regles: parse_regles("discord 80, valorant 60, spotify 30").unwrap() });
        assert_eq!(m.premier_plan(&f, "opera", 1), None);
        assert_eq!(m.premier_plan(&f, "valorant", 42).as_deref(), Some("Valorant"));
        assert_eq!((vol(&f, "discord"), vol(&f, "valorant")), (80, 60));
        // réglé à la main pendant le profil : pas mémorisé
        m.regler(&f, "discord", 0.7).unwrap();
        assert!(!m.reglages.volumes.contains_key("discord"));
        assert_eq!(m.fin(&f, 7), None);
        assert_eq!(m.fin(&f, 42).as_deref(), Some("Valorant"));
        assert_eq!((vol(&f, "discord"), vol(&f, "valorant")), (100, 90));
        assert!(m.actif.is_none());
    }

    #[test]
    fn memoire_appliquee_aux_nouvelles_sessions() {
        let f = Faux::demo();
        let mut m = Moteur::new(Reglages::default());
        m.reglages.volumes.insert("opera".into(), 25);
        let mut vues = vec![];
        m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        assert_eq!(vol(&f, "opera"), 25);
        assert_eq!(m.reglages.volumes.get("discord"), Some(&100)); // inconnue : mémorisée telle quelle
        assert_eq!(vues.len(), 4);
        // changé ailleurs (mixeur Windows) : suivi
        f.set_volume("discord", 0.4).unwrap();
        m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        assert_eq!(m.reglages.volumes.get("discord"), Some(&40));
        assert!(m.sale);
    }

    #[test]
    fn nouvelle_session_pendant_un_profil() {
        let f = Faux::demo();
        let mut m = Moteur::new(Reglages::default());
        m.reglages.profils.push(Profil { nom: "Jeu".into(), declencheur: "valorant".into(), regles: parse_regles("opera 10").unwrap() });
        let mut vues = vec!["discord".into(), "valorant".into(), "systeme".into()];
        f.0.lock().unwrap().sessions.retain(|s| s.app != "opera");
        m.premier_plan(&f, "valorant", 5);
        // Opera ouvre une session après le début du jeu : volume du profil
        f.0.lock().unwrap().sessions.push(Session { app: "opera".into(), nom: "Opera".into(), exe: None, volume: 0.7, muet: false, active: true });
        m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        assert_eq!(vol(&f, "opera"), 10);
        m.reglages.volumes.insert("opera".into(), 55);
        m.fin(&f, 5);
        assert_eq!(vol(&f, "opera"), 55);
    }
}

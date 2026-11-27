//! Commandes sans fenêtre (Stream Deck, Lanceur). Marqueur `MixeurCli` dans la ressource de version.

use crate::audio::Audio;
use crate::model::*;
use std::path::Path;

pub const AIDE: &str = "Mixeur.exe --sortie suivante|<nom>
Mixeur.exe --volume <app|general> <0-100|+5|-5>
Mixeur.exe --muet <app|general>
Mixeur.exe --profil <nom>
Mixeur.exe --etat --json";

/// Est-ce une commande sans fenêtre ?
pub fn est_commande(args: &[String]) -> bool {
    matches!(args.first().map(String::as_str), Some("--sortie" | "--volume" | "--muet" | "--profil" | "--etat" | "--aide-cli"))
}

/// Exécute la commande : (code de sortie, texte pour stdout ou stderr).
pub fn run(args: &[String], audio: &dyn Audio, reglages: &Path) -> (i32, String) {
    match go(args, audio, reglages) {
        Ok(s) => (0, s),
        Err(e) => (1, e),
    }
}

fn arg(args: &[String], i: usize) -> Result<&str, String> {
    args.get(i).map(String::as_str).ok_or_else(|| format!("argument manquant\n{AIDE}"))
}

fn go(args: &[String], audio: &dyn Audio, chemin: &Path) -> Result<String, String> {
    let charger = || -> Reglages { socle::settings::load_from(chemin) };
    match args[0].as_str() {
        "--sortie" => {
            let q = args[1..].join(" ");
            let sorties = audio.sorties()?;
            let s = choisir_sortie(&sorties, &q).ok_or_else(|| format!("sortie introuvable : {q}"))?;
            if !s.defaut {
                audio.set_sortie(&s.id)?;
            }
            Ok(s.nom.clone())
        }
        "--volume" => {
            let (q, v) = (arg(args, 1)?, arg(args, 2)?);
            if is_general(q) {
                let (g, _) = audio.general()?;
                let v = parse_volume(v, g).ok_or_else(|| format!("volume invalide : {v}"))?;
                audio.set_general(v)?;
                return Ok(format!("général {} %", pct(v)));
            }
            let sessions = audio.sessions()?;
            let s = trouver_app(&sessions, q).ok_or_else(|| format!("aucune app audio ne correspond à « {q} »"))?;
            let v = parse_volume(v, s.volume).ok_or_else(|| format!("volume invalide : {v}"))?;
            let mut m = Moteur::new(charger());
            m.regler(audio, &s.app, v)?;
            if m.sale {
                socle::settings::save_to(chemin, &m.reglages)?;
            }
            Ok(format!("{} {} %", s.nom, pct(v)))
        }
        "--muet" => {
            let q = arg(args, 1)?;
            if is_general(q) {
                let (_, m) = audio.general()?;
                audio.set_general_muet(!m)?;
                return Ok(format!("général {}", if m { "rétabli" } else { "muet" }));
            }
            let sessions = audio.sessions()?;
            let s = trouver_app(&sessions, q).ok_or_else(|| format!("aucune app audio ne correspond à « {q} »"))?;
            audio.set_muet(&s.app, !s.muet)?;
            Ok(format!("{} {}", s.nom, if s.muet { "rétabli" } else { "muet" }))
        }
        "--profil" => {
            let q = args[1..].join(" ");
            let r = charger();
            let p = r.profils.iter().find(|p| plier(&p.nom) == plier(&q)).ok_or_else(|| format!("profil introuvable : {q}"))?;
            Moteur::new(r.clone()).appliquer(audio, p, 0);
            Ok(format!("profil {} appliqué", p.nom))
        }
        "--etat" => Ok(etat_json(audio)?.to_string()),
        _ => Ok(AIDE.to_string()),
    }
}

fn is_general(q: &str) -> bool {
    matches!(plier(q).as_str(), "general" | "master" | "systeme-general")
}

pub fn etat_json(audio: &dyn Audio) -> Result<serde_json::Value, String> {
    let (g, m) = audio.general()?;
    let sorties = audio.sorties()?;
    let sessions = audio.sessions()?;
    Ok(serde_json::json!({
        "sortie": sorties.iter().find(|s| s.defaut).map(|s| s.nom.clone()),
        "sorties": sorties.iter().map(|s| serde_json::json!({"nom": s.nom, "defaut": s.defaut})).collect::<Vec<_>>(),
        "volume": pct(g),
        "muet": m,
        "apps": sessions.iter().map(|s| serde_json::json!({
            "app": s.app, "nom": s.nom, "volume": pct(s.volume), "muet": s.muet, "active": s.active
        })).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Faux;
    use std::path::PathBuf;

    fn dossier(nom: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mixeur-test-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("settings.json")
    }

    fn a(s: &str) -> Vec<String> {
        s.split(' ').map(String::from).collect()
    }

    #[test]
    fn commandes() {
        let f = Faux::demo();
        let p = dossier("cli");
        assert!(est_commande(&a("--etat --json")) && !est_commande(&a("--demarrage")));
        assert_eq!(run(&a("--sortie suivante"), &f, &p), (0, "Enceintes (Realtek)".into()));
        assert!(f.sorties().unwrap()[1].defaut);
        assert_eq!(run(&a("--sortie casque"), &f, &p).0, 0);
        assert!(f.sorties().unwrap()[0].defaut);
        assert_eq!(run(&a("--sortie hdmi"), &f, &p).0, 1);
        assert_eq!(run(&a("--volume discord 50"), &f, &p), (0, "Discord 50 %".into()));
        assert_eq!(run(&a("--volume discord -5"), &f, &p), (0, "Discord 45 %".into()));
        let r: Reglages = socle::settings::load_from(&p);
        assert_eq!(r.volumes.get("discord"), Some(&45)); // mémorisé
        assert_eq!(run(&a("--volume general +8"), &f, &p), (0, "général 50 %".into()));
        assert_eq!(run(&a("--volume spotify 5"), &f, &p).0, 1);
        assert_eq!(run(&a("--volume discord x"), &f, &p).0, 1);
        assert_eq!(run(&a("--muet valorant"), &f, &p).0, 0);
        assert!(f.sessions().unwrap().iter().any(|s| s.app == "valorant" && s.muet));
        assert_eq!(run(&a("--muet valorant"), &f, &p).1, "VALORANT rétabli");
        assert_eq!(run(&a("--muet"), &f, &p).0, 1);
    }

    #[test]
    fn profil_et_etat() {
        let f = Faux::demo();
        let p = dossier("profil");
        let mut r = Reglages::default();
        r.profils.push(Profil { nom: "Soirée jeu".into(), declencheur: "valorant".into(), regles: parse_regles("discord 80, valorant 60").unwrap() });
        socle::settings::save_to(&p, &r).unwrap();
        assert_eq!(run(&a("--profil soiree jeu"), &f, &p).0, 0);
        assert_eq!(run(&a("--profil inconnu"), &f, &p).0, 1);
        let (code, txt) = run(&a("--etat --json"), &f, &p);
        assert_eq!(code, 0);
        let v: serde_json::Value = serde_json::from_str(&txt).unwrap();
        assert_eq!(v["sortie"], "Casque (USB Audio)");
        assert_eq!(v["volume"], 42);
        assert_eq!(v["apps"].as_array().unwrap().len(), 4);
        assert_eq!(v["apps"][0]["volume"], 80);
        assert_eq!(v["apps"][1]["volume"], 60);
    }
}

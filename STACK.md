# Mixeur — stack technique

Mixeur audio par app pour Windows : une ligne par app qui joue du son, volume général, choix de la sortie, profils par jeu, CLI pour le Stream Deck et le Lanceur. Version 0.1.0.

## 1. But et direction

- Remplacer le mixeur de Windows et EarTrumpet par plus léger et plus pratique.
- Toujours présent dans la zone de notification, **CPU nul fenêtre fermée** : aucun sondage, tout est piloté par des notifications Windows.
- Règle n° 0 : les tests ne touchent jamais au volume, à la sourdine ni à la sortie réels. La couche audio est un trait (`Audio`) avec une implémentation factice (`Faux`). Seules les lectures (énumérer sessions et périphériques) touchent le vrai système.

Non-objectifs v1 : micros (entrées), sortie par app (« app → casque »), égaliseur.

## 2. Stack

| Domaine | Choix |
|---|---|
| Langage | Rust 2024 |
| UI | egui 0.37 + winit 0.30, rendu CPU (`softbuffer` + `hdrshot-egui-backend`), comme Tâches |
| Socle | `socle` v0.1.6 : `ui`, `settings`, `crash`, `instance`, `update`, `testmode` |
| Audio | WASAPI via `windows` 0.62 : `IAudioSessionManager2`, `ISimpleAudioVolume`, `IAudioMeterInformation`, `IAudioEndpointVolume`, `IMMNotificationClient`, `IAudioSessionNotification` (`windows-core` pour `#[implement]`) |
| Sortie par défaut | `IPolicyConfig` (non documentée), isolée dans `audio::wasapi::policy` ; un refus remonte en toast lisible |
| Zone de notification, raccourci, toast | `windows-sys` 0.61 : `Shell_NotifyIconW`, `RegisterHotKey`, `SetWinEventHook`, entrée brute, GDI |

## 3. Architecture

| Fichier | Rôle |
|---|---|
| `src/main.rs` | boucle winit, fenêtre sans bordure près de l'horloge, cachée à la perte du focus ; CLI avant toute fenêtre |
| `src/audio.rs` | trait `Audio`, `Faux` (tests), `wasapi::Wasapi` (réel), `policy` (IPolicyConfig) |
| `src/veille.rs` | thread MTA : nouvelles sessions et changements de périphérique (notifications COM, CPU nul) |
| `src/model.rs` | `Reglages`, analyse (`+5`, règles, raccourci), recherche d'app et de sortie, `Moteur` (mémoire des volumes et profils) |
| `src/cli.rs` | commandes sans fenêtre, JSON d'état |
| `src/tray.rs` | icône, menu, molette sur l'icône, raccourci global, premier plan, toast GDI, attente de fin du jeu, entrée Run |
| `src/icones.rs` | icône de l'exe en RGBA |
| `src/app.rs` | interface egui ; le dessin renvoie des actions appliquées ensuite |

Points clés :
- **Sessions regroupées par exe** (clé = nom de l'exe en minuscules, `systeme` pour les sons système). Nom affiché = `FileDescription` de l'exe.
- **Mémoire des volumes** : un volume réglé dans Mixeur (curseur, molette, CLI) est mémorisé ; une nouvelle session reçoit le volume mémorisé de son app. Un changement fait ailleurs est repris au rafraîchissement suivant.
- **Profils** : l'événement système « premier plan » déclenche le profil dont l'exe correspond. Le volume d'avant est noté, un thread dort sur le handle du processus du jeu (`WaitForSingleObject`) et rétablit les volumes à sa fermeture. Une app qui ouvre sa session pendant le profil reçoit le volume du profil.
- **Molette sur l'icône** : l'entrée brute de la souris n'est écoutée que pendant le survol de l'icône, puis retirée.
- **Vumètre** : 20 images/s seulement fenêtre ouverte ; les sessions sont relues chaque seconde fenêtre ouverte.

## 4. Direction artistique

`socle::theme` (crème / bleu nuit, bascule soleil / lune dans le pied de fenêtre, sinon thème de Windows). Largeur fixe 380, hauteur au contenu. Lignes de 32 px : icône 24, nom, curseur 150 avec vumètre de 3 px dessous (accent, `live` au-delà de 95 %), pourcentage, sourdine. Toast : petite fenêtre GDI bleu nuit / crème, sans focus, transparente à la souris, 1,4 s.

## 5. Conventions

- Réglages : `%APPDATA%\Mixeur\settings.json` (`MIXEUR_DIR` pour les essais), écriture atomique 1 s après le dernier changement.
- Instance unique (`socle::instance`), `crash.log`, mise à jour par GitHub Releases (`Desarrh/mixeur`, asset `windows-x64.zip`).
- Mode test (`SOCLE_TEST=1`) : audio factice, ni icône, ni raccourci, ni toast, ni entrée Run ; fenêtre invisible. `MIXEUR_CAPTURE=x.png` capture puis quitte, `MIXEUR_REGLAGES=1` ouvre les réglages.
- Démarrage avec Windows : `HKCU\…\Run\Mixeur = "<exe>" --demarrage`, écrit par l'exe lui-même (à lancer via `explorer.exe` à cause de la virtualisation MSIX ; un raccourci `.lnk` avec `--demarrage` permet de le lancer sans ouvrir la fenêtre).

## 6. Fonctionnalités

- Fenêtre compacte près de l'horloge : sorties (un clic), volume général, une ligne par app (icône, nom, curseur, sourdine, vumètre). Échap ou clic ailleurs la ferme.
- Raccourci global « sortie suivante » (Ctrl+Alt+S, réglable) + toast ; aussi dans le menu de l'icône.
- Molette sur l'icône = volume général (±2 %, toast) ; molette sur une ligne = volume de l'app.
- Profils par app au premier plan, avec retour aux volumes d'avant à la fermeture du jeu.
- Volume de chaque app mémorisé entre deux lancements.
- CLI : `--sortie suivante|<nom>`, `--volume <app|general> <0-100|+5|-5>`, `--muet <app|general>` (bascule), `--profil <nom>`, `--etat --json`. Code 0 / 1, message sur stdout / stderr. Marqueur `MixeurCli` dans la ressource de version.

Mesures (27/11, release, PC de l'utilisateur) :

| Mesure | Valeur |
|---|---|
| Exe | 6,2 Mo |
| RAM au repos (fenêtre jamais ouverte) | 28 Mo de working set, 6,6 Mo privés |
| CPU au repos, 20 s | 0,000 s |
| Démarrage + 8 images + capture (mode test) | 124–145 ms |
| `--etat --json` (audio réel, lecture) | 109 ms |

Tests : `cargo test` (10 tests ; audio factice, plus une lecture seule du vrai WASAPI).

## 7. Intégrations

| Avec | Comment |
|---|---|
| Lanceur | peut appeler `Mixeur.exe --sortie suivante`, `--volume`, `--etat --json` (détection par `MixeurCli`) ; le Lanceur garde ses propres `vol` et `sortie` |
| Stream Deck | action « Ouvrir » avec les arguments de la CLI |

## 8. Limites connues

- Non vérifié à la main (règle n° 0) : changement réel de sortie, volumes réels, molette sur l'icône, raccourci global, toast, profils sur un vrai jeu.
- Jeux protégés par un anti-triche : si `OpenProcess(SYNCHRONIZE)` est refusé, la fin du jeu n'est pas détectée et le profil reste actif jusqu'au prochain lancement de Mixeur.
- Un seul profil actif à la fois ; `--profil` en CLI applique les volumes sans retour automatique.
- Seule la sortie par défaut est mixée (les sessions d'autres périphériques ne sont pas listées).
- La CLI et l'instance ouverte écrivent le même fichier de réglages : un volume réglé en CLI peut être écrasé si l'instance enregistre juste après (rare).
- Position de la fenêtre : coin bas-droit de la zone de travail du moniteur principal.

## 9. Pistes QoL (à valider)

- Micros (entrées) et sourdine micro globale.
- Sortie par app (« Discord → casque, jeu → enceintes »).
- Profil créé depuis l'état actuel en un clic.
- Volume d'une app au survol de son bouton dans la barre des tâches.

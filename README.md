# Mixeur

A light per-app audio mixer for Windows, written in Rust (egui, CPU rendering). Lighter and handier than the Windows volume mixer or EarTrumpet. A single portable exe, no admin rights.

- **Tray icon**: one click opens a compact window next to the clock, with one row per app playing sound: icon, name, slider, mute and a light level meter (only refreshed while the window is open; ~0 % CPU when closed).
- **Master volume and output** (headphones ↔ speakers) in one click, plus a **global shortcut** to switch to the next output (Ctrl+Alt+S by default, configurable) with a small discreet toast.
- **Profiles per game or app in the foreground**: e.g. Discord at 80 % and the game at 60 % when Valorant comes to the front. Applied automatically; volumes go back to normal when the game closes.
- **Mouse wheel** on the tray icon = master volume; wheel on a row = that app's volume.
- **Remembers each app's volume** between launches.
- **Starts with Windows** (can be turned off in the settings).

Command line (no window), for a Stream Deck or a launcher:

```
Mixeur.exe --sortie suivante|<name>
Mixeur.exe --volume <app|general> <0-100|+5|-5>
Mixeur.exe --muet <app|general>
Mixeur.exe --profil <name>
Mixeur.exe --etat --json
```

Switching the default output uses the undocumented `IPolicyConfig` interface, like EarTrumpet and SoundSwitch.

Settings: `%APPDATA%\Mixeur\settings.json`. Build: `cargo build --release`. MIT license.

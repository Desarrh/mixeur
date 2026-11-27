//! Couche audio derrière un trait : `Wasapi` (réel) et `Faux` (tests, mode test).
//! Règle n° 0 : les tests n'utilisent que `Faux`. Sur le vrai système, seules les lectures
//! (énumérer sessions et périphériques) sont permises en test.

use std::sync::Mutex;

/// Une app qui a au moins une session audio (sessions regroupées par exe).
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// clé stable : nom de l'exe sans `.exe`, en minuscules ; `systeme` pour les sons système
    pub app: String,
    /// nom affiché (description de l'exe, sinon nom de l'exe)
    pub nom: String,
    pub exe: Option<String>,
    pub volume: f32,
    pub muet: bool,
    /// au moins une session en lecture
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sortie {
    pub id: String,
    pub nom: String,
    pub defaut: bool,
}

pub trait Audio {
    fn sessions(&self) -> Result<Vec<Session>, String>;
    fn set_volume(&self, app: &str, v: f32) -> Result<(), String>;
    fn set_muet(&self, app: &str, m: bool) -> Result<(), String>;
    /// volume et sourdine de la sortie par défaut
    fn general(&self) -> Result<(f32, bool), String>;
    fn set_general(&self, v: f32) -> Result<(), String>;
    fn set_general_muet(&self, m: bool) -> Result<(), String>;
    fn sorties(&self) -> Result<Vec<Sortie>, String>;
    fn set_sortie(&self, id: &str) -> Result<(), String>;
    /// crêtes (0..1) : général puis par app, d'après le dernier `sessions()`
    fn cretes(&self) -> (f32, Vec<(String, f32)>);
    /// la sortie par défaut a changé : oublier les objets en cache
    fn oublier(&self) {}
}

/// Clé d'app à partir du chemin de l'exe.
pub fn cle(exe: &str) -> String {
    let f = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    let f = f.strip_suffix(".exe").or_else(|| f.strip_suffix(".EXE")).unwrap_or(f);
    f.to_lowercase()
}

// ---------------------------------------------------------------------------------------------
// Faux : état en mémoire, aucun appel système.

#[derive(Default)]
pub struct EtatFaux {
    pub sessions: Vec<Session>,
    pub general: f32,
    pub muet: bool,
    pub sorties: Vec<Sortie>,
}

pub struct Faux(pub Mutex<EtatFaux>);

impl Faux {
    /// Jeu d'essai : deux sorties, quatre apps.
    pub fn demo() -> Self {
        let s = |app: &str, nom: &str, v: f32, active: bool| Session { app: app.into(), nom: nom.into(), exe: None, volume: v, muet: false, active };
        Faux(Mutex::new(EtatFaux {
            sessions: vec![
                s("discord", "Discord", 1.0, true),
                s("valorant", "VALORANT", 0.9, true),
                s("opera", "Opera Internet Browser", 0.7, false),
                s("systeme", "Sons système", 0.5, false),
            ],
            general: 0.42,
            muet: false,
            sorties: vec![
                Sortie { id: "casque".into(), nom: "Casque (USB Audio)".into(), defaut: true },
                Sortie { id: "enceintes".into(), nom: "Enceintes (Realtek)".into(), defaut: false },
            ],
        }))
    }

    fn with<T>(&self, f: impl FnOnce(&mut EtatFaux) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Audio for Faux {
    fn sessions(&self) -> Result<Vec<Session>, String> {
        Ok(self.with(|e| e.sessions.clone()))
    }
    fn set_volume(&self, app: &str, v: f32) -> Result<(), String> {
        self.with(|e| match e.sessions.iter_mut().find(|s| s.app == app) {
            Some(s) => Ok(s.volume = v.clamp(0.0, 1.0)),
            None => Err(format!("app introuvable : {app}")),
        })
    }
    fn set_muet(&self, app: &str, m: bool) -> Result<(), String> {
        self.with(|e| match e.sessions.iter_mut().find(|s| s.app == app) {
            Some(s) => Ok(s.muet = m),
            None => Err(format!("app introuvable : {app}")),
        })
    }
    fn general(&self) -> Result<(f32, bool), String> {
        Ok(self.with(|e| (e.general, e.muet)))
    }
    fn set_general(&self, v: f32) -> Result<(), String> {
        self.with(|e| {
            e.general = v.clamp(0.0, 1.0);
            if v > 0.0 {
                e.muet = false;
            }
        });
        Ok(())
    }
    fn set_general_muet(&self, m: bool) -> Result<(), String> {
        self.with(|e| e.muet = m);
        Ok(())
    }
    fn sorties(&self) -> Result<Vec<Sortie>, String> {
        Ok(self.with(|e| e.sorties.clone()))
    }
    fn set_sortie(&self, id: &str) -> Result<(), String> {
        self.with(|e| {
            if !e.sorties.iter().any(|s| s.id == id) {
                return Err(format!("sortie introuvable : {id}"));
            }
            for s in &mut e.sorties {
                s.defaut = s.id == id;
            }
            Ok(())
        })
    }
    fn cretes(&self) -> (f32, Vec<(String, f32)>) {
        self.with(|e| (0.6, e.sessions.iter().map(|s| (s.app.clone(), if s.active { 0.5 } else { 0.0 })).collect()))
    }
}

// ---------------------------------------------------------------------------------------------
// WASAPI (Core Audio). Les objets COM restent sur le thread qui les crée (le thread principal).

pub mod wasapi {
    use super::{Audio, Session, Sortie, cle};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::{CloseHandle, RPC_E_CHANGED_MODE, S_OK};
    use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
    use windows::Win32::Media::Audio::*;
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows::core::{GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, PWSTR};

    pub fn com() -> Result<(), String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() && hr != RPC_E_CHANGED_MODE {
            return Err(format!("CoInitializeEx : {hr}"));
        }
        Ok(())
    }

    pub fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
    }

    fn take(p: PWSTR) -> String {
        unsafe {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const c_void));
            s
        }
    }

    fn name_of(d: &IMMDevice) -> windows::core::Result<String> {
        unsafe {
            let mut v = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?;
            let s = PropVariantToStringAlloc(&v).map(take);
            let _ = PropVariantClear(&mut v);
            s
        }
    }

    /// Chemin de l'exe d'un processus (None si inaccessible).
    pub fn exe_of(pid: u32) -> Option<String> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut n = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
            let _ = CloseHandle(h);
            ok.then(|| String::from_utf16_lossy(&buf[..n as usize]))
        }
    }

    /// « FileDescription » de la ressource de version de l'exe.
    fn description(exe: &str) -> Option<String> {
        unsafe {
            let p = HSTRING::from(exe);
            let n = GetFileVersionInfoSizeW(&p, None);
            if n == 0 {
                return None;
            }
            let mut buf = vec![0u8; n as usize];
            GetFileVersionInfoW(&p, None, n, buf.as_mut_ptr() as *mut c_void).ok()?;
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            let mut langs = vec![];
            if VerQueryValueW(buf.as_ptr() as *const c_void, &HSTRING::from("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() && len >= 4 {
                let t = std::slice::from_raw_parts(ptr as *const u16, len as usize / 2);
                langs.extend(t.chunks_exact(2).map(|c| format!("{:04x}{:04x}", c[0], c[1])));
            }
            langs.extend(["040904b0".to_string(), "040904e4".to_string(), "040c04b0".to_string()]);
            for l in langs {
                let q = HSTRING::from(format!("\\StringFileInfo\\{l}\\FileDescription"));
                if VerQueryValueW(buf.as_ptr() as *const c_void, &q, &mut ptr, &mut len).as_bool() && len > 1 {
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16, len as usize - 1));
                    let s = s.trim().to_string();
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
            }
            None
        }
    }

    struct Ctl {
        app: String,
        vol: ISimpleAudioVolume,
        meter: Option<IAudioMeterInformation>,
    }

    pub struct Wasapi {
        en: IMMDeviceEnumerator,
        /// sessions du dernier `sessions()` (sert aux réglages et au vumètre)
        ctls: RefCell<Vec<Ctl>>,
        maitre: RefCell<Option<(IAudioEndpointVolume, Option<IAudioMeterInformation>)>>,
        noms: RefCell<HashMap<String, String>>,
    }

    impl Wasapi {
        pub fn new() -> Result<Self, String> {
            com()?;
            let en = enumerator().map_err(|e| e.to_string())?;
            Ok(Wasapi { en, ctls: RefCell::new(vec![]), maitre: RefCell::new(None), noms: RefCell::new(HashMap::new()) })
        }

        fn device(&self) -> windows::core::Result<IMMDevice> {
            unsafe { self.en.GetDefaultAudioEndpoint(eRender, eConsole) }
        }

        fn endpoint(&self) -> windows::core::Result<IAudioEndpointVolume> {
            if let Some((e, _)) = self.maitre.borrow().as_ref() {
                return Ok(e.clone());
            }
            let d = self.device()?;
            let e: IAudioEndpointVolume = unsafe { d.Activate(CLSCTX_ALL, None)? };
            let m: Option<IAudioMeterInformation> = unsafe { d.Activate(CLSCTX_ALL, None).ok() };
            *self.maitre.borrow_mut() = Some((e.clone(), m));
            Ok(e)
        }

        /// À appeler quand la sortie par défaut change : les objets en cache sont périmés.
        pub fn vider(&self) {
            *self.maitre.borrow_mut() = None;
            self.ctls.borrow_mut().clear();
        }

        fn nom(&self, app: &str, exe: Option<&str>, affiche: &str) -> String {
            if let Some(n) = self.noms.borrow().get(app) {
                return n.clone();
            }
            let n = exe
                .and_then(description)
                .or_else(|| (!affiche.is_empty() && !affiche.starts_with('@')).then(|| affiche.to_string()))
                .unwrap_or_else(|| {
                    let mut c = app.chars();
                    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
                });
            self.noms.borrow_mut().insert(app.to_string(), n.clone());
            n
        }

        fn each(&self, app: &str, f: impl Fn(&ISimpleAudioVolume) -> windows::core::Result<()>) -> Result<(), String> {
            if self.ctls.borrow().is_empty() {
                self.sessions()?;
            }
            let ctls = self.ctls.borrow();
            let mut n = 0;
            for c in ctls.iter().filter(|c| c.app == app) {
                f(&c.vol).map_err(|e| e.to_string())?;
                n += 1;
            }
            if n == 0 { Err(format!("app introuvable : {app}")) } else { Ok(()) }
        }
    }

    impl Audio for Wasapi {
        fn sessions(&self) -> Result<Vec<Session>, String> {
            let run = || -> windows::core::Result<Vec<Session>> {
                let mgr: IAudioSessionManager2 = unsafe { self.device()?.Activate(CLSCTX_ALL, None)? };
                let list = unsafe { mgr.GetSessionEnumerator()? };
                let mut out: Vec<Session> = vec![];
                let mut ctls = vec![];
                for i in 0..unsafe { list.GetCount()? } {
                    let Ok(c) = (unsafe { list.GetSession(i) }) else { continue };
                    let Ok(c2) = c.cast::<IAudioSessionControl2>() else { continue };
                    let etat = unsafe { c2.GetState() }.unwrap_or(AudioSessionStateExpired);
                    if etat == AudioSessionStateExpired {
                        continue;
                    }
                    let systeme = unsafe { c2.IsSystemSoundsSession() } == S_OK;
                    let pid = unsafe { c2.GetProcessId() }.unwrap_or(0);
                    let exe = if systeme { None } else { exe_of(pid) };
                    let app = match (&exe, systeme) {
                        (_, true) => "systeme".to_string(),
                        (Some(e), _) => cle(e),
                        (None, _) => continue, // processus disparu ou protégé
                    };
                    let Ok(vol) = c.cast::<ISimpleAudioVolume>() else { continue };
                    let v = unsafe { vol.GetMasterVolume() }.unwrap_or(1.0);
                    let m = unsafe { vol.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
                    let active = etat == AudioSessionStateActive;
                    let affiche = unsafe { c2.GetDisplayName() }.map(take).unwrap_or_default();
                    match out.iter_mut().find(|s| s.app == app) {
                        Some(s) => s.active |= active,
                        None => {
                            let nom = if systeme { "Sons système".to_string() } else { self.nom(&app, exe.as_deref(), &affiche) };
                            out.push(Session { app: app.clone(), nom, exe, volume: v, muet: m, active });
                        }
                    }
                    ctls.push(Ctl { app, vol, meter: c.cast().ok() });
                }
                *self.ctls.borrow_mut() = ctls;
                out.sort_by_key(|s| (s.app == "systeme", s.nom.to_lowercase()));
                Ok(out)
            };
            run().map_err(|e| e.to_string())
        }

        fn set_volume(&self, app: &str, v: f32) -> Result<(), String> {
            let v = v.clamp(0.0, 1.0);
            self.each(app, |c| unsafe { c.SetMasterVolume(v, std::ptr::null()) })
        }

        fn set_muet(&self, app: &str, m: bool) -> Result<(), String> {
            self.each(app, |c| unsafe { c.SetMute(m, std::ptr::null()) })
        }

        fn general(&self) -> Result<(f32, bool), String> {
            let e = self.endpoint().map_err(|e| e.to_string())?;
            unsafe { Ok((e.GetMasterVolumeLevelScalar().map_err(|e| e.to_string())?, e.GetMute().map_err(|e| e.to_string())?.as_bool())) }
        }

        fn set_general(&self, v: f32) -> Result<(), String> {
            let v = v.clamp(0.0, 1.0);
            let e = self.endpoint().map_err(|e| e.to_string())?;
            unsafe {
                e.SetMasterVolumeLevelScalar(v, std::ptr::null()).map_err(|e| e.to_string())?;
                if v > 0.0 {
                    e.SetMute(false, std::ptr::null()).map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        }

        fn set_general_muet(&self, m: bool) -> Result<(), String> {
            let e = self.endpoint().map_err(|e| e.to_string())?;
            unsafe { e.SetMute(m, std::ptr::null()).map_err(|e| e.to_string()) }
        }

        fn sorties(&self) -> Result<Vec<Sortie>, String> {
            let run = || -> windows::core::Result<Vec<Sortie>> {
                let def = self.device().and_then(|d| unsafe { d.GetId() }.map(take)).ok();
                let col = unsafe { self.en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
                (0..unsafe { col.GetCount()? })
                    .map(|i| {
                        let d = unsafe { col.Item(i)? };
                        let id = take(unsafe { d.GetId()? });
                        Ok(Sortie { nom: name_of(&d)?, defaut: def.as_deref() == Some(id.as_str()), id })
                    })
                    .collect()
            };
            run().map_err(|e| e.to_string())
        }

        fn set_sortie(&self, id: &str) -> Result<(), String> {
            policy::set_default(id)?;
            self.vider();
            Ok(())
        }

        fn cretes(&self) -> (f32, Vec<(String, f32)>) {
            let g = self.maitre.borrow().as_ref().and_then(|(_, m)| m.as_ref().and_then(|m| unsafe { m.GetPeakValue() }.ok())).unwrap_or(0.0);
            let mut out: Vec<(String, f32)> = vec![];
            for c in self.ctls.borrow().iter() {
                let p = c.meter.as_ref().and_then(|m| unsafe { m.GetPeakValue() }.ok()).unwrap_or(0.0);
                match out.iter_mut().find(|(a, _)| *a == c.app) {
                    Some((_, q)) => *q = q.max(p),
                    None => out.push((c.app.clone(), p)),
                }
            }
            (g, out)
        }

        fn oublier(&self) {
            self.vider();
        }
    }

    /// `IPolicyConfig`, interface non documentée (comme EarTrumpet et SoundSwitch), isolée ici.
    /// Un échec (Windows qui change la vtable, interface absente) remonte en erreur lisible.
    mod policy {
        use super::*;
        // Vtable après IUnknown : GetMixFormat, GetDeviceFormat, ResetDeviceFormat, SetDeviceFormat,
        // GetProcessingPeriod, SetProcessingPeriod, GetShareMode, SetShareMode, GetPropertyValue,
        // SetPropertyValue, SetDefaultEndpoint, SetEndpointVisibility.
        const CLSID: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
        const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

        #[repr(C)]
        struct Vtbl {
            base: IUnknown_Vtbl,
            _avant: [usize; 10],
            set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
        }

        pub fn set_default(id: &str) -> Result<(), String> {
            let id = HSTRING::from(id);
            let r = || -> windows::core::Result<()> {
                unsafe {
                    let unk: IUnknown = CoCreateInstance(&CLSID, None, CLSCTX_ALL)?;
                    let mut raw = std::ptr::null_mut();
                    unk.query(&IID, &mut raw).ok()?;
                    let pc = IUnknown::from_raw(raw);
                    let vtbl = &**(pc.as_raw() as *const *const Vtbl);
                    for role in [eConsole, eMultimedia, eCommunications] {
                        (vtbl.set_default_endpoint)(pc.as_raw(), PCWSTR(id.as_ptr()), role).ok()?;
                    }
                    Ok(())
                }
            };
            r().map_err(|e| format!("changement de sortie refusé par Windows ({e})"))
        }
    }
}

#[cfg(test)]
mod tests {
    // Système réel : lecture seule (énumérer). Aucun réglage n'est modifié.
    use super::Audio;

    #[test]
    fn wasapi_lecture_seule() {
        let w = super::wasapi::Wasapi::new().expect("COM");
        let o = w.sorties().expect("sorties");
        assert!(o.iter().filter(|s| s.defaut).count() <= 1);
        if o.is_empty() {
            return;
        }
        let s = w.sessions().expect("sessions");
        assert!(s.iter().all(|s| !s.app.is_empty() && (0.0..=1.0).contains(&s.volume)));
        let mut apps: Vec<_> = s.iter().map(|s| &s.app).collect();
        apps.dedup();
        assert_eq!(apps.len(), s.len(), "une ligne par app");
        let (g, _) = w.general().expect("général");
        assert!((0.0..=1.0).contains(&g));
    }

    #[test]
    fn cle_exe() {
        assert_eq!(super::cle(r"C:\Riot Games\VALORANT.exe"), "valorant");
        assert_eq!(super::cle("Discord"), "discord");
    }
}

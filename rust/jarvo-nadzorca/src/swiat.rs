//! Wykonanie `lokalny_instalator::Swiat` w czystym Ruście: procesy, sieć, pliki, modele, venvy i sąsiedzi.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::lokalny_instalator::{self, BladHttp, BladL, BladUruchomienia, OpisProcesu, SpecHF, Sprzet, Swiat};
use jarvo_rdzen::modele;
use jarvo_rdzen::nadzorca::{self, KanalZaleznosci};
use jarvo_rdzen::pobieracz::{self, OpcjeInstalacji, OpcjePobierania, WpisPliku};
use jarvo_rdzen::przenosne;
use jarvo_rdzen::sciezki::{Uklad, WINDOWS};
use jarvo_rdzen::srodowisko;
use jarvo_rdzen::system;
use jarvo_rdzen::{instalator, lekki_profil, local_ai, przy_uzyciu, venvy, zmiany_hosta};

#[derive(Debug)]
pub(crate) struct ProcesLokalny {
    dziecko: Child,
    kod: Option<i32>,
}

impl ProcesLokalny {
    fn nowy(dziecko: Child) -> Self {
        ProcesLokalny { dziecko, kod: None }
    }
}

impl lokalny_instalator::Proces for ProcesLokalny {
    fn poll(&mut self) -> Result<Option<i32>, BladL> {
        if let Some(kod) = self.kod {
            return Ok(Some(kod));
        }
        match self.dziecko.try_wait() {
            Ok(Some(status)) => {
                let kod = proces::kod(status);
                self.kod = Some(kod);
                Ok(Some(kod))
            }
            Ok(None) => Ok(None),
            Err(e) => Err(BladL::Rdzen(Blad::bez_sciezki(e))),
        }
    }

    fn terminate(&mut self) -> Result<bool, BladL> {
        if self.poll()?.is_some() {
            return Ok(true);
        }
        #[cfg(unix)]
        {
            // SAFETY: `kill` z poprawnym PID procesu potomnego i sygnałem SIGTERM.
            let r = unsafe { libc::kill(self.dziecko.id() as libc::pid_t, libc::SIGTERM) };
            Ok(r == 0)
        }
        #[cfg(windows)]
        {
            match self.dziecko.kill() {
                Ok(()) => Ok(true),
                Err(_) => Ok(false),
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            Ok(false)
        }
    }

    fn kill(&mut self) -> Result<bool, BladL> {
        if self.poll()?.is_some() {
            return Ok(true);
        }
        #[cfg(unix)]
        {
            // SAFETY: `kill` z poprawnym PID procesu potomnego i sygnałem SIGKILL.
            let r = unsafe { libc::kill(self.dziecko.id() as libc::pid_t, libc::SIGKILL) };
            Ok(r == 0)
        }
        #[cfg(windows)]
        {
            match self.dziecko.kill() {
                Ok(()) => Ok(true),
                Err(_) => Ok(false),
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            Ok(false)
        }
    }

    fn wait(&mut self, timeout: f64, przerwanie: &mut dyn FnMut() -> Result<(), BladL>) -> Result<bool, BladL> {
        if timeout <= 0.0 {
            przerwanie()?;
            return Ok(self.poll()?.is_some());
        }
        let koniec = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
        loop {
            przerwanie()?;
            if self.poll()?.is_some() {
                return Ok(true);
            }
            let teraz = Instant::now();
            if teraz >= koniec {
                return Ok(false);
            }
            let pozostalo = koniec - teraz;
            std::thread::sleep(pozostalo.min(Duration::from_millis(50)));
        }
    }
}

#[derive(Debug)]
pub(crate) struct SwiatLokalny {
    pub u: Uklad,
    krok_prefillu: Option<i64>,
}

impl SwiatLokalny {
    pub(crate) fn nowy(u: &Uklad) -> Self {
        SwiatLokalny {
            u: u.clone(),
            krok_prefillu: None,
        }
    }

    pub(crate) fn nowy_pusty() -> Self {
        SwiatLokalny {
            u: Uklad::z_pol(std::array::from_fn(|_| PathBuf::new())),
            krok_prefillu: None,
        }
    }

    fn http_zapytanie(
        &mut self,
        metoda: &str,
        url: &str,
        cialo: Option<&[u8]>,
        naglowki: &[(String, String)],
        timeout: f64,
        limit: usize,
        tylko_hf: bool,
    ) -> Result<Vec<u8>, BladHttp> {
        if tylko_hf {
            match url::Url::parse(url) {
                Ok(pars) if pars.host_str() == Some(lokalny_instalator::HF_HOST) => {}
                Ok(_) => {
                    return Err(BladHttp::Polaczenie {
                        tekst: "tylko huggingface.co".to_owned(),
                        powod: "tylko huggingface.co".to_owned(),
                    });
                }
                Err(e) => {
                    return Err(BladHttp::Polaczenie {
                        tekst: e.to_string(),
                        powod: e.to_string(),
                    });
                }
            }
        }
        match crate::http::zapytaj(url, metoda, cialo, naglowki, timeout, limit) {
            Ok(odp) if (200..300).contains(&odp.kod) => Ok(odp.tresc),
            Ok(odp) => {
                let tresc = if metoda == "POST" {
                    odp.tresc.into_iter().take(65536).collect()
                } else {
                    Vec::new()
                };
                Err(BladHttp::Http {
                    kod: i64::from(odp.kod),
                    tresc,
                    tekst: format!("HTTP Error {}", odp.kod),
                })
            }
            Err(tekst) => Err(BladHttp::Polaczenie {
                powod: tekst.clone(),
                tekst,
            }),
        }
    }
}

fn normalizuj(blad: BladL) -> BladL {
    crate::normalizuj_blad_l(blad)
}

fn modele_local_ai(adres: &str, czas: f64) -> Value {
    let url = format!("{}/models", adres.trim_end_matches('/'));
    let bajty = match crate::http::zapytaj(&url, "GET", None, &[], czas, 10_000_000) {
        Ok(odp) if (200..300).contains(&odp.kod) => odp.tresc,
        _ => return Value::Object(Map::new()),
    };
    let Ok(tekst) = String::from_utf8(bajty) else {
        return Value::Object(Map::new());
    };
    let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(&tekst) else {
        return Value::Object(Map::new());
    };
    let mut out = Map::new();
    if let Some(Value::Array(lista)) = mapa.get("data") {
        for wpis in lista {
            let Some(mapa_wpisu) = wpis.as_object() else {
                continue;
            };
            let Some(id) = mapa_wpisu.get("id").and_then(Value::as_str) else {
                continue;
            };
            let okno = mapa_wpisu
                .get("context_length")
                .filter(|v| prawdziwa(v))
                .or_else(|| mapa_wpisu.get("context_window").filter(|v| prawdziwa(v)))
                .or_else(|| {
                    mapa_wpisu
                        .get("meta")
                        .filter(|v| prawdziwa(v))
                        .and_then(Value::as_object)
                        .and_then(|m| m.get("n_ctx"))
                });
            let wartosc = match okno {
                Some(Value::Bool(true)) => json!({"context_length": 1}),
                Some(Value::Number(n)) if n.as_i64().is_some_and(|x| x > 0) || n.as_u64().is_some_and(|x| x > 0) => {
                    json!({"context_length": n})
                }
                _ => json!({}),
            };
            out.insert(id.to_owned(), wartosc);
        }
    }
    Value::Object(out)
}

fn wpis_local_ai(d: &Value, lista: Option<&Value>) -> Result<Value, Blad> {
    let adres = match d.get("adres").filter(|v| prawdziwa(v)) {
        Some(v) => tekst_pythona(v),
        None => local_ai::ADRES.to_owned(),
    };
    let lista = match lista {
        Some(v) => v.clone(),
        None => modele_local_ai(&adres, local_ai::CZAS_S),
    };
    let nazwa = match d.get("nazwa").filter(|v| prawdziwa(v)) {
        Some(v) => tekst_pythona(v),
        None => local_ai::NAZWA.to_owned(),
    };
    let mut w = Map::new();
    w.insert("name".to_owned(), Value::String(nazwa));
    w.insert("base_url".to_owned(), Value::String(adres));
    w.insert("api_mode".to_owned(), Value::String("chat_completions".to_owned()));
    w.insert("discover_models".to_owned(), Value::Bool(true));
    w.insert(
        "enabled".to_owned(),
        Value::Bool(d.get("wlaczony").is_some_and(prawdziwa)),
    );
    if d.get("z_kluczem").is_some_and(prawdziwa) {
        w.insert("key_env".to_owned(), Value::String(local_ai::KLUCZ_ENV.to_owned()));
    }
    if prawdziwa(&lista) {
        w.insert("models".to_owned(), lista);
    }
    Ok(Value::Object(w))
}

fn agenci_profili(u: &Uklad) -> Vec<String> {
    let mut agenci = Vec::new();
    if let Ok(wpisy) = fs::read_dir(u.dane.join("profiles")) {
        for wpis in wpisy.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa == lekki_profil::PROFIL {
                continue;
            }
            if wpis.path().join("config.yaml").is_file() {
                agenci.push(nazwa);
            }
        }
    }
    agenci.sort();
    agenci
}

fn pierwszy_klucz_listy(lista: &Value) -> String {
    match lista {
        Value::Object(mapa) => mapa.keys().next().cloned().unwrap_or_default(),
        Value::Array(elementy) => elementy.first().map(tekst_pythona).unwrap_or_default(),
        Value::String(napis) => napis.chars().next().map(|z| z.to_string()).unwrap_or_default(),
        _ => String::new(),
    }
}

fn zapisz_local_ai(
    u: &Uklad,
    ust: &Value,
    lista: Option<&Value>,
    domyslny: bool,
) -> Result<Value, BladL> {
    let mut d = match ust {
        Value::Object(mapa) => mapa.clone(),
        inne => {
            return Err(BladL::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not a mapping", typ_pythona(inne)),
            )));
        }
    };
    let model = local_ai::model_zapasowy(u, ust, lista).map_err(BladL::Rdzen)?;
    if !model.is_empty() {
        d.insert("model".to_owned(), Value::String(model.clone()));
    }
    if domyslny {
        d.insert("domyslny".to_owned(), Value::Bool(true));
    }
    let d_val = Value::Object(d);
    fs::create_dir_all(&u.stan).map_err(|e| BladL::Rdzen(Blad::systemu(e, &u.stan)))?;
    let tekst = format!("{}\n", dumps(&d_val, false, false, Some(2)));
    przenosne::zapisz_atomowo(&u.stan.join(local_ai::PLIK), tekst.as_bytes(), None, 20).map_err(BladL::Rdzen)?;
    let agenci = agenci_profili(u);
    let w = wpis_local_ai(&d_val, lista).map_err(BladL::Rdzen)?;
    let mut zmiany = Map::new();
    zmiany.insert(format!("providers.{}", local_ai::KLUCZ), w);
    let model_zapasowy = if d_val.get("wlaczony").is_some_and(prawdziwa) {
        model.clone()
    } else {
        String::new()
    };
    if model_zapasowy.is_empty() {
        zmiany.insert(
            "fallback_providers-".to_owned(),
            Value::Array(vec![Value::String(local_ai::KLUCZ.to_owned())]),
        );
    } else {
        zmiany.insert(
            "fallback_providers+".to_owned(),
            Value::Array(vec![json!({"provider": local_ai::KLUCZ, "model": model_zapasowy})]),
        );
    }
    let pierwszy_listy = lista
        .filter(|v| prawdziwa(v))
        .map(pierwszy_klucz_listy)
        .unwrap_or_default();
    let pierwszy = if pierwszy_listy.is_empty() {
        model
    } else {
        pierwszy_listy
    };
    if domyslny && !pierwszy.is_empty() {
        zmiany.insert("model.provider".to_owned(), Value::String(local_ai::KLUCZ.to_owned()));
        zmiany.insert("model.default".to_owned(), Value::String(pierwszy));
    }
    let mut klucze = Map::new();
    for agent in &agenci {
        klucze.insert(agent.clone(), Value::Object(zmiany.clone()));
    }
    let mut zmienione = jarvo_telefon::ustaw_w_profilach(u, &Value::Object(klucze)).map_err(BladL::Rdzen)?;
    let lista_lekki = match lista {
        Some(v) => v.clone(),
        None => Value::Object(Map::new()),
    };
    let mut sasiad = SasiadLekki;
    let lekki = lekki_profil::zapewnij(&mut sasiad, u, Some(&d_val), Some(&lista_lekki)).map_err(BladL::Rdzen)?;
    if lekki.get("zmieniony").is_some_and(prawdziwa) {
        zmienione.push(lekki_profil::PROFIL.to_owned());
    }
    let mut out = Map::new();
    out.insert(
        "profile".to_owned(),
        Value::Array(zmienione.into_iter().map(Value::String).collect()),
    );
    out.insert(
        "agenci".to_owned(),
        Value::Array(agenci.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(out))
}

struct SasiadLekki;

impl lekki_profil::Sasiad for SasiadLekki {
    type Blad = Blad;

    fn token_hex(&mut self, n: usize) -> Result<String, Blad> {
        let z = jarvo_kanal::zaleznosci();
        let bajty = KanalZaleznosci::losowe_bajty(z.as_ref(), n)?;
        let mut wynik = String::with_capacity(n * 2);
        for bajt in bajty {
            use std::fmt::Write as _;
            let _ = write!(&mut wynik, "{bajt:02x}");
        }
        Ok(wynik)
    }

    fn nazwa_local_ai(&mut self) -> Result<String, Blad> {
        Ok(local_ai::NAZWA.to_owned())
    }

    fn adres_local_ai(&mut self) -> Result<String, Blad> {
        Ok(local_ai::ADRES.to_owned())
    }

    fn klucz_local_ai(&mut self) -> Result<String, Blad> {
        Ok(local_ai::KLUCZ.to_owned())
    }

    fn ustawienie_local_ai(&mut self, u: &Uklad) -> Result<Value, Blad> {
        Ok(local_ai::ustawienie(u))
    }

    fn model_zapasowy_local_ai(&mut self, u: &Uklad, d: &Value, lista: Option<&Value>) -> Result<Value, Blad> {
        Ok(Value::String(local_ai::model_zapasowy(u, d, lista)?))
    }

    fn wpis_local_ai(&mut self, d: &Value, lista: Option<&Value>) -> Result<Value, Blad> {
        wpis_local_ai(d, lista)
    }
}

struct AdapterPrzyUzyciu;

impl przy_uzyciu::Sasiedzi<przy_uzyciu::BladOperacji> for AdapterPrzyUzyciu {
    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), przy_uzyciu::BladOperacji> {
        przenosne::zapisz_atomowo(cel, tekst.as_bytes(), None, 20).map_err(przy_uzyciu::BladOperacji::Rdzen)
    }

    fn ustawienia(&mut self) -> Result<Vec<String>, przy_uzyciu::BladOperacji> {
        Ok(instalator::USTAWIENIA.iter().map(|s| (*s).to_owned()).collect())
    }

    fn zainstaluj_venv(
        &mut self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: &mut dyn FnMut(&str) -> Result<(), przy_uzyciu::BladOperacji>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Value, bool), przy_uzyciu::BladOperacji> {
        venvy::zainstaluj::<przy_uzyciu::BladOperacji>(u, app, nazwa, wpis, uv, python, log, przerwanie)
    }
}

fn wpis_pliku_z(plik: &Value) -> Result<WpisPliku, Blad> {
    let mapa = match plik {
        Value::Object(m) => m,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!(
                    "'{}' object has no attribute 'get'",
                    jarvo_rdzen::fundament::json::typ_pythona(inne)
                ),
            ));
        }
    };
    let tekst = |klucz: &str| -> Result<String, Blad> {
        match mapa.get(klucz) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(inne) => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "expected str, bytes or os.PathLike object, not {}",
                    jarvo_rdzen::fundament::json::typ_pythona(inne)
                ),
            )),
            None => Err(Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        }
    };
    let opcjonalny_tekst = |klucz: &str| -> Result<Option<String>, Blad> {
        match mapa.get(klucz) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Ok(None),
        }
    };
    let opcjonalny_i64 = |klucz: &str| -> Result<Option<i64>, Blad> {
        match mapa.get(klucz) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Number(n)) => Ok(n.as_i64()),
            Some(_) => Ok(None),
        }
    };
    let usun = match mapa.get("usun") {
        Some(Value::Array(lista)) => lista.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
        _ => Vec::new(),
    };
    let zmien_nazwe = match mapa.get("zmien_nazwe") {
        Some(Value::Object(mapa_zm)) => mapa_zm
            .iter()
            .filter_map(|(k, v)| v.as_str().map(|nowa| (k.clone(), nowa.to_owned())))
            .collect(),
        _ => Vec::new(),
    };
    Ok(WpisPliku {
        url: tekst("url")?,
        sha256: tekst("sha256")?,
        rozmiar: opcjonalny_i64("rozmiar")?,
        format: opcjonalny_tekst("format")?,
        usun_poziom: opcjonalny_i64("usun_poziom")?.unwrap_or(0),
        nazwa_pliku: opcjonalny_tekst("nazwa_pliku")?,
        usun,
        zmien_nazwe,
    })
}

impl Swiat for SwiatLokalny {
    type Proces = ProcesLokalny;

    fn os_name(&mut self) -> Result<String, BladL> {
        Ok(if WINDOWS { "nt" } else { "posix" }.to_owned())
    }

    fn sys_platform(&mut self) -> String {
        system::SYS_PLATFORM.to_owned()
    }

    fn env_os(&mut self) -> Result<Vec<(String, String)>, BladL> {
        Ok(std::env::vars_os()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
            .collect())
    }

    fn which(&mut self, nazwa: &str) -> Result<Option<PathBuf>, BladL> {
        Ok(przenosne::program(OsStr::new(nazwa), None).map(PathBuf::from))
    }

    fn flagi_tla(&mut self) -> Result<u32, BladL> {
        Ok(przenosne::flagi_tla())
    }

    fn zabij_proces(&mut self, pid: i32, twardo: bool) {
        #[cfg(unix)]
        {
            let sygnal = if twardo { libc::SIGKILL } else { libc::SIGTERM };
            // SAFETY: `kill` z poprawnym PID i sygnałem systemowym.
            unsafe {
                libc::kill(pid as libc::pid_t, sygnal);
            }
        }
        #[cfg(windows)]
        {
            let _ = twardo;
            let _ = nadzorca::zabij_pid(i64::from(pid), None);
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (pid, twardo);
        }
    }

    fn port_wolny(&mut self, host: &str, port: u16) -> Result<bool, BladL> {
        Ok(lokalny_instalator::port_wolny_rdzen(host, port))
    }

    fn uruchom_proces(&mut self, opis: &OpisProcesu) -> Result<Self::Proces, BladUruchomienia> {
        let plik = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&opis.log_plik)
            .map_err(|e| BladUruchomienia::OsError {
                tekst: e.to_string(),
                winerror: e.raw_os_error().map(i64::from),
            })?;
        let plik_bledow = plik.try_clone().map_err(|e| BladUruchomienia::OsError {
            tekst: e.to_string(),
            winerror: e.raw_os_error().map(i64::from),
        })?;
        let Some(program) = opis.argv.first() else {
            return Err(BladUruchomienia::OsError {
                tekst: "brak programu".to_owned(),
                winerror: None,
            });
        };
        let mut cmd = Command::new(program);
        cmd.args(&opis.argv[1..]);
        if !opis.katalog.as_os_str().is_empty() {
            cmd.current_dir(&opis.katalog);
        }
        cmd.env_clear();
        cmd.envs(opis.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::from(plik));
        cmd.stderr(Stdio::from(plik_bledow));

        #[cfg(unix)]
        {
            if opis.start_new_session {
                use std::os::unix::process::CommandExt;
                // SAFETY: setsid w procesie potomnym przed exec, bez użycia pamięci procesu nadrzędnego.
                unsafe {
                    cmd.pre_exec(|| {
                        if libc::setsid() == -1 {
                            return Err(io::Error::last_os_error());
                        }
                        Ok(())
                    });
                }
            }
            let dziecko = cmd.spawn().map_err(|e| BladUruchomienia::OsError {
                tekst: e.to_string(),
                winerror: None,
            })?;
            Ok(ProcesLokalny::nowy(dziecko))
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            if let Some(cf) = opis.creationflags {
                cmd.creation_flags(cf);
            }
            let dziecko = cmd.spawn().map_err(|e| BladUruchomienia::OsError {
                tekst: e.to_string(),
                winerror: e.raw_os_error().map(i64::from),
            })?;
            Ok(ProcesLokalny::nowy(dziecko))
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (opis.creationflags, opis.start_new_session);
            let dziecko = cmd.spawn().map_err(|e| BladUruchomienia::OsError {
                tekst: e.to_string(),
                winerror: None,
            })?;
            Ok(ProcesLokalny::nowy(dziecko))
        }
    }

    fn ram_gb(&mut self, system: &str) -> Result<f64, BladL> {
        Ok(lokalny_instalator::ram_gb(system))
    }

    fn domyslna_sciezka_mlx(&mut self) -> PathBuf {
        if let Some(Value::String(app)) = srodowisko::biezace(&self.u).get("app")
            && !app.is_empty()
        {
            let p = Path::new(app.as_str()).join("jarvo").join("mlx_serwer.py");
            if p.is_file() {
                return p;
            }
        }
        PathBuf::from("mlx_serwer.py")
    }

    fn mlx_krok_prefillu(&mut self) -> i64 {
        if let Some(krok) = self.krok_prefillu {
            return krok;
        }
        self.krok_prefillu = Some(256);
        256
    }

    fn http_get_json(
        &mut self,
        url: &str,
        naglowki: &[(String, String)],
        timeout: f64,
        limit: usize,
        tylko_hf: bool,
    ) -> Result<Vec<u8>, BladHttp> {
        self.http_zapytanie("GET", url, None, naglowki, timeout, limit.saturating_add(1), tylko_hf)
    }

    fn http_get_bytes(
        &mut self,
        url: &str,
        naglowki: &[(String, String)],
        timeout: f64,
        limit: usize,
        tylko_hf: bool,
    ) -> Result<Vec<u8>, BladHttp> {
        self.http_zapytanie("GET", url, None, naglowki, timeout, limit, tylko_hf)
    }

    fn http_post(
        &mut self,
        url: &str,
        cialo: &[u8],
        naglowki: &[(String, String)],
        timeout: f64,
        limit: usize,
    ) -> Result<Vec<u8>, BladHttp> {
        self.http_zapytanie("POST", url, Some(cialo), naglowki, timeout, limit, false)
    }

    fn modele_katalog(&mut self, katalog_modeli: &Path, model: &Value) -> Result<PathBuf, BladL> {
        modele::katalog(katalog_modeli, model).map_err(BladL::Rdzen)
    }

    fn modele_gotowy(&mut self, kat: &Path, model: &Value) -> Result<bool, BladL> {
        modele::gotowy(kat, model).map_err(BladL::Rdzen)
    }

    fn modele_zainstaluj<'a>(
        &mut self,
        nazwa: &str,
        model: &Value,
        katalog_modeli: &Path,
        pasek: bool,
        postep: Option<&mut (dyn FnMut(i64, i64, &str) -> Result<(), BladL> + 'a)>,
    ) -> Result<(), BladL> {
        let mut postep_opt = postep;
        let mut postep_cb = |mam: i64, razem: i64, nazwa_pliku: &str| -> Result<(), BladL> {
            match postep_opt.as_deref_mut() {
                Some(f) => f(mam, razem, nazwa_pliku),
                None => Ok(()),
            }
        };
        let mut log_cb = |_: &str| -> Result<(), BladL> { Ok(()) };
        let mut wyjscie_cb = |_: &str| -> Result<(), BladL> { Ok(()) };
        let mut przerwanie = || Ok::<(), io::Error>(());
        let wynik = modele::zainstaluj::<BladL>(
            nazwa,
            model,
            katalog_modeli,
            pasek,
            &mut log_cb,
            &mut postep_cb,
            &mut wyjscie_cb,
            false,
            &mut przerwanie,
        );
        wynik.map(|_| ()).map_err(normalizuj)
    }

    fn modele_znacznik(&mut self) -> Result<String, BladL> {
        Ok(modele::ZNACZNIK.to_owned())
    }

    fn modele_zrodlo(&mut self) -> Result<String, BladL> {
        Ok(modele::ZRODLO.to_owned())
    }

    fn modele_opis(&mut self, nazwa: &str, model: &Value) -> Result<String, BladL> {
        modele::opis(nazwa, model).map_err(BladL::Rdzen)
    }

    fn pobieracz_agent(&mut self) -> Result<String, BladL> {
        Ok(pobieracz::AGENT.to_owned())
    }

    fn pobieracz_zainstaluj<'a>(
        &mut self,
        nazwa: &str,
        wersja: &str,
        plik: &Value,
        katalog_narzedzi: &Path,
        pobrane: &Path,
        pasek: bool,
        usun_archiwum: bool,
        postep: Option<&mut (dyn FnMut(i64, i64, &str) -> Result<(), BladL> + 'a)>,
    ) -> Result<PathBuf, BladL> {
        let wpis = wpis_pliku_z(plik).map_err(BladL::Rdzen)?;
        let ma_postep = postep.is_some();
        let mut postep_opt = postep;
        let mut postep_cb = |mam: i64, razem: i64, nazwa_pliku: &str| -> Result<(), BladL> {
            match postep_opt.as_deref_mut() {
                Some(f) => f(mam, razem, nazwa_pliku),
                None => Ok(()),
            }
        };
        let mut wyjscie = pobieracz::Stderr;
        let postep_dyn: Option<&mut dyn FnMut(i64, i64, &str) -> Result<(), BladL>> = if ma_postep {
            Some(&mut postep_cb as &mut dyn FnMut(i64, i64, &str) -> Result<(), BladL>)
        } else {
            None
        };
        let mut opcje = OpcjeInstalacji {
            pasek,
            wyjscie: &mut wyjscie,
            usun_archiwum,
            postep: postep_dyn,
        };
        let mut przerwanie = || Ok(());
        pobieracz::zainstaluj::<BladL>(
            nazwa,
            wersja,
            &wpis,
            katalog_narzedzi,
            pobrane,
            &mut opcje,
            &mut przerwanie,
        )
        .map_err(normalizuj)
    }

    fn pobieracz_pobierz<'a>(
        &mut self,
        url: &str,
        cel: &Path,
        sha256: &str,
        rozmiar: Option<i64>,
        nazwa: &str,
        pasek: bool,
        postep: Option<&mut (dyn FnMut(i64, i64, &str) -> Result<(), BladL> + 'a)>,
    ) -> Result<PathBuf, BladL> {
        let ma_postep = postep.is_some();
        let mut postep_opt = postep;
        let mut postep_cb = |mam: i64, razem: i64, nazwa_pliku: &str| -> Result<(), BladL> {
            match postep_opt.as_deref_mut() {
                Some(f) => f(mam, razem, nazwa_pliku),
                None => Ok(()),
            }
        };
        let postep_dyn: Option<&mut dyn FnMut(i64, i64, &str) -> Result<(), BladL>> = if ma_postep {
            Some(&mut postep_cb as &mut dyn FnMut(i64, i64, &str) -> Result<(), BladL>)
        } else {
            None
        };
        let mut wyjscie = pobieracz::Stderr;
        let opcje = OpcjePobierania {
            nazwa: Some(nazwa),
            naglowki: &[],
            proby: 7,
            pasek,
        };
        let mut przerwanie = || Ok(());
        pobieracz::pobierz::<BladL>(
            url,
            cel,
            sha256,
            rozmiar,
            &opcje,
            &mut wyjscie,
            postep_dyn,
            &mut przerwanie,
        )
        .map_err(normalizuj)
    }

    fn pobieracz_w_srodku(&mut self, katalog: &Path, nazwa: &str) -> Result<PathBuf, BladL> {
        pobieracz::w_srodku(katalog, nazwa).map_err(BladL::Rdzen)
    }

    fn local_ai_modele(&mut self, adres: &str, czas: f64) -> Result<Value, BladL> {
        Ok(modele_local_ai(adres, czas))
    }

    fn local_ai_wlacz(&mut self, adres: &str, nazwa: &str, lista: &Value, domyslny: bool) -> Result<Value, BladL> {
        let mut d = Map::new();
        d.insert("wlaczony".to_owned(), Value::Bool(true));
        d.insert(
            "nazwa".to_owned(),
            Value::String(if nazwa.is_empty() {
                local_ai::NAZWA.to_owned()
            } else {
                nazwa.to_owned()
            }),
        );
        d.insert("adres".to_owned(), Value::String(adres.to_owned()));
        let d_val = Value::Object(d);
        let lista_val = if lista.is_null() {
            modele_local_ai(adres, local_ai::CZAS_S)
        } else {
            lista.clone()
        };
        let w = zapisz_local_ai(&self.u, &d_val, Some(&lista_val), domyslny)?;
        let restart = if w.get("profile").is_some_and(prawdziwa) {
            let (wynik, szczegol) = jarvo_telefon::restart_bramy_gdy_wolno(&self.u).map_err(BladL::Rdzen)?;
            Value::Array(vec![Value::String(wynik), Value::String(szczegol)])
        } else {
            Value::Null
        };
        let mut out = Map::new();
        out.insert("lista".to_owned(), lista_val);
        if let Value::Object(mapa) = w {
            for (klucz, wartosc) in mapa {
                out.insert(klucz, wartosc);
            }
        }
        out.insert("restart".to_owned(), restart);
        Ok(Value::Object(out))
    }

    fn local_ai_ustawienie(&mut self) -> Result<Value, BladL> {
        Ok(local_ai::ustawienie(&self.u))
    }

    fn local_ai_zapisz(&mut self, ust: &Value, lista: &Value) -> Result<(), BladL> {
        let lista = if lista.is_null() { None } else { Some(lista) };
        zapisz_local_ai(&self.u, ust, lista, false).map(|_| ())
    }

    fn nadzorca_stan(&mut self) -> Result<Value, BladL> {
        Ok(nadzorca::stan_z_pliku(&self.u))
    }

    fn nadzorca_llama(&mut self) -> Result<String, BladL> {
        Ok(nadzorca::LLAMA.to_owned())
    }

    fn nadzorca_restart(&mut self) -> Result<(), BladL> {
        let klient = nadzorca::polacz_klient(self.u.clone(), 15.0).map_err(BladL::Rdzen)?;
        let z = jarvo_kanal::zaleznosci();
        klient
            .restart(nadzorca::LLAMA, z.as_ref(), &nadzorca::BezPrzerwania)
            .map(|_| ())
            .map_err(|e| BladL::Zewnetrzny(e.to_string()))
    }

    fn przy_uzyciu_natywnie(&mut self) -> Result<bool, BladL> {
        Ok(przy_uzyciu::natywnie(&self.u))
    }

    fn przy_uzyciu_zapisz_wpis(&mut self, klucz: &str, wpis: &Value) -> Result<bool, BladL> {
        let mut sasiedzi = AdapterPrzyUzyciu;
        let mut przerwanie = || Ok(());
        przy_uzyciu::zapisz_wpis::<przy_uzyciu::BladOperacji, _>(&self.u, klucz, wpis, &mut sasiedzi, &mut przerwanie)
            .map_err(|e| match e {
                przy_uzyciu::BladOperacji::PrzyUzyciu(b) => BladL::Zewnetrzny(b.komunikat),
                przy_uzyciu::BladOperacji::Rdzen(b) => BladL::Rdzen(b),
            })
    }

    fn zmiany_hosta_dopisz(&mut self, rodzaj: &str, sciezka: &str, opis: &str) -> Result<(), BladL> {
        let szczegoly = json!({"sciezka": sciezka, "opis": opis});
        let mut przerwanie = || Ok(());
        zmiany_hosta::dopisz::<Blad>(&self.u, rodzaj, szczegoly, &mut przerwanie)
            .map(|_| ())
            .map_err(BladL::Rdzen)
    }

    fn venvy_katalog_dla(&mut self, nazwa: &str, wpis: &Value, python: &Path) -> Result<PathBuf, BladL> {
        venvy::katalog_dla(&self.u, nazwa, wpis, python).map_err(BladL::Rdzen)
    }

    fn venvy_gotowy(&mut self, kat: &Path, wpis: &Value, python: &Path) -> Result<bool, BladL> {
        venvy::gotowy(kat, wpis, python).map_err(BladL::Rdzen)
    }

    fn venvy_python_venvu(&mut self, kat: &Path) -> Result<PathBuf, BladL> {
        Ok(venvy::python_venvu(kat))
    }

    fn venvy_katalog(&mut self, nazwa: &str, wpis: &Value) -> Result<PathBuf, BladL> {
        venvy::katalog(&self.u, nazwa, wpis).map_err(BladL::Rdzen)
    }

    fn venvy_zainstalowany(&mut self, kat: &Path, wpis: &Value) -> Result<bool, BladL> {
        venvy::zainstalowany(kat, wpis).map_err(BladL::Rdzen)
    }

    fn venvy_zainstaluj<'a>(
        &mut self,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: Option<&mut (dyn FnMut(&str) -> Result<(), BladL> + 'a)>,
    ) -> Result<Value, BladL> {
        let mut log_opt = log;
        let mut log_cb = |tekst: &str| -> Result<(), BladL> {
            match log_opt.as_deref_mut() {
                Some(f) => f(tekst),
                None => Ok(()),
            }
        };
        let mut przerwanie = || Ok(());
        let wynik = venvy::zainstaluj::<BladL>(&self.u, app, nazwa, wpis, uv, python, &mut log_cb, &mut przerwanie);
        match wynik {
            Ok((spis, _)) => Ok(spis),
            Err(e) => Err(normalizuj(e)),
        }
    }

    fn wykryj_sprzet_hook(&mut self) -> Result<Sprzet, BladL> {
        let mut przerwanie = || Ok::<(), BladL>(());
        let wykonaj: Option<&mut dyn FnMut(&[String]) -> Result<(i32, String), BladL>> = None;
        lokalny_instalator::wykryj_sprzet(self, None, None, wykonaj, &mut przerwanie)
    }

    fn pobierz_drzewo_hf_hook<'a>(
        &mut self,
        spec: &SpecHF,
        timeout: f64,
        pobierz_json: Option<&mut (dyn FnMut(&str) -> Result<Value, BladL> + 'a)>,
    ) -> Result<Vec<Value>, BladL> {
        lokalny_instalator::pobierz_drzewo_hf(self, spec, timeout, pobierz_json)
    }

    fn zatrzymaj_poprzedni_serwer_hook(&mut self, u: &Uklad) -> Result<(), BladL> {
        let mut przerwanie = || Ok(());
        lokalny_instalator::zatrzymaj_poprzedni_serwer(
            self,
            u,
            lokalny_instalator::LIMIT_STOPU_SERWERA,
            None,
            &mut przerwanie,
        )
    }

    fn nadzorca_pilnuje_hook(&mut self, u: &Uklad) -> Result<bool, BladL> {
        lokalny_instalator::nadzorca_pilnuje_llamy(self, u)
    }

    fn uruchom_z_doborem_okna_hook(
        &mut self,
        u: &Uklad,
        binarka: &Path,
        sciezka_modelu: &Path,
        baza: &[String],
        kandydaci: &[Value],
        alias: &str,
        mmproj: Option<&Path>,
        limit_s: f64,
    ) -> Result<(Self::Proces, Vec<String>, Value, Value), BladL> {
        let mut przerwanie = || Ok(());
        lokalny_instalator::uruchom_z_doborem_okna(
            self,
            u,
            binarka,
            sciezka_modelu,
            baza,
            kandydaci,
            alias,
            mmproj,
            limit_s,
            lokalny_instalator::LIMIT_PROBY_ODPOWIEDZI_S,
            &mut przerwanie,
        )
    }

    fn rozmiar_modelu_z_argv_hook(&mut self, argv: &[String]) -> Result<(Option<PathBuf>, i64), BladL> {
        Ok(lokalny_instalator::rozmiar_modelu_z_argv(argv))
    }

    fn uruchom_proces_w_tle_hook(
        &mut self,
        u: &Uklad,
        argv: &[String],
        katalog: &Path,
        silnik: Option<&str>,
        log_plik: Option<&Path>,
    ) -> Result<Self::Proces, BladL> {
        let mut przerwanie = || Ok(());
        lokalny_instalator::uruchom_proces_w_tle(
            self,
            u,
            argv,
            katalog,
            silnik.unwrap_or("llama"),
            log_plik,
            &mut przerwanie,
        )
    }

    fn czekaj_na_serwer_hook(
        &mut self,
        adres: &str,
        proc: Option<&mut Self::Proces>,
        limit_s: f64,
    ) -> Result<Value, BladL> {
        let mut przerwanie = || Ok::<(), BladL>(());
        let sprawdz: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>> = None;
        lokalny_instalator::czekaj_na_serwer(self, adres, proc, limit_s, sprawdz, &mut przerwanie)
    }

    fn sprawdz_odpowiedz_serwera_hook(
        &mut self,
        adres: &str,
        model: &str,
        timeout: f64,
        proc: Option<&mut Self::Proces>,
        logi_od: Option<&[(PathBuf, i64)]>,
        max_tokens: Option<i64>,
    ) -> Result<Value, BladL> {
        let mut przerwanie = || Ok(());
        lokalny_instalator::sprawdz_odpowiedz_serwera(
            self,
            adres,
            model,
            timeout,
            proc,
            logi_od,
            max_tokens.unwrap_or(1),
            &mut przerwanie,
        )
    }

    fn url_pliku_hf_hook(&mut self, spec: &SpecHF, sciezka: &str) -> Result<String, BladL> {
        Ok(lokalny_instalator::url_pliku_hf(spec, sciezka))
    }

    fn zapewnij_venv_mlx_hook(
        &mut self,
        u: &Uklad,
        app: &Path,
        sprzet: &Sprzet,
        pasek: bool,
    ) -> Result<PathBuf, BladL> {
        let log: Option<&mut dyn FnMut(&str) -> Result<(), BladL>> = None;
        lokalny_instalator::zapewnij_venv_mlx(self, u, app, sprzet, pasek, log)
    }
}

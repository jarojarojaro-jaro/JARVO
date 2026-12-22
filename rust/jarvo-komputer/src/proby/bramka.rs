//! Testowy styk bramki i redakcji Komputera (feature `proby`): protokół JSON na stdin/stdout dla testów pytest.
//! Cała logika bramki i sterownika jest w `crate::bramka` i `crate::sterownik`; ten plik tylko przekazuje wywołania,
//! dane wstrzyknięte w teście (odpowiedzi CDP, okna, maski, wywołanie `wykonaj`) i odpowiedzi.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use base64::Engine as _;
use jarvo_rdzen::komputer_cdp::Przegladarka;
use serde_json::{json, Map, Value};

use crate::sterownik::{self, Okno, Sterownik};

type Blad = (String, String);

struct Most {
    zapis: Mutex<()>,
    pytania: Mutex<HashMap<u64, SyncSender<Option<Value>>>>,
    nastepne_pytanie: AtomicU64,
    zamkniete: AtomicBool,
}

impl Most {
    fn nowy() -> Self {
        Self {
            zapis: Mutex::new(()),
            pytania: Mutex::new(HashMap::new()),
            nastepne_pytanie: AtomicU64::new(1),
            zamkniete: AtomicBool::new(false),
        }
    }

    fn wyslij(&self, wiadomosc: &Value) {
        let Ok(tekst) = serde_json::to_string(wiadomosc) else {
            return;
        };
        let _blokada = self.zapis.lock().unwrap_or_else(|e| e.into_inner());
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }

    fn odpowiedz(&self, id: u64, wynik: Value) {
        self.wyslij(&json!({"typ": "odpowiedz", "id": id, "wynik": wynik}));
    }

    fn blad(&self, id: u64, rodzaj: &str, tekst: &str) {
        self.wyslij(&json!({"typ": "blad", "id": id, "rodzaj": rodzaj, "tekst": tekst}));
    }

    fn pytanie(&self, op: &str, dane: Value) -> Option<Value> {
        let id = self.nastepne_pytanie.fetch_add(1, Ordering::SeqCst);
        let (nadawca, odbiorca) = mpsc::sync_channel(1);
        {
            let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
            if self.zamkniete.load(Ordering::SeqCst) {
                return None;
            }
            mapa.insert(id, nadawca);
        }
        let mut dane_mapy = match dane {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        dane_mapy.insert("typ".to_owned(), Value::String("pytanie".to_owned()));
        dane_mapy.insert("id".to_owned(), json!(id));
        dane_mapy.insert("op".to_owned(), Value::String(op.to_owned()));
        self.wyslij(&Value::Object(dane_mapy));
        match odbiorca.recv_timeout(Duration::from_secs(30)) {
            Ok(wynik) => wynik,
            Err(_) => {
                let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
                mapa.remove(&id);
                None
            }
        }
    }

    fn przyjmij_odpowiedz(&self, wiadomosc: &Value) {
        let Some(id) = wiadomosc.get("id").and_then(Value::as_u64) else {
            return;
        };
        let nadawca = {
            let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
            mapa.remove(&id)
        };
        if let Some(nadawca) = nadawca {
            if wiadomosc.get("blad").is_some() {
                let _ = nadawca.send(None);
            } else {
                let wynik = wiadomosc.get("wynik").cloned().unwrap_or(Value::Null);
                let _ = nadawca.send(Some(wynik));
            }
        }
    }

    fn zamknij_pytania(&self) {
        self.zamkniete.store(true, Ordering::SeqCst);
        let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
        for (_, nadawca) in mapa.drain() {
            let _ = nadawca.send(None);
        }
    }
}

fn tekst<'a>(wiadomosc: &'a Value, klucz: &str) -> Result<&'a str, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_str)
        .ok_or_else(|| ("TypeError".to_owned(), format!("brak tekstu {klucz}")))
}

fn stale_value() -> Value {
    let kolor = sterownik::KOLOR_MASKI_HASLA;
    json!({
        "WERSJA_STEROWNIKA": crate::bramka::WERSJA_STEROWNIKA,
        "KOD_ODMOWY": crate::bramka::KOD_ODMOWY,
        "KOD_BRAK_KOMPUTERA": crate::bramka::KOD_BRAK_KOMPUTERA,
        "UKRYTA_KARTA": sterownik::UKRYTA_KARTA,
        "UKRYTE_HASLO": sterownik::UKRYTE_HASLO,
        "KOLOR_MASKI_HASLA": [kolor.0, kolor.1, kolor.2],
        "KROKI_PACZKI": sterownik::KROKI_PACZKI
            .iter()
            .map(|s| (*s).to_owned())
            .collect::<Vec<_>>(),
        "POWOD_ZRZUTU_HASLA": sterownik::POWOD_ZRZUTU_HASLA,
    })
}

struct FakeCdp {
    b: Arc<Przegladarka>,
    plik: PathBuf,
}

impl Drop for FakeCdp {
    fn drop(&mut self) {
        let _ = self.b.zamknij(1.0, &mut || Ok(()));
        let _ = std::fs::remove_file(&self.plik);
    }
}

static NASTEPNY_PLIK: AtomicU64 = AtomicU64::new(1);

fn zapisz_scenariusz(zawartosc: &str) -> Result<PathBuf, Blad> {
    let numer = NASTEPNY_PLIK.fetch_add(1, Ordering::SeqCst);
    let plik = std::env::temp_dir().join(format!(
        "jarvo-proba-bramka-{}-{numer}.json",
        std::process::id()
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&plik)
            .map_err(|e| {
                (
                    "OSError".to_owned(),
                    format!("nie można zapisać scenariusza CDP: {e}"),
                )
            })?;
        if let Err(e) = f.write_all(zawartosc.as_bytes()) {
            let _ = std::fs::remove_file(&plik);
            return Err((
                "OSError".to_owned(),
                format!("nie można zapisać scenariusza CDP: {e}"),
            ));
        }
    }
    #[cfg(not(unix))]
    {
        if let Err(e) = std::fs::write(&plik, zawartosc) {
            let _ = std::fs::remove_file(&plik);
            return Err((
                "OSError".to_owned(),
                format!("nie można zapisać scenariusza CDP: {e}"),
            ));
        }
    }
    Ok(plik)
}

fn uruchom_fake_cdp(scenariusz: Value) -> Result<FakeCdp, Blad> {
    let tekst_scenariusza = serde_json::to_string(&scenariusz).map_err(|e| {
        (
            "ValueError".to_owned(),
            format!("zły scenariusz CDP: {e}"),
        )
    })?;
    let plik = zapisz_scenariusz(&tekst_scenariusza)?;
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            let _ = std::fs::remove_file(&plik);
            return Err((
                "OSError".to_owned(),
                format!("brak ścieżki programu próby: {e}"),
            ));
        }
    };
    let exe_s = exe.to_string_lossy().into_owned();
    let env = vec![(
        "JARVO_PROBA_CDP".to_owned(),
        plik.to_string_lossy().into_owned(),
    )];
    let argumenty = vec!["proba-bramka".to_owned()];
    let b = Arc::new(Przegladarka::new());
    if let Err(e) = b.start(&exe_s, &argumenty, &[], &env, None, &mut || Ok(())) {
        let _ = std::fs::remove_file(&plik);
        return Err((
            "OSError".to_owned(),
            format!("nie można uruchomić serwera CDP próby: {e}"),
        ));
    }
    Ok(FakeCdp { b, plik })
}

fn okno_z_value(wartosc: &Value) -> Result<Okno, Blad> {
    let obj = wartosc
        .as_object()
        .ok_or_else(|| ("TypeError".to_owned(), "okno ma być obiektem".to_owned()))?;
    let nr = obj.get("nr").and_then(Value::as_u64).unwrap_or(0);
    let target = obj.get("target_id").and_then(Value::as_str).unwrap_or("");
    let sesja = obj.get("sesja").and_then(Value::as_str).unwrap_or("");
    let okno = Okno::nowy(nr, target, sesja);
    {
        let mut d = okno.stan();
        if let Some(s) = obj.get("tytul").and_then(Value::as_str) {
            d.tytul = s.to_owned();
        }
        if let Some(s) = obj.get("url").and_then(Value::as_str) {
            d.url = s.to_owned();
        }
        if let Some(v) = obj.get("dialog") {
            if !v.is_null() {
                d.dialog = Some(v.clone());
            }
        }
        if let Some(s) = obj.get("pasek").and_then(Value::as_str) {
            d.pasek = Some(s.to_owned());
        }
        if let Some(arr) = obj.get("rozmiar").and_then(Value::as_array) {
            if arr.len() == 2 {
                if let (Some(sz), Some(wy)) = (arr[0].as_f64(), arr[1].as_f64()) {
                    d.rozmiar = (sz, wy);
                }
            }
        }
        if let Some(b) = obj.get("zmierzone").and_then(Value::as_bool) {
            d.zmierzone = b;
        }
        if let Some(v) = obj.get("stan") {
            if !v.is_null() {
                d.stan = Some(v.clone());
            }
        }
        if let Some(v) = obj.get("przed") {
            if !v.is_null() {
                d.przed = v.clone();
            }
        }
        if let Some(s) = obj.get("wlasciciel").and_then(Value::as_str) {
            d.wlasciciel = Some(s.to_owned());
        }
        if let Some(s) = obj.get("byly").and_then(Value::as_str) {
            d.byly = Some(s.to_owned());
        }
        if let Some(b) = obj.get("gotowe").and_then(Value::as_bool) {
            d.gotowe = b;
        }
        if let Some(v) = obj.get("okno_przegl").and_then(Value::as_i64) {
            d.okno_przegl = Some(v);
        }
        if let Some(v) = obj.get("gmail_3ds").and_then(Value::as_u64) {
            d.gmail_3ds = Some(v);
        }
        if let Some(v) = obj.get("skala").and_then(Value::as_f64) {
            d.skala = v;
        }
        if let Some(v) = obj.get("wybor_pliku") {
            if !v.is_null() {
                d.wybor_pliku = Some(v.clone());
            }
        }
        if let Some(v) = obj.get("wybor_wlasciciela") {
            if !v.is_null() {
                d.wybor_wlasciciela = Some(v.clone());
            }
        }
    }
    Ok(okno)
}

fn zbuduj(
    spec: &Value,
    dodatkowe_okno: Option<&Value>,
) -> Result<(Arc<Sterownik>, Option<FakeCdp>), Blad> {
    let cdp = spec.get("cdp").and_then(Value::as_object);
    let fake = match cdp {
        Some(mapa) if !mapa.is_empty() => Some(uruchom_fake_cdp(Value::Object(mapa.clone()))?),
        _ => None,
    };
    let b = match &fake {
        Some(f) => Arc::clone(&f.b),
        None => Arc::new(Przegladarka::new()),
    };
    let pobrane = std::env::temp_dir().join("jarvo-proba-bramka");
    let st = Sterownik::nowy(b, pobrane, true, None, None, None, None, None);
    {
        let mut maski = sterownik::zamek(&st.maski);
        if let Some(lista) = spec.get("hasla").and_then(Value::as_array) {
            for haslo in lista.iter().filter_map(Value::as_str) {
                maski.dodaj(haslo, sterownik::UKRYTE_HASLO);
            }
        }
        if let Some(lista) = spec.get("karty").and_then(Value::as_array) {
            for karta in lista.iter().filter_map(Value::as_str) {
                maski.dodaj(karta, sterownik::UKRYTA_KARTA);
            }
        }
    }
    {
        let mut stan = st.stan();
        if let Some(lista) = spec.get("okna").and_then(Value::as_array) {
            for o in lista {
                let okno = okno_z_value(o)?;
                stan.okna.insert(okno.nr, okno);
            }
        }
        if let Some(o) = dodatkowe_okno {
            let okno = okno_z_value(o)?;
            stan.okna.insert(okno.nr, okno);
        }
        stan.aktywne = spec.get("aktywne").and_then(Value::as_u64);
        stan.pobrania_start = spec
            .get("pobrania_start")
            .and_then(Value::as_u64)
            .unwrap_or(0);
    }
    Ok((st, fake))
}

fn blad_sterownika(e: sterownik::Blad, st: &Sterownik) -> Blad {
    (
        "RuntimeError".to_owned(),
        format!("{}: {}", e.kod, st.bez_hasla(&e.tekst)),
    )
}

fn prostokat_z(wartosc: &Value) -> Result<(i64, i64, i64, i64), Blad> {
    let a = wartosc
        .as_array()
        .ok_or_else(|| ("TypeError".to_owned(), "prostokąt ma być listą".to_owned()))?;
    if a.len() != 4 {
        return Err((
            "ValueError".to_owned(),
            "prostokąt ma mieć cztery liczby".to_owned(),
        ));
    }
    let liczba = |v: &Value| -> Result<i64, Blad> {
        v.as_i64()
            .ok_or_else(|| ("TypeError".to_owned(), "zła liczba prostokąta".to_owned()))
    };
    Ok((
        liczba(&a[0])?,
        liczba(&a[1])?,
        liczba(&a[2])?,
        liczba(&a[3])?,
    ))
}

fn uruchom_bramke(wiadomosc: &Value) -> Result<Value, Blad> {
    let args: Vec<String> = wiadomosc
        .get("args")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let root = wiadomosc.get("root").and_then(Value::as_str);
    let exe = std::env::current_exe().map_err(|e| {
        (
            "OSError".to_owned(),
            format!("brak ścieżki programu: {e}"),
        )
    })?;
    let mut cmd = Command::new(exe);
    cmd.arg("bramka");
    cmd.args(&args);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match root {
        Some(r) => {
            cmd.env("JARVO_ROOT", r);
        }
        None => {
            cmd.env_remove("JARVO_ROOT");
        }
    }
    let output = cmd.output().map_err(|e| {
        (
            "OSError".to_owned(),
            format!("nie można uruchomić bramki: {e}"),
        )
    })?;
    Ok(json!({
        "returncode": output.status.code().unwrap_or(-1),
        "stdout": String::from_utf8_lossy(&output.stdout).into_owned(),
        "stderr": String::from_utf8_lossy(&output.stderr).into_owned(),
    }))
}

fn obsluz_zadanie(op: &str, wiadomosc: &Value, most: &Arc<Most>) -> Result<Value, Blad> {
    let puste = Value::Null;
    let spec = wiadomosc.get("spec").unwrap_or(&puste);
    match op {
        "stale" => Ok(stale_value()),
        "uruchom" => uruchom_bramke(wiadomosc),
        "bez_numeru_karty" => {
            let tresc = tekst(wiadomosc, "tekst")?;
            Ok(Value::String(sterownik::bez_numeru_karty(tresc)))
        }
        "zamaz_prostokaty_png" => {
            let dane_b64 = tekst(wiadomosc, "dane")?;
            let dane = base64::engine::general_purpose::STANDARD
                .decode(dane_b64.as_bytes())
                .map_err(|_| ("ValueError".to_owned(), "złe dane PNG".to_owned()))?;
            let mut prostokaty: Vec<(i64, i64, i64, i64)> = Vec::new();
            if let Some(lista) = wiadomosc.get("prostokaty").and_then(Value::as_array) {
                for pr in lista {
                    prostokaty.push(prostokat_z(pr)?);
                }
            }
            match sterownik::obraz::zamaz_prostokaty_png(&dane, &prostokaty) {
                Some(zamazane) => Ok(Value::String(
                    base64::engine::general_purpose::STANDARD.encode(zamazane),
                )),
                None => Ok(Value::Null),
            }
        }
        "blad" => {
            let kod = tekst(wiadomosc, "kod")?;
            let tresc = tekst(wiadomosc, "tekst")?;
            let sc = wiadomosc.get("sc").cloned().unwrap_or_else(|| json!({}));
            Ok(sterownik::blad(kod, tresc, sc))
        }
        "bez_hasla" => {
            let (st, _fake) = zbuduj(spec, None)?;
            let tresc = tekst(wiadomosc, "tekst")?;
            Ok(Value::String(st.bez_hasla(tresc)))
        }
        "bez_karty" => {
            let (st, _fake) = zbuduj(spec, None)?;
            let wartosc = tekst(wiadomosc, "wartosc")?;
            Ok(Value::String(st.bez_karty(wartosc)))
        }
        "element_paska" => {
            let okno_spec = wiadomosc
                .get("okno")
                .ok_or_else(|| ("TypeError".to_owned(), "brak okna".to_owned()))?;
            let (st, _fake) = zbuduj(spec, Some(okno_spec))?;
            let okno = okno_z_value(okno_spec)?;
            Ok(st.element_paska(&okno))
        }
        "elementy" => {
            let okno_spec = wiadomosc
                .get("okno")
                .ok_or_else(|| ("TypeError".to_owned(), "brak okna".to_owned()))?;
            let zasloniete = wiadomosc
                .get("zasloniete")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let (st, _fake) = zbuduj(spec, Some(okno_spec))?;
            let okno = okno_z_value(okno_spec)?;
            match st.elementy(&okno, zasloniete) {
                Ok((elementy, _mapa, info)) => {
                    Ok(json!({"elementy": elementy, "info": info}))
                }
                Err(e) => Err(blad_sterownika(e, &st)),
            }
        }
        "paragon" => {
            let okno_spec = wiadomosc
                .get("okno")
                .ok_or_else(|| ("TypeError".to_owned(), "brak okna".to_owned()))?;
            let tresc = tekst(wiadomosc, "tekst")?;
            let (st, _fake) = zbuduj(spec, Some(okno_spec))?;
            let okno = okno_z_value(okno_spec)?;
            let (efekt, opis) = st.paragon(&okno, tresc);
            Ok(json!([efekt, opis]))
        }
        "wywolaj" => {
            let nazwa = tekst(wiadomosc, "nazwa")?.to_owned();
            let args = wiadomosc.get("args").cloned().unwrap_or_else(|| json!({}));
            let mut konfig = wiadomosc
                .get("konfig")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let wl = wiadomosc
                .get("wl")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let wykonaj_id = wiadomosc.get("wykonaj_id").and_then(Value::as_u64);
            let (st, _fake) = zbuduj(spec, None)?;
            let most_kopia = Arc::clone(most);
            let mut wykonaj_fn = move |nazwa_wyk: &str, argumenty: Value| -> Value {
                match most_kopia.pytanie(
                    "wykonaj",
                    json!({"token": wykonaj_id, "nazwa": nazwa_wyk, "args": argumenty}),
                ) {
                    Some(wynik) => wynik,
                    None => sterownik::blad("blad", "brak wyniku wykonaj", json!({})),
                }
            };
            let wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value> = if wykonaj_id.is_some() {
                let funkcja: &mut dyn FnMut(&str, Value) -> Value = &mut wykonaj_fn;
                Some(funkcja)
            } else {
                None
            };
            Ok(st.wywolaj(&nazwa, &args, &mut konfig, wykonaj, wl.as_deref()))
        }
        _ => Err(("ValueError".to_owned(), format!("nieznana operacja {op}"))),
    }
}

#[cfg(unix)]
fn zapisz_fd(fd: i32, dane: &[u8]) -> bool {
    let mut zostalo = dane;
    while !zostalo.is_empty() {
        // SAFETY: wskaźnik na `zostalo` ma podaną długość, deskryptor `fd` należy do potoku CDP.
        let n = unsafe {
            libc::write(
                fd,
                zostalo.as_ptr() as *const libc::c_void,
                zostalo.len(),
            )
        };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return false;
        }
        if n == 0 {
            return false;
        }
        zostalo = &zostalo[n as usize..];
    }
    true
}

#[cfg(unix)]
fn serwer_cdp_unix(mapa: &Map<String, Value>) -> i32 {
    let czyt = 3i32;
    let pisz = 4i32;
    let mut bufor: Vec<u8> = Vec::new();
    let mut kawalek = [0u8; 1 << 16];
    loop {
        // SAFETY: wskaźnik na `kawalek` ma podaną długość, deskryptor 3 należy do potoku CDP.
        let n = unsafe {
            libc::read(
                czyt,
                kawalek.as_mut_ptr() as *mut libc::c_void,
                kawalek.len(),
            )
        };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return 1;
        }
        if n == 0 {
            return 0;
        }
        bufor.extend_from_slice(&kawalek[..n as usize]);
        while let Some(poz) = bufor.iter().position(|&b| b == 0) {
            let linia: Vec<u8> = bufor.drain(..=poz).collect();
            let tresc = &linia[..linia.len().saturating_sub(1)];
            if tresc.is_empty() {
                continue;
            }
            let Ok(wiadomosc) = serde_json::from_slice::<Value>(tresc) else {
                continue;
            };
            let id = wiadomosc.get("id").cloned().unwrap_or(Value::Null);
            let metoda = wiadomosc
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("");
            let wynik = mapa.get(metoda).cloned().unwrap_or_else(|| json!({}));
            let odp = json!({"id": id, "result": wynik});
            let Ok(mut dane) = serde_json::to_vec(&odp) else {
                return 1;
            };
            dane.push(0);
            if !zapisz_fd(pisz, &dane) {
                return 1;
            }
            if metoda == "Browser.close" {
                return 0;
            }
        }
    }
}

#[cfg(windows)]
fn zapisz_handle(uchwyt: windows_sys::Win32::Foundation::HANDLE, dane: &[u8]) -> bool {
    use std::ptr;
    use windows_sys::Win32::Storage::FileSystem::WriteFile;
    let mut zostalo = dane;
    while !zostalo.is_empty() {
        let mut zapisano: u32 = 0;
        // SAFETY: wskaźnik na `zostalo` ma podaną długość, uchwyt należy do potoku CDP.
        let ok = unsafe {
            WriteFile(
                uchwyt,
                zostalo.as_ptr(),
                zostalo.len().min(u32::MAX as usize) as u32,
                &mut zapisano,
                ptr::null_mut(),
            )
        };
        if ok == 0 || zapisano == 0 {
            return false;
        }
        zostalo = &zostalo[zapisano as usize..];
    }
    true
}

#[cfg(windows)]
fn serwer_cdp_windows(mapa: &Map<String, Value>) -> i32 {
    use std::ptr;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::ReadFile;
    let mut czyt: Option<HANDLE> = None;
    let mut pisz: Option<HANDLE> = None;
    for arg in std::env::args() {
        if let Some(reszta) = arg.strip_prefix("--remote-debugging-io-pipes=") {
            let mut czesci = reszta.split(',');
            let r = czesci.next().and_then(|s| s.parse::<usize>().ok());
            let w = czesci.next().and_then(|s| s.parse::<usize>().ok());
            if let (Some(r), Some(w)) = (r, w) {
                czyt = Some(r as usize as HANDLE);
                pisz = Some(w as usize as HANDLE);
            }
        }
    }
    let (Some(czyt), Some(pisz)) = (czyt, pisz) else {
        return 64;
    };
    let mut bufor: Vec<u8> = Vec::new();
    let mut kawalek = [0u8; 1 << 16];
    loop {
        let mut przeczytano: u32 = 0;
        // SAFETY: wskaźnik na `kawalek` ma podaną długość, uchwyt należy do potoku CDP.
        let ok = unsafe {
            ReadFile(
                czyt,
                kawalek.as_mut_ptr(),
                kawalek.len().min(u32::MAX as usize) as u32,
                &mut przeczytano,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return 1;
        }
        if przeczytano == 0 {
            return 0;
        }
        bufor.extend_from_slice(&kawalek[..przeczytano as usize]);
        while let Some(poz) = bufor.iter().position(|&b| b == 0) {
            let linia: Vec<u8> = bufor.drain(..=poz).collect();
            let tresc = &linia[..linia.len().saturating_sub(1)];
            if tresc.is_empty() {
                continue;
            }
            let Ok(wiadomosc) = serde_json::from_slice::<Value>(tresc) else {
                continue;
            };
            let id = wiadomosc.get("id").cloned().unwrap_or(Value::Null);
            let metoda = wiadomosc
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("");
            let wynik = mapa.get(metoda).cloned().unwrap_or_else(|| json!({}));
            let odp = json!({"id": id, "result": wynik});
            let Ok(mut dane) = serde_json::to_vec(&odp) else {
                return 1;
            };
            dane.push(0);
            if !zapisz_handle(pisz, &dane) {
                return 1;
            }
            if metoda == "Browser.close" {
                return 0;
            }
        }
    }
}

fn serwer_cdp(sciezka: &str) -> i32 {
    let scenariusz: Value = std::fs::read_to_string(sciezka)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| Value::Object(Map::new()));
    let mapa = scenariusz.as_object().cloned().unwrap_or_default();
    #[cfg(unix)]
    {
        serwer_cdp_unix(&mapa)
    }
    #[cfg(windows)]
    {
        serwer_cdp_windows(&mapa)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = mapa;
        64
    }
}

pub(crate) fn main() -> i32 {
    if let Ok(sciezka) = std::env::var("JARVO_PROBA_CDP") {
        return serwer_cdp(&sciezka);
    }
    let most = Arc::new(Most::nowy());
    let stdin = io::stdin();
    let mut linie = stdin.lock().lines();
    let mut watki: Vec<thread::JoinHandle<()>> = Vec::new();
    while let Some(linia) = linie.next() {
        let linia = match linia {
            Ok(linia) => linia,
            Err(_) => break,
        };
        if linia.trim().is_empty() {
            continue;
        }
        let wiadomosc: Value = match serde_json::from_str(&linia) {
            Ok(wiadomosc) => wiadomosc,
            Err(_) => continue,
        };
        let typ = wiadomosc
            .get("typ")
            .and_then(Value::as_str)
            .unwrap_or("");
        match typ {
            "odpowiedz" => most.przyjmij_odpowiedz(&wiadomosc),
            "zadanie" => {
                let id = wiadomosc.get("id").and_then(Value::as_u64).unwrap_or(0);
                let op = wiadomosc
                    .get("op")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                if op == "koniec" {
                    most.zamknij_pytania();
                    most.odpowiedz(id, Value::Null);
                    break;
                }
                let most_kopia = Arc::clone(&most);
                watki.push(thread::spawn(move || {
                    match obsluz_zadanie(&op, &wiadomosc, &most_kopia) {
                        Ok(wynik) => most_kopia.odpowiedz(id, wynik),
                        Err((rodzaj, tekst)) => most_kopia.blad(id, &rodzaj, &tekst),
                    }
                }));
            }
            _ => {}
        }
    }
    most.zamknij_pytania();
    for watek in watki {
        let _ = watek.join();
    }
    0
}

use super::*;

use std::io;
use std::sync::LazyLock;

use regex::Regex;

use jarvo_rdzen::fundament::json::{dumps, parsuj};
use jarvo_rdzen::przenosne::{chron, czytaj_tekst, zapisz_atomowo, Kodowanie, Zamek};
use jarvo_rdzen::system::{py_split, py_strip};
use jarvo_rdzen::zmiany_hosta::casefold;

use super::sejf::{losowe_bajty, losowe_z_zakresu, losowy_indeks};

static CZWORKA_IP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d+(?:\.\d+){3}$").expect("wzór adresu IP"));

static NIEDRUKOWALNY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{C}\p{Z}]").expect("wzór znaków niedrukowalnych"));

static IPV_FUTURE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^v[0-9a-fA-F]+\..+$").expect("wzór IPvFuture"));

/// Wnętrze nawiasów hosta jak `_check_bracketed_host` z Pythona: IPv6 albo IPvFuture.
fn poprawny_host_w_nawiasach(wnetrze: &str) -> bool {
    (wnetrze.starts_with('v') && IPV_FUTURE.is_match(wnetrze))
        || wnetrze.parse::<std::net::Ipv6Addr>().is_ok()
}

/// `str.isprintable()` z Pythona: wszystkie znaki poza kategoriami C i Z, z wyjątkiem spacji ASCII.
fn czy_drukowalny(znak: char) -> bool {
    if znak == ' ' {
        return true;
    }
    let mut bufor = [0u8; 4];
    let napis = znak.encode_utf8(&mut bufor);
    !NIEDRUKOWALNY.is_match(napis)
}

/// `Path.resolve()` z Pythona (strict=False): rozwiązuje dowiązania (także na nieistniejący cel) i normalizuje `..` i `.`.
fn rozwin_sciezke(p: &Path) -> PathBuf {
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::path::Component;

    let mut biezacy = if p.is_absolute() {
        PathBuf::new()
    } else {
        std::env::current_dir().unwrap_or_default()
    };
    let mut kolejka: VecDeque<OsString> = VecDeque::new();
    for czesc in p.components() {
        match czesc {
            Component::Prefix(pref) => {
                biezacy = PathBuf::from(pref.as_os_str());
            }
            Component::RootDir => {
                let sep = std::path::MAIN_SEPARATOR.to_string();
                if biezacy.as_os_str().is_empty() {
                    biezacy = PathBuf::from(sep.as_str());
                } else if !biezacy
                    .as_os_str()
                    .to_string_lossy()
                    .ends_with(std::path::MAIN_SEPARATOR)
                {
                    biezacy.push(sep.as_str());
                }
            }
            Component::CurDir => {}
            Component::ParentDir => kolejka.push_back(OsString::from("..")),
            Component::Normal(czesc) => kolejka.push_back(czesc.to_os_string()),
        }
    }
    let mut dowiazan = 0usize;
    while let Some(czesc) = kolejka.pop_front() {
        if czesc.to_str() == Some("..") {
            biezacy.pop();
            continue;
        }
        if czesc.is_empty() || czesc.to_str() == Some(".") {
            continue;
        }
        biezacy.push(czesc.as_os_str());
        match std::fs::symlink_metadata(&biezacy) {
            Ok(meta) if meta.file_type().is_symlink() && dowiazan < 40 => {
                let Ok(cel) = std::fs::read_link(&biezacy) else {
                    continue;
                };
                dowiazan += 1;
                biezacy.pop();
                let absolutny = cel.is_absolute();
                let mut czesci_celu: Vec<OsString> = Vec::new();
                if absolutny {
                    biezacy = PathBuf::new();
                }
                for czesc_celu in cel.components() {
                    match czesc_celu {
                        Component::Prefix(pref) => {
                            biezacy = PathBuf::from(pref.as_os_str());
                        }
                        Component::RootDir => {
                            let sep = std::path::MAIN_SEPARATOR.to_string();
                            if biezacy.as_os_str().is_empty() {
                                biezacy = PathBuf::from(sep.as_str());
                            } else if !biezacy
                                .as_os_str()
                                .to_string_lossy()
                                .ends_with(std::path::MAIN_SEPARATOR)
                            {
                                biezacy.push(sep.as_str());
                            }
                        }
                        Component::CurDir => {}
                        Component::ParentDir => czesci_celu.push(OsString::from("..")),
                        Component::Normal(cz) => czesci_celu.push(cz.to_os_string()),
                    }
                }
                for czesc_celu in czesci_celu.into_iter().rev() {
                    kolejka.push_front(czesc_celu);
                }
            }
            Ok(_) => {
                if let Ok(kanon) = std::fs::canonicalize(&biezacy) {
                    biezacy = kanon;
                }
            }
            Err(_) => {}
        }
    }
    biezacy
}

fn token_hex(ile: usize) -> Wynik<String> {
    let bajty = losowe_bajty(ile).ok_or_else(|| Blad::nowy("los", "brak losowości"))?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut wynik = String::with_capacity(ile * 2);
    for b in bajty {
        wynik.push(HEX[(b >> 4) as usize] as char);
        wynik.push(HEX[(b & 0x0f) as usize] as char);
    }
    Ok(wynik)
}

/// `_klawisz(okno, "Backspace", [])` z Pythona: rawKeyDown i keyUp, bez modyfikatorów.
fn klawisz_backspace(sterownik: &Sterownik, okno: &Okno) -> Wynik<()> {
    sterownik.wejscie(
        okno,
        "Input.dispatchKeyEvent",
        json!({
            "type": "rawKeyDown",
            "key": "Backspace",
            "code": "Backspace",
            "windowsVirtualKeyCode": 8,
            "modifiers": 0
        }),
        None,
    )?;
    let dialog = {
        let d = okno.stan();
        d.dialog.as_ref().map(prawda).unwrap_or(false)
    };
    if !dialog {
        sterownik.wejscie(
            okno,
            "Input.dispatchKeyEvent",
            json!({
                "type": "keyUp",
                "key": "Backspace",
                "code": "Backspace",
                "windowsVirtualKeyCode": 8,
                "modifiers": 0
            }),
            None,
        )?;
    }
    Ok(())
}

impl Sterownik {
    /// Bezpieczna nazwa domeny z adresu http(s) karty (bez ścieżek, `..` i nazw urządzeń Windows).
    pub(crate) fn domena_hasla(url: &str) -> Option<String> {
        // Python 3.14 `urlsplit`: usuwa \t, \r, \n i wiodące znaki C0 oraz spację.
        let oczyszczony: String = url
            .chars()
            .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
            .collect();
        let url = oczyszczony.trim_start_matches(|c: char| c <= ' ');
        let mut reszta = url;
        let mut scheme = "";
        if let Some(i) = url.find(':') {
            if i > 0 {
                let kand = &url[..i];
                if kand
                    .chars()
                    .next()
                    .map(|c| c.is_ascii_alphabetic())
                    .unwrap_or(false)
                    && kand
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
                {
                    scheme = kand;
                    reszta = &url[i + 1..];
                }
            }
        }
        if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
            return None;
        }
        if !reszta.starts_with("//") {
            return None;
        }
        let po = &reszta[2..];
        let koniec = po
            .find(|c| c == '/' || c == '?' || c == '#')
            .unwrap_or(po.len());
        let netloc = &po[..koniec];
        let ma_lewy = netloc.contains('[');
        let ma_prawy = netloc.contains(']');
        if ma_lewy != ma_prawy {
            return None;
        }
        if ma_lewy && ma_prawy {
            let lewy = netloc.find('[').unwrap_or(0);
            let prawy = netloc.find(']').unwrap_or(0);
            if prawy < lewy || !poprawny_host_w_nawiasach(&netloc[lewy + 1..prawy]) {
                return None;
            }
        }
        let host = if let Some(reszta) = netloc.strip_prefix('[') {
            let Some(prawy) = reszta.find(']') else {
                return None;
            };
            &reszta[..prawy]
        } else {
            let hostinfo = match netloc.rfind('@') {
                Some(i) => &netloc[i + 1..],
                None => netloc,
            };
            if let Some(lewy) = hostinfo.find('[') {
                let Some(prawy) = hostinfo[lewy + 1..].find(']').map(|p| lewy + 1 + p) else {
                    return None;
                };
                let wnetrze = &hostinfo[lewy + 1..prawy];
                if !poprawny_host_w_nawiasach(wnetrze) {
                    return None;
                }
                wnetrze
            } else {
                if hostinfo.contains(']') {
                    return None;
                }
                match hostinfo.find(':') {
                    Some(i) => &hostinfo[..i],
                    None => hostinfo,
                }
            }
        };
        let mut domena = host.to_lowercase();
        while domena.ends_with('.') {
            domena.pop();
        }
        if let Some(reszta) = domena.strip_prefix("www.") {
            domena = reszta.to_owned();
        }
        if domena.is_empty()
            || domena.contains("..")
            || NAZWY_URZADZEN.contains(&domena.as_str())
            || !DOMENA_HASLA.is_match(&domena).unwrap_or(false)
        {
            return None;
        }
        Some(domena)
    }

    /// Domena rejestrowalna (`accounts.x.com -> x.com`; `example.co.uk -> example.co.uk`); `None` dla IP,
    /// pojedynczej nazwy i wspólnych hostingów (`github.io`, `vercel.app`…), żeby różne strony nie dzieliły hasła.
    pub(crate) fn baza_domeny(domena: &str) -> Option<String> {
        if !domena.contains('.') || CZWORKA_IP.is_match(domena) {
            return None;
        }
        let czlony: Vec<&str> = domena.split('.').collect();
        let ostatni = *czlony.last()?;
        let przedostatni = czlony[czlony.len() - 2];
        if czlony.len() == 2
            && ostatni.chars().count() == 2
            && DRUGI_POZIOM_DOMENY.contains(&przedostatni)
        {
            return None;
        }
        let baza = if czlony.len() >= 3
            && ostatni.chars().count() == 2
            && DRUGI_POZIOM_DOMENY.contains(&przedostatni)
        {
            czlony[czlony.len() - 3..].join(".")
        } else {
            czlony[czlony.len() - 2..].join(".")
        };
        if WSPOLNE_HOSTINGI.contains(&baza.as_str()) {
            None
        } else {
            Some(baza)
        }
    }

    pub(crate) fn plik_sejfu_hasel(&self, domena: &str) -> Wynik<PathBuf> {
        let Some(sejf) = self.sejf_hasel.as_ref() else {
            return Err(Blad::nowy(
                "strona",
                "nieprawidłowa domena strony dla sejfu haseł",
            ));
        };
        let katalog = rozwin_sciezke(sejf);
        let plik = rozwin_sciezke(&sejf.join(format!("{domena}.json")));
        if plik.parent() != Some(katalog.as_path()) {
            return Err(Blad::nowy(
                "strona",
                "nieprawidłowa domena strony dla sejfu haseł",
            ));
        }
        Ok(plik)
    }

    pub(crate) fn czytaj_wpis_hasla(plik: &Path, domena: &str) -> Wynik<Option<Map<String, Value>>> {
        let tekst = match czytaj_tekst(plik, Kodowanie::Utf8, 10) {
            Ok(t) => t,
            Err(jarvo_rdzen::Blad::System { zrodlo, .. })
                if zrodlo.kind() == io::ErrorKind::NotFound =>
            {
                return Ok(None);
            }
            Err(_) => {
                return Err(Blad::nowy(
                    "haslo",
                    format!("wpis hasła dla {domena} w sejfie jest nieczytelny"),
                ));
            }
        };
        let dane = match serde_json::from_str::<Value>(&tekst) {
            Ok(Value::Object(mapa)) => mapa,
            _ => {
                return Err(Blad::nowy(
                    "haslo",
                    format!("wpis hasła dla {domena} w sejfie jest nieczytelny"),
                ));
            }
        };
        let poprawne_haslo = matches!(
            dane.get("haslo"),
            Some(Value::String(haslo)) if !haslo.is_empty()
        );
        if !poprawne_haslo {
            return Err(Blad::nowy(
                "haslo",
                format!("wpis hasła dla {domena} w sejfie jest nieczytelny"),
            ));
        }
        Ok(Some(dane))
    }

    pub(crate) fn generuj_haslo(dlugosc: usize, grupy: &[&str]) -> Wynik<String> {
        let dlugosc = dlugosc.min(64).max(grupy.len());
        let znaki: Vec<char> = grupy.join("").chars().collect();
        let mut haslo: Vec<char> = Vec::with_capacity(dlugosc);
        for grupa in grupy {
            let grupa_znaki: Vec<char> = grupa.chars().collect();
            if grupa_znaki.is_empty() {
                return Err(Blad::nowy("los", "brak znaków hasła"));
            }
            let indeks = losowy_indeks(grupa_znaki.len())
                .ok_or_else(|| Blad::nowy("los", "brak losowości"))?;
            haslo.push(grupa_znaki[indeks]);
        }
        while haslo.len() < dlugosc {
            if znaki.is_empty() {
                return Err(Blad::nowy("los", "brak znaków hasła"));
            }
            let indeks =
                losowy_indeks(znaki.len()).ok_or_else(|| Blad::nowy("los", "brak losowości"))?;
            haslo.push(znaki[indeks]);
        }
        for i in (1..haslo.len()).rev() {
            let indeks = losowy_indeks(i + 1)
                .ok_or_else(|| Blad::nowy("los", "brak losowości"))?;
            haslo.swap(i, indeks);
        }
        Ok(haslo.into_iter().collect())
    }

    /// Hasło konta w tej domenie (albo pokrewnej subdomenie tej samej witryny) z sejfu albo nowe (losowe,
    /// zapisane przed wpisaniem pod blokadą, więc dwa zadania naraz nie nadpiszą sobie hasła);
    /// zwraca `(hasło, czy nowe, klucz domeny w sejfie)`.
    pub(crate) fn haslo_z_sejfu(
        &self,
        domena: &str,
        login: Option<&Value>,
        dlugosc: usize,
        grupy: &[&str],
    ) -> Wynik<(String, bool, String)> {
        let login = py_strip(&tekst_lub_pusty(login)).to_owned();
        if login.chars().count() > 200 || login.chars().any(|c| !czy_drukowalny(c)) {
            return Err(Blad::nowy(
                "login",
                "podaj pełny login konta, najwyżej 200 znaków drukowalnych",
            ));
        }
        let _sejf_lock = zamek(&self.sejf_hasel_lock);
        let Some(sejf_hasel) = self.sejf_hasel.clone() else {
            return Err(Blad::nowy(
                "sejf_hasel",
                "Komputer nie ma sejfu haseł; hasło wpisuje właściciel",
            ));
        };
        if let Err(e) = std::fs::create_dir_all(&sejf_hasel) {
            return Err(Blad::nowy("system", e.to_string()));
        }
        let _ = chron(&sejf_hasel, Some(true));
        let zamek_pliku = Zamek::new(&sejf_hasel.join(".hasla.lock"), true);
        let _blokada = zamek_pliku
            .zajmij(&mut || -> io::Result<()> { Ok(()) })
            .map_err(|e| Blad::nowy("system", e.to_string()))?;
        let baza = Self::baza_domeny(domena);
        let mut pasujace: Vec<(String, Map<String, Value>)> = Vec::new();
        let mut plik = self.plik_sejfu_hasel(domena)?;
        if let Ok(odczyt) = std::fs::read_dir(&sejf_hasel) {
            for wpis in odczyt {
                let Ok(wpis) = wpis else {
                    continue;
                };
                let nazwa_os = wpis.file_name();
                let Some(nazwa_s) = nazwa_os.to_str() else {
                    continue;
                };
                if !nazwa_s.ends_with(".json") {
                    continue;
                }
                let stem = Path::new(nazwa_s)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                let host = stem.split('@').next().unwrap_or("").to_lowercase();
                let pasuje_domena = host.as_str() == domena
                    || match &baza {
                        None => false,
                        Some(b) => Self::baza_domeny(&host).as_deref() == Some(b.as_str()),
                    };
                if !pasuje_domena {
                    continue;
                }
                let p = sejf_hasel.join(nazwa_s);
                let dowiazanie = std::fs::symlink_metadata(&p)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false);
                if dowiazanie {
                    return Err(Blad::nowy("haslo", "wpis sejfu nie może być dowiązaniem"));
                }
                let dane = match Self::czytaj_wpis_hasla(&p, &host)? {
                    Some(dane) => dane,
                    None => continue,
                };
                let domena_wpisu = dane
                    .get("domena")
                    .cloned()
                    .unwrap_or_else(|| Value::String(host.clone()));
                if !matches!(&domena_wpisu, Value::String(s) if s.as_str() == host.as_str()) {
                    return Err(Blad::nowy(
                        "haslo",
                        "domena wpisu nie zgadza się z nazwą pliku",
                    ));
                }
                let zapisany = tekst_lub_pusty(dane.get("login"));
                if login.is_empty() || casefold(&login) == casefold(&zapisany) {
                    pasujace.push((host, dane));
                }
            }
        }
        if pasujace.len() > 1 && !login.is_empty() {
            let wybrane: Vec<(String, Map<String, Value>)> = pasujace
                .iter()
                .filter(|wpis| wpis.0.as_str() == domena)
                .cloned()
                .collect();
            if !wybrane.is_empty() {
                pasujace = wybrane;
            }
        }
        if pasujace.len() > 1 {
            return Err(Blad::nowy(
                "login",
                "niejednoznaczne konto w sejfie, podaj dokładny login konta",
            ));
        }
        if let Some((host, dane)) = pasujace.into_iter().next() {
            if host.as_str() != domena && login.is_empty() {
                return Err(Blad::nowy(
                    "login",
                    "na innej subdomenie podaj login konta z sejfu",
                ));
            }
            let haslo = dane
                .get("haslo")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            return Ok((haslo, false, host));
        }
        if plik.exists() {
            let token = token_hex(16)?;
            plik = self.plik_sejfu_hasel(&format!("{domena}@{token}"))?;
        }
        let haslo = Self::generuj_haslo(dlugosc, grupy)?;
        let mut wpis = Map::new();
        wpis.insert("haslo".to_owned(), Value::String(haslo.clone()));
        wpis.insert("login".to_owned(), Value::String(login));
        wpis.insert("domena".to_owned(), Value::String(domena.to_owned()));
        wpis.insert(
            "utworzono".to_owned(),
            Value::String(chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()),
        );
        Self::zapisz_haslo(&plik, &Value::Object(wpis), domena)?;
        Ok((haslo, true, domena.to_owned()))
    }

    pub(crate) fn zapisz_haslo(plik: &Path, dane: &Value, domena: &str) -> Wynik<()> {
        let rodzic = match plik.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let nazwa_bledu = if domena.is_empty() {
            plik.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_owned()
        } else {
            domena.to_owned()
        };
        let blad_zapisu = || {
            Blad::nowy(
                "sejf_hasel",
                format!("nie udało się zapisać hasła dla {nazwa_bledu} w sejfie"),
            )
        };
        std::fs::create_dir_all(rodzic).map_err(|_| blad_zapisu())?;
        let _ = chron(rodzic, Some(true));
        let tekst = format!("{}\n", dumps(dane, false, false, None));
        zapisz_atomowo(plik, tekst.as_bytes(), Some(0o600), 20).map_err(|_| blad_zapisu())?;
        chron(plik, Some(false)).map_err(|_| blad_zapisu())?;
        Ok(())
    }

    pub(crate) fn zbierz_pola_hasla(
        &self,
        okno: &Okno,
        zasloniete: bool,
    ) -> Wynik<Vec<(Cel, Value, Value)>> {
        let (wszystkie, pelna, _) = self.elementy(okno, zasloniete)?;
        let mut pola: Vec<(Cel, Value, Value)> = Vec::new();
        for el in wszystkie {
            let Some(idx) = el.get("element_index").and_then(Value::as_i64) else {
                continue;
            };
            let Some(cel) = pelna.get(&idx).cloned() else {
                continue;
            };
            let rola_ok = el.get("role").and_then(Value::as_str) == Some(ROLA_HASLA);
            if !rola_ok
                || cel.0.as_str() == "dialog"
                || cel.0.as_str() == "pasek"
                || cel.1 <= 0
            {
                continue;
            }
            let mut wylaczone_stanem = false;
            if let Some(Value::Array(stany)) = el.get("states") {
                for stan in stany {
                    if let Some(stan) = stan.as_str() {
                        if stan == "disabled" || stan == "readonly" {
                            wylaczone_stanem = true;
                            break;
                        }
                    }
                }
            }
            if wylaczone_stanem {
                continue;
            }
            if let Some(Value::Object(ramka_el)) = el.get("frame") {
                let w = ramka_el
                    .get("w")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let h = ramka_el
                    .get("h")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                if w <= 1.0 || h <= 1.0 {
                    continue;
                }
            }
            let wynik_cech = (|| -> Wynik<Value> {
                let obiekt = self.obiekt(okno, &cel.0, cel.1, cel.2.as_deref())?;
                self.js(&cel.0, &obiekt, JS_CECHY_HASLA, &[], true)
            })();
            let cechy = match wynik_cech {
                Ok(Value::Object(mapa)) => Value::Object(mapa),
                Ok(inne) => {
                    if prawda(&inne) {
                        inne
                    } else {
                        json!({})
                    }
                }
                Err(_) => json!({"widoczne": true}),
            };
            let wylaczone = cechy.get("disabled").map(prawda).unwrap_or(false);
            let tylko_do_odczytu = cechy.get("readonly").map(prawda).unwrap_or(false);
            let widoczne = cechy.get("widoczne").map(prawda).unwrap_or(true);
            if wylaczone || tylko_do_odczytu || !widoczne {
                continue;
            }
            pola.push((cel, el, cechy));
        }
        Ok(pola)
    }

    /// Widoczne pola hasła strony i jej ramek (nowe hasło i jego powtórzenie): `(lista (cel, el, cechy),
    /// czy_wszystkie_przykryte)`. Najpierw nieprzykryte; jeśli nie ma żadnego, zwraca przykryte, żeby dojazd zgłosił
    /// `element_przesloniety` z zasłoną.
    pub(crate) fn pola_hasla(&self, okno: &Okno) -> Wynik<(Vec<(Cel, Value, Value)>, bool)> {
        let pola = self.zbierz_pola_hasla(okno, true)?;
        if !pola.is_empty() {
            return Ok((pola, false));
        }
        let przykryte = self.zbierz_pola_hasla(okno, false)?;
        let czy_przykryte = !przykryte.is_empty();
        Ok((przykryte, czy_przykryte))
    }

    /// Długość i grupy znaków nowego hasła zgodne z `minlength`, `maxlength` i `pattern` pól formularza.
    pub(crate) fn wymagania_hasla(
        &self,
        okno: &Okno,
        pola: &[(Cel, Value, Value)],
    ) -> Wynik<(usize, Vec<&'static str>)> {
        let mut min_dl_opcja: Option<i64> = None;
        let mut max_dl_opcja: Option<i64> = None;
        for (_, _, cechy) in pola {
            if let Some(v) = cechy.get("minlength") {
                if prawda(v) {
                    let n = jako_i64_val(v).unwrap_or(0);
                    min_dl_opcja = Some(match min_dl_opcja {
                        Some(m) => m.max(n),
                        None => n,
                    });
                }
            }
            if let Some(v) = cechy.get("maxlength") {
                if prawda(v) {
                    let n = jako_i64_val(v).unwrap_or(0);
                    max_dl_opcja = Some(match max_dl_opcja {
                        Some(m) => m.min(n),
                        None => n,
                    });
                }
            }
        }
        let min_dl = min_dl_opcja.unwrap_or(0);
        let max_dl = max_dl_opcja.unwrap_or(0);
        let mut dlugosc: i64 = if min_dl > DLUGOSC_HASLA as i64 {
            min_dl.min(64)
        } else {
            DLUGOSC_HASLA as i64
        };
        if max_dl > 0 && max_dl < dlugosc {
            dlugosc = max_dl.max(4);
        }
        let mut z_wzorcem: Vec<&Cel> = Vec::new();
        for (cel, _, cechy) in pola {
            if cechy.get("pattern").map(prawda).unwrap_or(false) {
                z_wzorcem.push(cel);
            }
        }
        let dl = dlugosc as usize;
        if z_wzorcem.is_empty() {
            return Ok((dl, ZNAKI_HASLA.to_vec()));
        }
        // próbka testowa z samych klas znaków (nigdy prawdziwe hasło): sprawdzamy, czy pattern przyjmuje znaki specjalne
        let grupy1: Vec<&'static str> = ZNAKI_HASLA.to_vec();
        let mut grupy2: Vec<&'static str> = ZNAKI_HASLA[..3].to_vec();
        grupy2.push("!@#$%");
        let grupy3: Vec<&'static str> = ZNAKI_HASLA[..3].to_vec();
        for grupy in [grupy1, grupy2, grupy3] {
            let mut probka = String::new();
            for g in &grupy {
                if let Some(znak) = g.chars().next() {
                    probka.push(znak);
                }
            }
            let dl_probki = probka.chars().count();
            if dl_probki == 0 {
                continue;
            }
            let powtorzen = (dl / dl_probki) + 1;
            let rozciagnieta = probka.repeat(powtorzen);
            let probka: String = rozciagnieta.chars().take(dl).collect();
            let mut pasuje = true;
            for cel in &z_wzorcem {
                let cel: &Cel = *cel;
                let wynik_js = (|| -> Wynik<Value> {
                    let obiekt = self.obiekt(okno, &cel.0, cel.1, cel.2.as_deref())?;
                    self.js(
                        &cel.0,
                        &obiekt,
                        JS_PASUJE_WZORZEC,
                        &[Value::String(probka.clone())],
                        true,
                    )
                })();
                match wynik_js {
                    Ok(v) => {
                        if !prawda(&v) {
                            pasuje = false;
                            break;
                        }
                    }
                    Err(_) => {}
                }
            }
            if pasuje {
                return Ok((dl, grupy));
            }
        }
        Ok((dl, ZNAKI_HASLA.to_vec()))
    }

    /// Hasło konta w polach hasła strony (rejestracja: hasło i powtórzenie; logowanie: jedno pole): z sejfu dla
    /// domeny tej karty (albo pokrewnej subdomeny), a bez wpisu nowe, losowe i zapisane w sejfie przed wpisaniem.
    /// Wpisywanie jak ręką (klik, fokus sprawdzony, stara treść zastąpiona, znak po znaku); hasła nie ma w wyniku
    /// ani w dzienniku.
    pub(crate) fn fill_password(&self, args: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let ma_dialog = {
            let d = okno.stan();
            d.dialog.as_ref().map(prawda).unwrap_or(false)
        };
        if ma_dialog {
            return Ok(blad(
                "cel",
                "strona czeka na okno JavaScript: najpierw OK albo Anuluj (zrób get_window_state)",
                json!({}),
            ));
        }
        let url = {
            let d = okno.stan();
            d.url.clone()
        };
        let domena = match Self::domena_hasla(&url) {
            Some(d) => d,
            None => {
                return Ok(blad(
                    "strona",
                    concat!(
                        "fill_password działa na stronie z adresem http(s) (formularz logowania albo ",
                        "rejestracji)"
                    ),
                    json!({}),
                ));
            }
        };
        if self.sejf_hasel.is_none() {
            return Ok(blad(
                "sejf_hasel",
                "Komputer nie ma sejfu haseł; hasło wpisuje właściciel",
                json!({}),
            ));
        }
        let (pola, przykryte) = self.pola_hasla(&okno)?;
        if pola.is_empty() {
            return Ok(blad(
                "pola_hasla",
                concat!(
                    "na stronie nie ma pola hasła (może jest w kolejnym kroku formularza albo pod ",
                    "przyciskiem „Hasło”); przejdź do niego i spróbuj znowu"
                ),
                json!({}),
            ));
        }
        if pola.len() >= 2 {
            let mut ma_stare = false;
            for (_, el, cechy) in &pola {
                let auto_tekst = tekst_lub_pusty(cechy.get("autocomplete"));
                let auto = py_split(&auto_tekst).last().unwrap_or("");
                let napis_pola = format!(
                    "{} {} {} {}",
                    tekst_lub_pusty(el.get("label")),
                    tekst_lub_pusty(cechy.get("name")),
                    tekst_lub_pusty(cechy.get("placeholder")),
                    tekst_lub_pusty(cechy.get("id")),
                );
                if auto == "current-password" || STARE_HASLO.is_match(&napis_pola) {
                    ma_stare = true;
                    break;
                }
            }
            if ma_stare || pola.len() >= 3 {
                return Ok(blad(
                    "zmiana_hasla",
                    concat!(
                        "strona ma pole obecnego/starego hasła obok nowego (zmiana hasła); ",
                        "fill_password służy do rejestracji i logowania, nie do zmiany hasła"
                    ),
                    json!({}),
                ));
            }
        }
        if przykryte {
            // pole jest zasłonięte: sprawdź dojazd zanim wygenerujesz i zapiszesz nowe hasło w sejfie
            let pierwszy = pola[0].0.clone();
            let (sx, sy) =
                self.srodek(&okno, &pierwszy.0, pierwszy.1, pierwszy.2.as_deref())?;
            let _ = self.dojedz(&okno, Some(&pierwszy), sx, sy)?;
        }
        let (dlugosc, grupy) = self.wymagania_hasla(&okno, &pola)?;
        let (haslo, nowe, domena_sejfu) =
            self.haslo_z_sejfu(&domena, args.get("login"), dlugosc, &grupy)?;
        {
            let mut wpisane = zamek(&self.wpisane_hasla);
            wpisane.insert(haslo.clone());
        }
        {
            let mut d = okno.stan();
            d.pasek = None;
        }
        self.przed(&okno);
        let mut potwierdzone = true;
        for (cel, _, _) in &pola {
            let (sx, sy) = self.srodek(&okno, &cel.0, cel.1, cel.2.as_deref())?;
            let (x, y) = self.dojedz(&okno, Some(cel), sx, sy)?;
            self.mysz(&okno, x, y, "left", 1, 0, Some(cel))?;
            self.fokus_po_kliknieciu(&okno, cel, x, y)?;
            let operacja = (|| -> Wynik<()> {
                let obiekt = self.obiekt(&okno, &cel.0, cel.1, cel.2.as_deref())?;
                self.js(
                    &cel.0,
                    &obiekt,
                    "function(){ if (this.select) this.select(); }",
                    &[],
                    true,
                )?;
                klawisz_backspace(self, &okno)
            })();
            let _ = operacja;
            for znak in haslo.chars() {
                self.wejscie(
                    &okno,
                    "Input.insertText",
                    json!({"text": znak.to_string()}),
                    None,
                )?;
                std::thread::sleep(std::time::Duration::from_secs_f64(losowe_z_zakresu(
                    0.01, 0.03,
                )));
            }
            let wynik_wartosci = (|| -> Wynik<Value> {
                let obiekt = self.obiekt(&okno, &cel.0, cel.1, cel.2.as_deref())?;
                self.js(&cel.0, &obiekt, JS_WARTOSC_FOKUSU, &[], true)
            })();
            match wynik_wartosci {
                Ok(Value::String(wartosc)) if wartosc == haslo => {}
                _ => potwierdzone = false,
            }
        }
        let rodzaj = if nowe {
            "nowe, wygenerowane i zapisane w sejfie"
        } else {
            "z sejfu"
        };
        let liczba = if pola.len() == 1 { "pole" } else { "pola" };
        let tekst = format!(
            "hasło do {} ({}) wpisane w {} {} hasła; właściciel odczyta je poleceniem `jarvo komputer hasla {}`",
            domena_sejfu,
            rodzaj,
            pola.len(),
            liczba,
            domena_sejfu
        );
        let delivery = tekst_lub(args.get("delivery_mode"), "background");
        let mut wynik = self.po_dzialaniu(&okno, &tekst, &delivery, json!({}))?;
        let is_error = wynik.get("isError").map(prawda).unwrap_or(false);
        if potwierdzone && !is_error {
            let nowy_tekst = format!("{tekst}; wartość pola sprawdzona");
            let mut ustaw_tekst = false;
            if let Some(obj) = wynik.as_object_mut() {
                if let Some(Value::Object(sc)) = obj.get_mut("structuredContent") {
                    if sc.get("effect").and_then(Value::as_str) != Some("confirmed") {
                        sc.insert("message".to_owned(), Value::String(nowy_tekst.clone()));
                        ustaw_tekst = true;
                    }
                    sc.insert("effect".to_owned(), Value::String("confirmed".to_owned()));
                }
                if ustaw_tekst {
                    if let Some(Value::Array(content)) = obj.get_mut("content") {
                        if let Some(Value::Object(pierwszy)) = content.get_mut(0) {
                            pierwszy.insert("text".to_owned(), Value::String(nowy_tekst));
                        }
                    }
                }
            }
        }
        Ok(wynik)
    }
}

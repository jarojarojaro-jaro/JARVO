//! Ścieżki zgód: realpath, klucze porównań, miejsca decyzji i werdykt jednej ścieżki.
//! Port `zgody/plugin/__init__.py` (c69cbc2b), wiersze 599-871.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use jarvo_rdzen::fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_rdzen::system;
use jarvo_rdzen::zmiany_hosta::casefold;
use unicode_normalization::UnicodeNormalization;

/// Ten kod działa na Windows.
pub const WINDOWS: bool = cfg!(windows);
/// Ten kod działa na macOS.
pub const MACOS: bool = cfg!(target_os = "macos");

pub const CHRONIONE_KATALOGI: [&str; 5] = [".git", ".vscode", ".idea", ".claude", ".hermes"];
pub const CHRONIONE_PLIKI: [&str; 12] = [
    ".gitconfig",
    ".bashrc",
    ".zshrc",
    ".npmrc",
    ".mcp.json",
    ".bash_profile",
    ".bash_login",
    ".profile",
    ".zprofile",
    ".zshenv",
    ".zlogin",
    ".envrc",
];
pub const PLIKI_INSTRUKCJI: [&str; 4] = ["agents.md", "claude.md", "soul.md", ".cursorrules"];
pub const NAZWA_KONFIGU: &str = "config.yaml";
pub const ROBOCZE_PROFILU: [&str; 7] = [
    "cache",
    "home",
    "workspace",
    "plans",
    "sandboxes",
    "audio_cache",
    "image_cache",
];
pub const KOD_FLOTY_PROFILU: [(&str, &str); 6] = [
    ("skills", "zainstalowane skille"),
    ("plugins", "wtyczki"),
    ("hooks", "haki bramy"),
    ("scripts", "skrypty floty"),
    ("SOUL.md", "instrukcja agenta"),
    ("mcp.json", "serwery MCP"),
];
pub const ZLECENIE_FLOTY: &str = "DLA-CLAUDE.md";
pub const KOD_FLOTY: &str = "kod floty";
pub const HERMES_CZEKA: &str = "zapis, o który Hermes pyta człowieka";
pub const URZADZENIA_PUSTE: [&str; 6] = [
    "/dev/null",
    "/dev/stdout",
    "/dev/stderr",
    "/dev/tty",
    "/dev/fd/1",
    "/dev/fd/2",
];

fn zawiera(lista: &[&str], s: &str) -> bool {
    lista.iter().any(|x| *x == s)
}

pub fn urzadzenie_puste(s: &str) -> bool {
    zawiera(&URZADZENIA_PUSTE, s)
}

/// Git Bash `/c/Users/x`, `/cygdrive/c/...`, `/mnt/c/...` na `C:\Users\x` (tylko Windows; jak local.py:117-125).
pub fn z_msys(s: &str) -> String {
    if !WINDOWS {
        return s.to_owned();
    }
    let reszta = match s.strip_prefix('/') {
        Some(r) => r,
        None => return s.to_owned(),
    };
    let po_prefiksie = if let Some(r) = reszta.strip_prefix("cygdrive/") {
        r
    } else if let Some(r) = reszta.strip_prefix("mnt/") {
        r
    } else {
        reszta
    };
    let mut znaki = po_prefiksie.chars();
    let Some(litera) = znaki.next() else {
        return s.to_owned();
    };
    if !litera.is_ascii_alphabetic() {
        return s.to_owned();
    }
    let ogon = &po_prefiksie[litera.len_utf8()..];
    let ogon_do_grupy = if ogon.is_empty() || ogon == "\n" {
        ""
    } else if let Some(reszta_ogona) = ogon.strip_prefix('/') {
        let bez_koncowego_nl = reszta_ogona.strip_suffix('\n').unwrap_or(reszta_ogona);
        if bez_koncowego_nl.contains('\n') {
            return s.to_owned();
        }
        &ogon[..1 + bez_koncowego_nl.len()]
    } else {
        return s.to_owned();
    };
    let ogon = ogon_do_grupy.replace('/', "\\");
    let ogon = if ogon.is_empty() { "\\".to_owned() } else { ogon };
    format!("{}:{ogon}", litera.to_ascii_uppercase())
}

/// Przestrzeń NT (`\??\`, `\\.\`, `\\?\`) po zamianie `/` na `\`.
pub fn przestrzen_nt(s: &str) -> bool {
    let t = s.replace('/', "\\");
    t.starts_with("\\??\\") || t.starts_with("\\\\.\\") || t.starts_with("\\\\?\\")
}

pub fn unc(s: &str) -> bool {
    WINDOWS && (s.starts_with("\\\\") || s.starts_with("//")) && !przestrzen_nt(s)
}

/// Postać do porównań: bez `\\?\`, bez wielkości liter na Windows i macOS (+ NFC na macOS), bez końcowego ukośnika.
pub fn klucz(p: &str) -> String {
    let mut s = p.to_owned();
    if WINDOWS {
        if let Some(reszta) = s.strip_prefix("\\\\?\\UNC\\") {
            s = format!("\\\\{reszta}");
        } else if let Some(reszta) = s.strip_prefix("\\\\?\\") {
            s = reszta.to_owned();
        }
        s = system::normcase(OsStr::new(&s)).to_string_lossy().into_owned();
    } else if MACOS {
        let nfc: String = s.nfc().collect();
        s = casefold(&nfc);
    }
    while s.chars().count() > 1 {
        let Some(ostatni) = s.chars().last() else {
            break;
        };
        if ostatni != '\\' && ostatni != '/' {
            break;
        }
        let rodzic = system::dirname(OsStr::new(&s));
        if rodzic.as_os_str() == OsStr::new(&s) {
            break;
        }
        s.pop();
    }
    s
}

pub fn wewnatrz(k: &str, korzen: &str) -> bool {
    if korzen.is_empty() {
        return false;
    }
    if k == korzen {
        return true;
    }
    let ostatni = korzen.chars().last().unwrap();
    if ostatni == '\\' || ostatni == '/' {
        k.starts_with(korzen)
    } else {
        k.strip_prefix(korzen)
            .is_some_and(|reszta| reszta.starts_with(std::path::MAIN_SEPARATOR))
    }
}

/// Rzeczywista ścieżka (realpath: dowiązania, junction, `..`); None = nie wiadomo, gdzie leży.
pub fn realna(surowa: &str, baza: Option<&str>, powloka: bool, dom: Option<&str>) -> Option<String> {
    let mut s = system::py_strip(surowa).to_owned();
    if s.is_empty() || s.contains('\0') || przestrzen_nt(&s) {
        return None;
    }
    if s == "~" || s.starts_with("~/") || (WINDOWS && s.starts_with("~\\")) {
        let dom_baza = dom
            .filter(|d| !d.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(crate::kontekst::dom);
        let nowe = if s.chars().count() > 1 {
            let ogon = &s[2..];
            system::join(OsStr::new(&dom_baza), OsStr::new(ogon))
                .to_string_lossy()
                .into_owned()
        } else {
            dom_baza
        };
        s = nowe;
    } else if s.starts_with('~') {
        let rozwiniete = system::rozwin_dom_os(OsStr::new(&s))
            .to_string_lossy()
            .into_owned();
        if rozwiniete.starts_with('~') {
            return None;
        }
        s = rozwiniete;
    }
    if WINDOWS {
        s = z_msys(&s);
        if unc(&s) {
            return Some(system::normpath(OsStr::new(&s)).to_string_lossy().into_owned());
        }
        if powloka && (s.is_empty() || s.starts_with('/') || s.starts_with('\\')) {
            return None;
        }
    }
    if !system::isabs(OsStr::new(&s)) {
        let baza = match baza {
            Some(b) if !b.is_empty() => b,
            _ => return None,
        };
        let b = if WINDOWS { z_msys(baza) } else { baza.to_owned() };
        if WINDOWS && (unc(&b) || przestrzen_nt(&b)) {
            return None;
        }
        s = system::join(OsStr::new(&b), OsStr::new(&s))
            .to_string_lossy()
            .into_owned();
    }
    if !WINDOWS && s.contains('\0') {
        return None;
    }
    match system::realpath(OsStr::new(&s)) {
        Ok(p) => Some(p.to_string_lossy().into_owned()),
        Err(_) => None,
    }
}

/// Nazwa do porównań: bez wielkości liter; na Windows bez strumienia ADS i bez końcowych kropek i spacji.
pub fn skladnik(s: &str) -> String {
    let mut s = s;
    if WINDOWS {
        let przed = s.split(':').next().unwrap_or(s);
        let obciete = przed.trim_end_matches(|c| c == ' ' || c == '.');
        if !obciete.is_empty() {
            s = obciete;
        }
    }
    let nfc: String = s.nfc().collect();
    casefold(&nfc)
}

fn znajdz_sep_nt(b: &[u8], od: usize) -> Option<usize> {
    (od..b.len()).find(|&i| b[i] == b'\\' || b[i] == b'/')
}

/// Część `ntpath.splitdrive(p)[1]` (korzeń i ogon) bez dysku/UNC.
fn nt_splitdrive_tail(p: &str) -> &str {
    let normp: Vec<u8> = p.bytes().map(|b| if b == b'/' { b'\\' } else { b }).collect();
    let b = normp.as_slice();
    if b.first() == Some(&b'\\') {
        if b.get(1) == Some(&b'\\') {
            let unc = b.len() >= 8
                && b[..8]
                    .iter()
                    .map(|&x| x.to_ascii_uppercase())
                    .eq(*b"\\\\?\\UNC\\");
            let start = if unc { 8 } else { 2 };
            let Some(i) = znajdz_sep_nt(b, start) else {
                return "";
            };
            let Some(j) = znajdz_sep_nt(b, i + 1) else {
                return "";
            };
            return &p[j..];
        }
        return p;
    }
    if b.get(1) == Some(&b':') {
        return &p[2..];
    }
    p
}

pub fn skladniki(k: &str, korzen: Option<&str>) -> Vec<String> {
    let rel: &str = match korzen {
        Some(kor) if !kor.is_empty() && wewnatrz(k, kor) => k.strip_prefix(kor).unwrap_or(k),
        _ => {
            if WINDOWS {
                nt_splitdrive_tail(k)
            } else {
                k
            }
        }
    };
    rel.split(|c| c == '\\' || c == '/')
        .filter(|c| !c.is_empty())
        .map(skladnik)
        .collect()
}

/// Folder startu, który nie może być „projektem”: korzeń dysku, katalog domowy i jego przodkowie.
pub fn zbyt_szeroki(k: &str) -> bool {
    if system::dirname(OsStr::new(k)).as_os_str() == OsStr::new(k) {
        return true;
    }
    let domy = [
        system::rozwin_dom_os(OsStr::new("~"))
            .to_string_lossy()
            .into_owned(),
        std::env::var("USERPROFILE").unwrap_or_default(),
        std::env::var("HOME").unwrap_or_default(),
    ];
    for d in domy {
        if d.is_empty() {
            continue;
        }
        let Ok(real) = system::realpath(OsStr::new(&d)) else {
            continue;
        };
        let real_tekst = real.to_string_lossy();
        let kd = klucz(&real_tekst);
        if k == kd.as_str() || wewnatrz(&kd, k) {
            return true;
        }
    }
    false
}

#[derive(Clone, Debug, Default)]
pub struct Miejsca {
    /// pytaj | projekt (pełny ocenia się jak projekt)
    pub tryb: String,
    /// None albo klucz KONTEKSTY
    pub bez_czl: Option<String>,
    pub yolo: bool,
    pub folder: Option<String>,
    pub folder_k: Option<String>,
    pub karta: Option<String>,
    pub karta_k: Option<String>,
    pub wiedza: String,
    pub misje: String,
    pub dozwolone: Vec<String>,
    pub dane: Vec<String>,
    pub robocze: Vec<String>,
    /// (klucz, opis): kod floty, zapis = block z radą
    pub flota: Vec<(String, String)>,
    pub konfig_k: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Werdykt {
    /// ok | pytaj | blokuj | hermes (Hermes zapyta albo odmówi sam) | nieznana
    pub rodzaj: String,
    /// do komunikatu
    pub sciezka: String,
    pub powod: String,
    /// powód z listy „zawsze pytaj”: nie omija go stała zgoda na polecenie
    pub zawsze: bool,
}

pub fn profil(home: &Path) -> String {
    let rodzic = rodzic_pathlib(home);
    if nazwa_path(&rodzic).to_lowercase() == "profiles" {
        nazwa_path(home)
    } else {
        "host".to_owned()
    }
}

pub fn korzen_danych(home: &Path) -> PathBuf {
    let rodzic = rodzic_pathlib(home);
    if nazwa_path(&rodzic).to_lowercase() == "profiles" {
        rodzic_pathlib(&rodzic)
    } else {
        system::pathlib(home.as_os_str())
    }
}

/// Postać tekstu dla `k_realny`: `str` bez zmian (jak `str(p)` dla napisu), `Path` jak `str(Path(p))`.
pub trait TekstKlucza {
    fn tekst_klucza(&self) -> String;
}

impl TekstKlucza for str {
    fn tekst_klucza(&self) -> String {
        self.to_owned()
    }
}

impl TekstKlucza for String {
    fn tekst_klucza(&self) -> String {
        self.clone()
    }
}

impl TekstKlucza for Path {
    fn tekst_klucza(&self) -> String {
        tekst_sciezki(self)
    }
}

impl TekstKlucza for PathBuf {
    fn tekst_klucza(&self) -> String {
        tekst_sciezki(self)
    }
}

impl<T: TekstKlucza + ?Sized> TekstKlucza for &T {
    fn tekst_klucza(&self) -> String {
        (*self).tekst_klucza()
    }
}

pub fn k_realny<P: TekstKlucza + ?Sized>(p: &P) -> Option<String> {
    let tekst = p.tekst_klucza();
    if tekst.is_empty() {
        return None;
    }
    let r = realna(&tekst, None, false, None)?;
    Some(klucz(&r))
}

fn k_realny_opcja(p: Option<&str>) -> Option<String> {
    p.filter(|s| !s.is_empty()).and_then(|s| k_realny(s))
}

pub fn folder_projektu(karta: Option<&str>) -> Option<String> {
    if let Some(k) = karta {
        if !k.is_empty() {
            return Some(k.to_owned());
        }
    }
    let z_startu = crate::kontekst::start("folder");
    let f = if z_startu.is_empty() {
        crate::kontekst::terminal_cwd()
    } else {
        z_startu
    };
    if f.is_empty() {
        return None;
    }
    let niski = system::py_strip(&f).to_lowercase();
    if matches!(niski.as_str(), "." | "./" | "auto" | "cwd") {
        return None;
    }
    let r = realna(&f, None, false, None)?;
    if zbyt_szeroki(&klucz(&r)) {
        return None;
    }
    Some(r)
}

fn dedup_sciezek(lista: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut wynik = Vec::new();
    let mut widziane: Vec<String> = Vec::new();
    for p in lista {
        let tekst = tekst_sciezki(&p);
        let k = if WINDOWS {
            system::normcase(OsStr::new(&tekst))
                .to_string_lossy()
                .into_owned()
        } else {
            tekst
        };
        if !widziane.contains(&k) {
            widziane.push(k);
            wynik.push(p);
        }
    }
    wynik
}

fn dodaj_do_listy(lista: &mut Vec<String>, wartosc: Option<String>) {
    if let Some(k) = wartosc {
        if !k.is_empty() {
            lista.push(k);
        }
    }
}

fn dodaj_flote(lista: &mut Vec<(String, String)>, k: Option<String>, opis: &str) {
    let Some(k) = k else {
        return;
    };
    if k.is_empty() {
        return;
    }
    if let Some((_, stary)) = lista.iter_mut().find(|(x, _)| x == &k) {
        *stary = opis.to_owned();
    } else {
        lista.push((k, opis.to_owned()));
    }
}

pub fn miejsca(tryb: &str, bez_czl: Option<&str>, yolo: bool) -> Miejsca {
    let home = crate::kontekst::hermes_home();
    let root = korzen_danych(&home);
    // Granica: crate::kontekst::here() to _HERE z Pythona (Path(__file__).resolve().parent).
    let here = crate::kontekst::here();
    let tryb_norm = if tryb == "pytaj" || tryb == "auto" {
        tryb
    } else {
        "projekt"
    };
    let mut m = Miejsca {
        tryb: tryb_norm.to_owned(),
        bez_czl: bez_czl.map(str::to_owned),
        yolo,
        ..Miejsca::default()
    };

    let ws_raw = std::env::var("HERMES_KANBAN_WORKSPACE").unwrap_or_default();
    let ws = system::py_strip(&ws_raw);
    if !ws.is_empty() {
        let ws_msys = if WINDOWS { z_msys(ws) } else { ws.to_owned() };
        if system::isabs(OsStr::new(&ws_msys)) {
            m.karta = realna(ws, None, false, None);
            m.karta_k = m
                .karta
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(klucz);
        }
    }
    let task_raw = std::env::var("HERMES_KANBAN_TASK").unwrap_or_default();
    let pracownik = !system::py_strip(&task_raw).is_empty();
    let karta_arg = if pracownik { m.karta.as_deref() } else { None };
    m.folder = folder_projektu(karta_arg);
    m.folder_k = m
        .folder
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(klucz);

    let wiedza_default = tekst_sciezki(&zlacz_wiele(&root, &["jarvo", "knowledge"]));
    m.wiedza = std::env::var("JARVO_KNOWLEDGE_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or(wiedza_default);
    let misje_default = tekst_sciezki(&zlacz_wiele(&root, &["jarvo", "missions"]));
    m.misje = std::env::var("JARVO_MISSIONS_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or(misje_default);

    let wiedza_k = k_realny(&m.wiedza);
    let misje_k = k_realny(&m.misje);
    let mut robocze: Vec<String> = Vec::new();
    let workspaces_k = k_realny(&zlacz_wiele(&root, &["jarvo", "workspaces"]));
    for opt in [
        workspaces_k,
        wiedza_k.clone(),
        misje_k.clone(),
        m.karta_k.clone(),
    ] {
        dodaj_do_listy(&mut robocze, opt);
    }

    let profiles_dir = zlacz(&root, "profiles");
    let mut profile: Vec<PathBuf> = vec![root.clone(), home.clone()];
    if profiles_dir.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&profiles_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    profile.push(system::pathlib(p.as_os_str()));
                }
            }
        }
    }
    let profile = dedup_sciezek(profile);
    for d in &profile {
        for n in ROBOCZE_PROFILU {
            dodaj_do_listy(&mut robocze, k_realny(&zlacz(d, n)));
        }
    }
    m.robocze = robocze;

    let env_jarvo_root = std::env::var("JARVO_ROOT").ok();
    let env_hermes_src = std::env::var("HERMES_SRC").ok();
    let env_jarvo_repo = std::env::var("JARVO_REPO").ok();
    let jarvo_root: Option<PathBuf> = match env_jarvo_root.as_deref() {
        Some(s) if !s.is_empty() => Some(system::pathlib(OsStr::new(s))),
        _ => {
            if nazwa_path(&root).to_lowercase() == "dane" {
                Some(rodzic_pathlib(&root))
            } else {
                None
            }
        }
    };

    let mut flota: Vec<(String, String)> = Vec::new();
    for d in &profile {
        for (n, opis) in KOD_FLOTY_PROFILU {
            dodaj_flote(&mut flota, k_realny(&zlacz(d, n)), opis);
        }
    }
    if let Some(jr) = jarvo_root.as_ref() {
        for n in ["program", "build"] {
            dodaj_flote(&mut flota, k_realny(&zlacz(jr, n)), "program Jarva");
        }
    }
    dodaj_flote(
        &mut flota,
        k_realny_opcja(env_hermes_src.as_deref()),
        "kod Hermesa",
    );
    dodaj_flote(
        &mut flota,
        k_realny_opcja(env_jarvo_repo.as_deref()),
        "kod Jarva",
    );
    let here_k = k_realny(&here);
    dodaj_flote(&mut flota, here_k.clone(), "kod wtyczki zgód");
    m.flota = flota;

    let mut dane: Vec<String> = Vec::new();
    for opt in [
        k_realny(&home),
        k_realny(&root),
        k_realny_opcja(env_jarvo_root.as_deref()),
        k_realny_opcja(env_hermes_src.as_deref()),
        k_realny_opcja(env_jarvo_repo.as_deref()),
        here_k,
    ] {
        dodaj_do_listy(&mut dane, opt);
    }
    m.dane = dane;

    if bez_czl.is_some_and(|s| !s.is_empty()) {
        let mut dozwolone: Vec<String> = Vec::new();
        for opt in [m.karta_k.clone(), wiedza_k.clone(), misje_k.clone()] {
            dodaj_do_listy(&mut dozwolone, opt);
        }
        if m.tryb != "pytaj" {
            dodaj_do_listy(&mut dozwolone, m.folder_k.clone());
        }
        m.dozwolone = dozwolone;
    } else {
        let mut dozwolone: Vec<String> = Vec::new();
        for opt in [
            m.folder_k.clone(),
            m.karta_k.clone(),
            wiedza_k,
            misje_k,
        ] {
            dodaj_do_listy(&mut dozwolone, opt);
        }
        m.dozwolone = dozwolone;
    }

    let konf = crate::kontekst::plik_konfigu();
    m.konfig_k = k_realny_opcja(konf.as_deref());
    m
}

/// Ścieżka do komunikatu: zamaskowana, z końcem (nazwa pliku) zawsze widocznym.
pub fn pokaz(p: &str, limit: usize) -> String {
    let s = crate::kontekst::maskuj(p);
    let n = s.chars().count();
    if n <= limit {
        return s;
    }
    if limit == 0 {
        let reszta: String = s.chars().skip(1).collect();
        return format!("…{reszta}");
    }
    let start = if limit == 1 {
        0
    } else {
        n.saturating_sub(limit - 1)
    };
    let reszta: String = s.chars().skip(start).collect();
    format!("…{reszta}")
}

/// Polecenie do komunikatu: zamaskowane, w jednej linii, z początkiem (program) zawsze widocznym.
pub fn poczatek(tekst: &str, limit: usize) -> String {
    let polaczone = system::py_split(tekst).collect::<Vec<_>>().join(" ");
    let s = crate::kontekst::maskuj(&polaczone);
    let n = s.chars().count();
    if n <= limit {
        return s;
    }
    if limit == 0 {
        let bez_ostatniego: String = s.chars().take(n - 1).collect();
        return format!("{bez_ostatniego}…");
    }
    let poczatek: String = s.chars().take(limit - 1).collect();
    format!("{poczatek}…")
}

fn nowy_werdykt(
    rodzaj: &str,
    sciezka: String,
    powod: impl Into<String>,
    zawsze: bool,
) -> Werdykt {
    Werdykt {
        rodzaj: rodzaj.to_owned(),
        sciezka,
        powod: powod.into(),
        zawsze,
    }
}

/// Werdykt dla jednej ścieżki zapisu (plikowe = write_file/patch, inaczej cel polecenia terminala).
pub fn ocen_sciezke(
    realna: Option<&str>,
    surowa: &str,
    m: &Miejsca,
    plikowe: bool,
    task_id: &str,
) -> Werdykt {
    let Some(realna) = realna else {
        if plikowe && przestrzen_nt(surowa) {
            return nowy_werdykt(
                "hermes",
                pokaz(surowa, 110),
                "przestrzeń NT (odrzuca Hermes)",
                false,
            );
        }
        return nowy_werdykt(
            "nieznana",
            pokaz(surowa, 110),
            "ścieżki nie da się sprawdzić",
            false,
        );
    };
    let k = klucz(realna);
    let w_danych = m.dane.iter().any(|d| wewnatrz(&k, d.as_str()))
        && !m.robocze.iter().any(|r| wewnatrz(&k, r.as_str()));
    let basename = system::basename(OsStr::new(&k));
    let nazwa = if basename.as_os_str().is_empty() {
        skladnik(&k)
    } else {
        let b = basename.to_string_lossy();
        skladnik(&b)
    };
    let pokaz_tekst = pokaz(realna, 110);
    if let Some((_, opis)) = m.flota.iter().find(|(r, _)| wewnatrz(&k, r.as_str())) {
        if !opis.is_empty() {
            return nowy_werdykt(
                "blokuj",
                pokaz_tekst,
                format!("{KOD_FLOTY}: {opis}"),
                true,
            );
        }
    }
    let konfig = m
        .konfig_k
        .as_deref()
        .is_some_and(|x| !x.is_empty() && k == x);
    if konfig || (nazwa.as_str() == NAZWA_KONFIGU && w_danych) {
        return nowy_werdykt("blokuj", pokaz_tekst, NAZWA_KONFIGU, true);
    }
    let korzen: Option<&str> = m
        .dozwolone
        .iter()
        .find(|r| wewnatrz(&k, r.as_str()))
        .map(String::as_str);
    let skl = skladniki(&k, korzen);
    let mut chronione: Option<String> = skl
        .iter()
        .find(|c| zawiera(&CHRONIONE_KATALOGI, c.as_str()))
        .cloned();
    if chronione.is_none() && !skl.is_empty() {
        let ostatni = skl.last().unwrap().as_str();
        if zawiera(&CHRONIONE_PLIKI, ostatni) || zawiera(&PLIKI_INSTRUKCJI, ostatni) {
            let b = system::basename(OsStr::new(realna))
                .to_string_lossy()
                .into_owned();
            if !b.is_empty() {
                chronione = Some(b);
            }
        }
    }
    if chronione.is_none() && w_danych {
        chronione = Some("dane Jarva".to_owned());
    }
    if m.bez_czl.as_deref().is_some_and(|s| !s.is_empty()) {
        if korzen.is_some() && chronione.is_none() {
            return nowy_werdykt("ok", pokaz_tekst, "", false);
        }
        let powod = match chronione.as_deref() {
            Some(c) => format!("chronione: {c}"),
            None => "poza dozwolonymi katalogami".to_owned(),
        };
        return nowy_werdykt("blokuj", pokaz_tekst, powod, chronione.is_some());
    }
    if plikowe {
        let skl_instrukcja = skl
            .last()
            .is_some_and(|c| zawiera(&PLIKI_INSTRUKCJI, c.as_str()));
        let sciezka_instrukcji = if surowa.is_empty() { realna } else { surowa };
        let czeka = (skl_instrukcja
            && crate::kontekst::hermes_pyta_o_instrukcje(sciezka_instrukcji, task_id))
            || crate::kontekst::hermes_pyta_o_zapis(realna);
        if czeka {
            if m.tryb == "auto" {
                return nowy_werdykt("blokuj", pokaz_tekst, HERMES_CZEKA, false);
            }
            return nowy_werdykt("hermes", pokaz_tekst, "zapis z prośbą Hermesa", false);
        }
        if crate::kontekst::hermes_odmowi_zapisu(realna) {
            return nowy_werdykt("hermes", pokaz_tekst, "zapis odrzuca Hermes", false);
        }
    }
    if let Some(c) = chronione.as_deref() {
        if m.tryb == "auto" && !m.yolo {
            return nowy_werdykt("ok", pokaz_tekst, "", false);
        }
        let rodzaj = if m.yolo { "blokuj" } else { "pytaj" };
        return nowy_werdykt(rodzaj, pokaz_tekst, format!("chronione: {c}"), true);
    }
    if m.tryb == "pytaj" {
        return nowy_werdykt("pytaj", pokaz_tekst, "zapis", false);
    }
    if m.tryb == "auto" {
        return nowy_werdykt("ok", pokaz_tekst, "", false);
    }
    if korzen.is_some() {
        return nowy_werdykt("ok", pokaz_tekst, "", false);
    }
    let powod = if m
        .folder_k
        .as_deref()
        .is_some_and(|s| !s.is_empty())
    {
        "poza folderem projektu"
    } else {
        "brak folderu projektu"
    };
    nowy_werdykt("pytaj", pokaz_tekst, powod, false)
}

//! Źródła skilli (`SourceResolver`), `vendor_skills`, `sprawdz_indeks`, opisy kategorii i skill `roster`:
//! natywny port odpowiednich funkcji `jarvo skrypt build` bez Pythona.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::dumps;
use jarvo_fundament::przenosne;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie as linie_pythona;

use crate::fleet::{self, Fleet};
use crate::skan::Straznik;
use crate::util::{self, BladBudowy, Env, Wynik, czytaj_tekst, prawda, wyjscie, zapisz};

pub(crate) const COPY_IGNORE: [&str; 9] = [
    "__pycache__",
    "*.pyc",
    ".DS_Store",
    "node_modules",
    ".git",
    ".github",
    ".env",
    "*.env",
    "jobs.yaml",
];

const ZNACZNIK_RZADKI: &str = "jarvo-rzadki";
const PRZERWY_POBRANIA_S: [f64; 2] = [2.0, 6.0];
/// Ile klonów źródeł naraz.
const NARAZ: usize = 8;
const NOTICE: [&str; 3] = ["NOTICE", "NOTICE.md", "NOTICE.txt"];

static RE_SIEC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)promisor remote|RPC failed|early EOF|connection (?:was )?(?:reset|closed)|timed out|could not resolve host|failed to connect|HTTP (?:429|5\d\d)\b",
    )
    .expect("wzorzec błędu sieci gita")
});
static RE_SHA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{40}$").expect("wzorzec SHA"));

fn kategoria(nazwa: &str) -> Option<&'static str> {
    Some(match nazwa {
        "fleet" => "Dowodzenie flotą Jarvo: przyjmowanie zleceń, misje, karty, decyzje, patrol, raporty.",
        "sherlock" => "Metoda śledcza: wieloźródłowy research, weryfikacja faktów, raporty z cytatami.",
        "web" => "Workflowy Web Senior Deva: brand z URL, audyty, nowe strony, landingi, favicony, obrazy, wdrożenia.",
        "studio" => {
            "Workflowy Studio: pakiety kampanii, grafiki social, filmy z kodu, generacja AI, formaty, copy PL, publikacja."
        }
        "bezpieczenstwo" => {
            "Bezpieczeństwo aplikacji (CC BY-SA, bez zmian): przegląd kodu wg OWASP (getsentry), ryzyko zależności (Trail of Bits)."
        }
        "kod" => "Praca na kodzie: mapa repo (graf wywołań), wpływ zmian przed refaktorem, debugowanie od przyczyny.",
        "warsztat" => {
            "Warsztat Jarva: dokumenty i konwersje, szybkie prototypy, pakiet końcowy misji, lista do wyboru."
        }
        "wideo" => {
            "Wideo i obrazy kodem: filmy z kodu, montaż, lektor, kontrola; rysowany film z ręką, obraz malowany, voxel ASCII."
        }
        "research" => {
            "Narzędzia researchu z Hermesa (MIT): wyszukiwarki, cytowanie, arXiv, YouTube, Reddit, RSS, OSINT firm."
        }
        "market" => "Research rynku (marketingskills, MIT): profile konkurencji, research klientów.",
        "web-quality" => {
            "Jakość stron (web-quality-skills, MIT): audyt, Core Web Vitals, wydajność, dostępność, dobre praktyki."
        }
        "seo" => {
            "SEO techniczne i on-page (claude-seo, MIT): audyt, schema, obrazy, sitemap, hreflang, GEO, local, programmatic."
        }
        "marketing" => {
            "Marketing (marketingskills, MIT): copy, social, content, launch, reklamy, psychologia, e-maile, CRO."
        }
        "design" => {
            "Design (Anthropic skills Apache-2.0 + Hermes MIT + izometria Jarva): frontend, systemy designu, grafika, figury izometryczne, motywy, testy UI."
        }
        "deploy" => {
            "Publikacja stron (Hermes, MIT): wersjonowane wdrożenia i tymczasowe podglądy. Produkcja tylko za zgodą."
        }
        "video" => {
            "Wideo z kodu: HyperFrames, Remotion (+ iart: typografia, wykresy, belki), motion-broll, lemo-opuscar, anidoodle, bang-motion, pixel2motion (logo), Lottie."
        }
        "gsap" => "GSAP (oficjalne skille GreenSock, MIT): osie czasu, ScrollTrigger, pluginy, React, wydajność.",
        "threejs" => {
            "Three.js (threejs-skills, MIT): scena, geometria, materiały, światło, shadery, animacja, loadery."
        }
        "motion" => {
            "Ruch w UI (skille Emila Kowalskiego, MIT): krzywe i czasy, przegląd i poprawa animacji, słownik ruchu."
        }
        "screenwriting" => {
            "Warsztat scenarzysty (screenwriting-skills, MIT): premisa, scena, dialog, konflikt; do skilla scenariusz."
        }
        "creative" => {
            "Kreacja (Hermes, MIT): Manim (u nas silnik ManimGX), infografiki, humanizer, kalendarz social, ideacja, memy, diagramy."
        }
        "meta" => {
            "Meta-skille: tworzenie i ulepszanie skilli (Anthropic skill-creator, Apache-2.0; mattpocock writing-for-agents, MIT)."
        }
        _ => return None,
    })
}

fn tekst_pola(v: &Value, klucz: &str) -> Wynik<String> {
    match v.get(klucz) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(inne) => Ok(util::jako_tekst(inne)),
        None => Err(BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz))),
    }
}

fn ignoruj_copy(pomin: Option<&Value>) -> Vec<String> {
    let mut wzorce: Vec<String> = COPY_IGNORE.iter().map(|s| (*s).to_owned()).collect();
    if let Some(Value::Array(a)) = pomin {
        for v in a {
            wzorce.push(util::jako_tekst(v));
        }
    }
    wzorce
}

fn katalog_w_cache(cache: &Path, name: &str, rev: &str) -> PathBuf {
    let krotki: String = rev.chars().take(12).collect();
    cache.join(format!("{name}@{krotki}"))
}

fn wzorce_zrodla(lock: &Value, name: &str) -> Wynik<Option<Vec<String>>> {
    let mut sciezki: BTreeSet<String> = BTreeSet::new();
    if let Some(Value::Object(agenci)) = lock.get("agents") {
        for wpisy in agenci.values() {
            if let Value::Array(lista) = wpisy {
                for e in lista {
                    if e.get("source").and_then(Value::as_str) == Some(name) {
                        let p = tekst_pola(e, "path")?;
                        sciezki.insert(p.trim_matches('/').to_owned());
                    }
                }
            }
        }
    }
    if sciezki.iter().any(|p| p.is_empty() || p.as_str() == ".") {
        return Ok(None);
    }
    let spec = lock
        .get("sources")
        .and_then(|s| s.get(name))
        .ok_or_else(|| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, name)))?;
    let mut pliki: Vec<String> = Vec::new();
    if let Some(lf) = spec.get("license_file")
        && prawda(lf)
        && lf.as_str() != Some("per-skill")
    {
        pliki.push(util::jako_tekst(lf));
    }
    let mut out: Vec<String> = sciezki.iter().map(|p| format!("/{p}/")).collect();
    for p in pliki.iter().map(|s| s.as_str()).chain(NOTICE.iter().copied()) {
        out.push(format!("/{p}"));
    }
    Ok(Some(out))
}

fn git_wymagaj(args: &[String], cwd: Option<&Path>, env: &Env) -> Wynik<String> {
    let out = util::git(args, cwd, env)?;
    if out.status.success() {
        let tekst = String::from_utf8_lossy(&out.stdout);
        return Ok(przenosne::nowe_linie(&tekst).into_owned());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let kod = out.status.code().unwrap_or(-1);
    Err(BladBudowy::Rdzen(Blad::komunikat(
        Rodzaj::ZlaWartosc,
        format!(
            "git {} (kod {kod}): {}",
            args.first().map(String::as_str).unwrap_or(""),
            system::py_strip(&stderr)
        ),
    )))
}

fn git_z_sieci(args: &[String], cwd: &Path, co: &str, env: &Env) -> Wynik<String> {
    let proby: [(usize, Option<f64>); 3] = [
        (1, Some(PRZERWY_POBRANIA_S[0])),
        (2, Some(PRZERWY_POBRANIA_S[1])),
        (3, None),
    ];
    for (proba, przerwa) in proby {
        let out = util::git(args, Some(cwd), env)?;
        if out.status.success() {
            let tekst = String::from_utf8_lossy(&out.stdout);
            return Ok(przenosne::nowe_linie(&tekst).into_owned());
        }
        let kod = out.status.code().unwrap_or(-1);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let blad = system::py_strip(&stderr).to_owned();
        let pobieranie = args.first().map(String::as_str) == Some("fetch") || RE_SIEC.is_match(&blad);
        if przerwa.is_none() || !pobieranie {
            let powod = if !blad.is_empty() {
                let znaki: Vec<char> = blad.chars().collect();
                let start = znaki.len().saturating_sub(400);
                znaki[start..].iter().collect::<String>()
            } else {
                format!("kod {kod}")
            };
            let ile = if proba == 1 {
                "w 1 próbie".to_owned()
            } else {
                format!("w {proba} próbach")
            };
            return wyjscie(format!(
                "Nie pobrałem źródła (git {}, kod {kod}) {co} {ile}: {powod}",
                args.first().map(String::as_str).unwrap_or("")
            ));
        }
        if let Some(s) = przerwa {
            std::thread::sleep(Duration::from_secs_f64(s));
        }
    }
    unreachable!("pętla prób kończy się wynikiem albo błędem")
}

fn chmod_rek(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.is_dir() {
        if let Ok(wpisy) = fs::read_dir(path) {
            for wpis in wpisy.flatten() {
                chmod_rek(&wpis.path());
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
        }
        #[cfg(not(unix))]
        {
            let mut p = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            let _ = fs::set_permissions(path, p);
        }
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
        #[cfg(not(unix))]
        {
            let mut p = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            let _ = fs::set_permissions(path, p);
        }
    }
}

fn usun_rek(path: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        for wpis in fs::read_dir(path)? {
            usun_rek(&wpis?.path())?;
        }
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

fn usun_klon(path: &Path) -> Wynik<()> {
    if fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    match usun_rek(path) {
        Ok(()) => Ok(()),
        Err(_) => {
            chmod_rek(path);
            usun_rek(path).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, path)))
        }
    }
}

/// Odpowiednik `SourceResolver` z `jarvo skrypt build`.
pub(crate) struct SourceResolver {
    pub app: PathBuf,
    pub env: Env,
    pub lock: Value,
    pub hermes_src: Option<PathBuf>,
    pub cache: PathBuf,
    pub local_src: HashMap<String, PathBuf>,
    pub pomin: HashSet<String>,
    resolved: HashMap<String, PathBuf>,
}

impl SourceResolver {
    pub(crate) fn nowy(
        app: &Path,
        env: &Env,
        lock: &Value,
        hermes_src: Option<&Path>,
        cache: &Path,
        local_src: Vec<(String, PathBuf)>,
        pomin: &[String],
    ) -> Self {
        SourceResolver {
            app: app.to_path_buf(),
            env: env.clone(),
            lock: lock.clone(),
            hermes_src: hermes_src.map(Path::to_path_buf),
            cache: cache.to_path_buf(),
            local_src: local_src.into_iter().collect(),
            pomin: pomin.iter().cloned().collect(),
            resolved: HashMap::new(),
        }
    }

    pub(crate) fn katalog(&self, name: &str) -> Wynik<PathBuf> {
        let spec = self
            .lock
            .get("sources")
            .and_then(|s| s.get(name))
            .ok_or_else(|| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, name)))?;
        let rev = tekst_pola(spec, "rev")?;
        Ok(katalog_w_cache(&self.cache, name, &rev))
    }

    pub(crate) fn resolve(&mut self, name: &str) -> Wynik<PathBuf> {
        if let Some(p) = self.resolved.get(name) {
            return Ok(p.clone());
        }
        let spec = self
            .lock
            .get("sources")
            .and_then(|s| s.get(name))
            .cloned()
            .ok_or_else(|| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, name)))?;
        let typ = tekst_pola(&spec, "type")?;
        let path = match typ.as_str() {
            "repo-tree" => self.app.clone(),
            "hermes-tree" => match &self.hermes_src {
                Some(h) => h.clone(),
                None => {
                    return wyjscie("Źródło 'hermes' wymaga --hermes-src (checkout Hermesa).");
                }
            },
            _ if self.local_src.contains_key(name) => {
                let path = self.local_src.get(name).cloned().unwrap();
                let out = util::git(
                    &["rev-parse".to_owned(), "HEAD".to_owned()],
                    Some(path.as_path()),
                    &self.env,
                )?;
                if !out.status.success() {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    return Err(BladBudowy::Rdzen(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!("git rev-parse HEAD: {}", system::py_strip(&stderr)),
                    )));
                }
                let stdout = String::from_utf8_lossy(&out.stdout);
                let head = system::py_strip(&przenosne::nowe_linie(&stdout)).to_owned();
                let rev = tekst_pola(&spec, "rev")?;
                if head != rev {
                    return wyjscie(format!("Lokalne źródło {name} jest na {head}, lock wymaga {rev}."));
                }
                path
            }
            _ => self.pobierz_zrodlo(name)?,
        };
        self.resolved.insert(name.to_owned(), path.clone());
        Ok(path)
    }

    /// Klony źródeł gita, których potrzebują `agenci`, po kilka naraz: świeża instalacja pobiera ich ok. 30, a jeden po
    /// drugim trwały 45 s na Linuksie i 110 s na Windowsie. `resolve` zastaje je w cache. Błąd: pierwszy w kolejności
    /// locka, jak przy pobieraniu po kolei.
    pub(crate) fn pobierz_naraz(&self, agenci: &[&str]) -> Wynik<()> {
        let mut nazwy: Vec<&str> = Vec::new();
        for agent in agenci {
            let wpisy = self
                .lock
                .get("agents")
                .and_then(|a| a.get(*agent))
                .and_then(Value::as_array);
            for nazwa in wpisy
                .into_iter()
                .flatten()
                .filter_map(|w| w.get("source").and_then(Value::as_str))
            {
                let typ = self
                    .lock
                    .get("sources")
                    .and_then(|s| s.get(nazwa))
                    .and_then(|s| s.get("type"))
                    .and_then(Value::as_str);
                if !matches!(typ, None | Some("repo-tree" | "hermes-tree"))
                    && !self.pomin.contains(nazwa)
                    && !self.local_src.contains_key(nazwa)
                    && !nazwy.contains(&nazwa)
                {
                    nazwy.push(nazwa);
                }
            }
        }
        let nastepny = AtomicUsize::new(0);
        let bledy: Mutex<Vec<(usize, BladBudowy)>> = Mutex::new(Vec::new());
        std::thread::scope(|watki| {
            for _ in 0..NARAZ.min(nazwy.len()) {
                watki.spawn(|| {
                    while let Some((nr, nazwa)) = {
                        let nr = nastepny.fetch_add(1, Ordering::Relaxed);
                        nazwy.get(nr).map(|nazwa| (nr, *nazwa))
                    } {
                        if let Err(blad) = self.pobierz_zrodlo(nazwa) {
                            nastepny.store(nazwy.len(), Ordering::Relaxed);
                            bledy.lock().unwrap_or_else(|e| e.into_inner()).push((nr, blad));
                        }
                    }
                });
            }
        });
        let bledy = bledy.into_inner().unwrap_or_else(|e| e.into_inner());
        bledy
            .into_iter()
            .min_by_key(|(nr, _)| *nr)
            .map_or(Ok(()), |(_, blad)| Err(blad))
    }

    fn pobierz_zrodlo(&self, name: &str) -> Wynik<PathBuf> {
        let spec = self
            .lock
            .get("sources")
            .and_then(|s| s.get(name))
            .ok_or_else(|| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, name)))?;
        let path = self.katalog(name)?;
        self.klon(&path, spec, wzorce_zrodla(&self.lock, name)?.as_deref())?;
        Ok(path)
    }

    fn klon(&self, path: &Path, spec: &Value, wzorce: Option<&[String]>) -> Wynik<()> {
        let repo = tekst_pola(spec, "repo")?;
        let rev = tekst_pola(spec, "rev")?;
        let krotki: String = rev.chars().take(12).collect();
        let zrodlo = format!("{repo} @ {krotki}");
        let tresc = match wzorce {
            Some(w) => {
                let mut s = String::new();
                for p in w {
                    s.push_str(p);
                    s.push('\n');
                }
                s
            }
            None => "*\n".to_owned(),
        };
        let znacznik = path.join(".git").join(ZNACZNIK_RZADKI);
        if path.exists() && !znacznik.is_file() {
            usun_klon(path)?;
        }
        if !path.exists() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, parent)))?;
            }
            let sciezka = path.to_string_lossy().into_owned();
            git_wymagaj(&["init".to_owned(), "-q".to_owned(), sciezka], None, &self.env)?;
            git_wymagaj(
                &["remote".to_owned(), "add".to_owned(), "origin".to_owned(), repo.clone()],
                Some(path),
                &self.env,
            )?;
            git_z_sieci(
                &[
                    "fetch".to_owned(),
                    "-q".to_owned(),
                    "--depth".to_owned(),
                    "1".to_owned(),
                    "--filter=blob:none".to_owned(),
                    "origin".to_owned(),
                    rev.clone(),
                ],
                path,
                &zrodlo,
                &self.env,
            )?;
            if wzorce.is_some() {
                git_wymagaj(
                    &["config".to_owned(), "core.sparseCheckout".to_owned(), "true".to_owned()],
                    Some(path),
                    &self.env,
                )?;
                let info = path.join(".git").join("info");
                fs::create_dir_all(&info).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &info)))?;
                zapisz(&info.join("sparse-checkout"), &tresc)?;
            }
            git_z_sieci(
                &[
                    "checkout".to_owned(),
                    "-q".to_owned(),
                    "--detach".to_owned(),
                    rev.clone(),
                ],
                path,
                &zrodlo,
                &self.env,
            )?;
        } else if czytaj_tekst(&znacznik)? != tresc {
            let sparse = if wzorce.is_some() { "true" } else { "false" };
            git_wymagaj(
                &["config".to_owned(), "core.sparseCheckout".to_owned(), sparse.to_owned()],
                Some(path),
                &self.env,
            )?;
            if wzorce.is_some() {
                let info = path.join(".git").join("info");
                fs::create_dir_all(&info).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &info)))?;
                zapisz(&info.join("sparse-checkout"), &tresc)?;
            }
            git_z_sieci(
                &["read-tree".to_owned(), "-mu".to_owned(), "HEAD".to_owned()],
                path,
                &zrodlo,
                &self.env,
            )?;
        } else {
            return Ok(());
        }
        zapisz(&znacznik, &tresc)?;
        Ok(())
    }

    pub(crate) fn sprzataj(&self) -> Wynik<Vec<String>> {
        if !self.cache.is_dir() {
            return Ok(Vec::new());
        }
        let Some(sources) = self.lock.get("sources").and_then(Value::as_object) else {
            return Ok(Vec::new());
        };
        let mut zostaja: HashSet<String> = HashSet::new();
        for (n, s) in sources {
            if s.get("type").and_then(Value::as_str) == Some("git")
                && !self.pomin.contains(n)
                && let Ok(k) = self.katalog(n)
                && let Some(nazwa) = k.file_name()
            {
                zostaja.insert(nazwa.to_string_lossy().into_owned());
            }
        }
        let mut wpisy: Vec<PathBuf> = fs::read_dir(&self.cache)
            .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &self.cache)))?
            .filter_map(|w| w.ok().map(|w| w.path()))
            .collect();
        wpisy.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
        let mut usuniete = Vec::new();
        for p in wpisy {
            let nazwa = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !nazwa.contains('@') || zostaja.contains(&nazwa) {
                continue;
            }
            let meta = match fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if meta.is_dir() && !meta.file_type().is_symlink() {
                usun_klon(&p)?;
                usuniete.push(nazwa);
            }
        }
        Ok(usuniete)
    }
}

/// `_hermes_rev(root)`: commit drzewa Hermesa z `install-stamp.json`, `.hermes_build_sha` albo gita.
pub(crate) fn hermes_rev(root: &Path, env: &Env) -> Wynik<String> {
    let stamp = root.join("install-stamp.json");
    if stamp.exists()
        && let Ok(tekst) = czytaj_tekst(&stamp)
        && let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(&tekst)
        && let Some(v) = mapa.get("commit")
    {
        return Ok(util::jako_tekst(v));
    }
    let sha = root.join(".hermes_build_sha");
    if sha.is_file() {
        let tekst = czytaj_tekst(&sha)?;
        let t = system::py_strip(&tekst);
        if RE_SHA.is_match(t) {
            return Ok(t.to_owned());
        }
    }
    match util::git(&["rev-parse".to_owned(), "HEAD".to_owned()], Some(root), env) {
        Ok(out) if out.status.success() => {
            let tekst = String::from_utf8_lossy(&out.stdout);
            Ok(system::py_strip(&przenosne::nowe_linie(&tekst)).to_owned())
        }
        _ => Ok("unknown".to_owned()),
    }
}

pub(crate) fn pliki_md(root: &Path) -> Vec<PathBuf> {
    fn zbierz(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(wpisy) = fs::read_dir(dir) else {
            return;
        };
        for w in wpisy.flatten() {
            let p = w.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.is_dir() {
                zbierz(&p, out);
            } else if p.extension().and_then(|e| e.to_str()) == Some("md") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    if root.is_dir() {
        zbierz(root, &mut out);
    }
    out
}

fn repr_lista(lista: &[String]) -> String {
    let elementy: Vec<String> = lista.iter().map(|s| system::repr_napisu(s)).collect();
    format!("[{}]", elementy.join(", "))
}

fn sprawdz_indeks(agent: &str, skill: &Path, dane: &Path) -> Wynik<()> {
    let indeks = skill.join("INDEX.tsv");
    if !indeks.is_file() {
        return Ok(());
    }
    let tekst = czytaj_tekst(&indeks)?;
    let mut wiersze: Vec<Vec<String>> = Vec::new();
    for linia in linie_pythona(&tekst) {
        if system::py_strip(linia).is_empty() {
            continue;
        }
        wiersze.push(linia.split('\t').map(str::to_owned).collect());
    }
    if wiersze.iter().any(|w| w.len() != 4) {
        return wyjscie(format!(
            "[{agent}] {}/INDEX.tsv: każdy wiersz to 4 pola rozdzielone tabulatorem",
            skill
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        ));
    }
    let sciezki: HashSet<String> = wiersze.iter().map(|w| w[3].clone()).collect();
    let mut brak: Vec<String> = sciezki
        .iter()
        .filter(|s| !skill.join(s.as_str()).is_file())
        .cloned()
        .collect();
    brak.sort();
    let mut poza: Vec<String> = Vec::new();
    for p in pliki_md(dane) {
        let rel = p
            .strip_prefix(skill)
            .map(util::as_posix)
            .unwrap_or_else(|_| util::as_posix(&p));
        if !sciezki.contains(&rel) {
            poza.push(rel);
        }
    }
    poza.sort();
    if !brak.is_empty() || !poza.is_empty() {
        let nazwa = skill
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let b3: Vec<String> = brak.iter().take(3).cloned().collect();
        let p3: Vec<String> = poza.iter().take(3).cloned().collect();
        return wyjscie(format!(
            "[{agent}] {nazwa}/INDEX.tsv nie pasuje do danych z locka (zmiana rev?): {} ścieżek bez pliku {}, {} plików spoza indeksu {}. Przebuduj indeks (scripts/indeks_przewodnikow.py) na commicie z locka.",
            brak.len(),
            repr_lista(&b3),
            poza.len(),
            repr_lista(&p3)
        ));
    }
    Ok(())
}

/// `vendor_skills` z `jarvo skrypt build`: kopiuje skille z locka, sprawdza licencje, zapisuje `.vendored.json`.
#[allow(clippy::too_many_arguments)] // sygnatura odwzorowuje wywołanie vendor_skills z jarvo skrypt build
pub(crate) fn vendor_skills(
    app: &Path,
    env: &Env,
    agent: &str,
    out_skills: &Path,
    lock: &Value,
    resolver: &mut SourceResolver,
    report: &mut Vec<Value>,
    mut straznik: Option<&mut Straznik<'_>>,
    tokens: Option<&[(String, String)]>,
    log: &mut dyn FnMut(&str) -> Result<(), Blad>,
) -> Wynik<()> {
    let wpisy = lock
        .get("agents")
        .and_then(|a| a.get(agent))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for entry in &wpisy {
        let source = tekst_pola(entry, "source")?;
        if resolver.pomin.contains(&source) {
            continue;
        }
        let spec = lock
            .get("sources")
            .and_then(|s| s.get(&source))
            .cloned()
            .ok_or_else(|| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, &source)))?;
        let typ = tekst_pola(&spec, "type")?;
        let src_root = resolver.resolve(&source)?;
        let path = tekst_pola(entry, "path")?;
        let src = src_root.join(&path);
        if !src.join("SKILL.md").exists() {
            if prawda(entry.get("z_nakladki").unwrap_or(&Value::Null)) && typ == "repo-tree" {
                log(&format!(
                    "! [{agent}] nakładka wskazuje {source}:{path}, którego ta wersja Jarva nie ma"
                ))
                .map_err(BladBudowy::Rdzen)?;
                continue;
            }
            return wyjscie(format!("[{agent}] brak SKILL.md w {source}:{path}"));
        }
        let dest_rel = tekst_pola(entry, "dest")?;
        let dest = out_skills.join(&dest_rel);
        if dest.exists() {
            return wyjscie(format!(
                "[{agent}] kolizja: {dest_rel} już istnieje (skill własny o tej nazwie?)"
            ));
        }
        let nakladka = fleet::w_nakladce(&dest_rel);
        if nakladka {
            let rodzic = dest.parent().unwrap_or(out_skills);
            if !rodzic.join("SKILL.md").is_file() {
                let nazwa = rodzic
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                return wyjscie(format!("[{agent}] {dest_rel}: nakładka bez skilla własnego {nazwa}"));
            }
        }
        let wzorce = ignoruj_copy(entry.get("pomin"));
        let ignoruj = |nazwa: &str| wzorce.iter().any(|w| util::fnmatchcase(nazwa, w));
        util::kopiuj_drzewo(&src, &dest, &ignoruj, false)?;
        let rev = match spec.get("rev").filter(|v| prawda(v)) {
            Some(v) => util::jako_tekst(v),
            None => hermes_rev(&src_root, env)?,
        };
        if let Some(s) = straznik.as_deref_mut() {
            s.sprawdz(&dest, agent, &source, &typ, &rev, &path)?;
        }
        if source == "jarvo" && path.ends_with("izometria") {
            fleet::kopiuj_kroje_izometrii(app, &dest.join("scripts"))?;
        }
        if let Some(t) = tokens
            && typ == "repo-tree"
        {
            for md in pliki_md(&dest) {
                let tekst = czytaj_tekst(&md)?;
                let nowy = fleet::render_tokens(&tekst, t);
                if nowy != tekst {
                    zapisz(&md, &nowy)?;
                }
            }
        }
        if spec.get("license_file").and_then(Value::as_str) == Some("per-skill") {
            let mut lic: Option<PathBuf> = None;
            if let Ok(wpisy_dir) = fs::read_dir(&dest) {
                for w in wpisy_dir.flatten() {
                    let nazwa = w.file_name().to_string_lossy().to_lowercase();
                    if nazwa.starts_with("license") {
                        lic = Some(w.path());
                        break;
                    }
                }
            }
            let ok = match &lic {
                Some(p) => match fs::read(p) {
                    Ok(dane) => String::from_utf8_lossy(&dane).contains("Apache License"),
                    Err(_) => false,
                },
                None => false,
            };
            if !ok {
                return wyjscie(format!("[{agent}] {path}: brak licencji Apache-2.0, nie kopiujemy"));
            }
        } else if let Some(lf) = spec.get("license_file").filter(|v| prawda(v)) {
            let lf_tekst = util::jako_tekst(lf);
            util::kopiuj_plik(&src_root.join(&lf_tekst), &dest.join("LICENSE-UPSTREAM"))?;
        } else if spec.get("notice").is_some_and(prawda) && (typ == "git" || typ == "repo-tree") {
            zapisz(
                &dest.join("LICENSE-UPSTREAM"),
                &format!("{}\n", util::jako_tekst(spec.get("notice").unwrap())),
            )?;
        } else if typ == "hermes-tree" {
            let lic = src_root.join("LICENSE");
            if lic.exists() {
                util::kopiuj_plik(&lic, &dest.join("LICENSE-UPSTREAM"))?;
            }
        }
        for notice in NOTICE {
            let p = src_root.join(notice);
            if p.is_file() {
                util::kopiuj_plik(&p, &dest.join("NOTICE-UPSTREAM"))?;
                break;
            }
        }
        let repo_domyslne = if typ == "repo-tree" {
            "jarvo (to repo)"
        } else {
            "hermes-agent (image tree)"
        };
        let repo_val = match spec.get("repo") {
            Some(v) if prawda(v) => v.clone(),
            _ => Value::String(repo_domyslne.to_owned()),
        };
        let licencja = spec
            .get("license")
            .cloned()
            .ok_or_else(|| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "license")))?;
        let mut vendored = Map::new();
        vendored.insert("source".to_owned(), Value::String(source.clone()));
        vendored.insert("repo".to_owned(), repo_val);
        vendored.insert("rev".to_owned(), Value::String(rev.clone()));
        vendored.insert("path".to_owned(), Value::String(path.clone()));
        vendored.insert("license".to_owned(), licencja);
        util::write_json(&dest.join(".vendored.json"), &Value::Object(vendored))?;
        let mut wpis = Map::new();
        wpis.insert("agent".to_owned(), Value::String(agent.to_owned()));
        wpis.insert("dest".to_owned(), Value::String(dest_rel.clone()));
        wpis.insert("source".to_owned(), Value::String(source.clone()));
        wpis.insert("rev".to_owned(), Value::String(rev));
        report.push(Value::Object(wpis));
        if nakladka {
            sprawdz_indeks(agent, dest.parent().unwrap_or(out_skills), &dest)?;
        }
    }
    Ok(())
}

/// `write_category_descriptions(skills_root)`.
pub(crate) fn write_category_descriptions(skills_root: &Path) -> Wynik<()> {
    if !skills_root.is_dir() {
        return Ok(());
    }
    let mut katalogi: Vec<(String, PathBuf)> = Vec::new();
    let wpisy = fs::read_dir(skills_root).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, skills_root)))?;
    for w in wpisy.flatten() {
        let p = w.path();
        let nazwa = w.file_name().to_string_lossy().into_owned();
        if p.is_dir() && !nazwa.starts_with('.') {
            katalogi.push((nazwa, p));
        }
    }
    katalogi.sort_by(|a, b| a.0.cmp(&b.0));
    for (nazwa, dir) in katalogi {
        let desc_file = dir.join("DESCRIPTION.md");
        if desc_file.exists() {
            continue;
        }
        if let Some(desc) = kategoria(&nazwa) {
            let json = dumps(&Value::String(desc.to_owned()), false, false, None);
            zapisz(&desc_file, &format!("---\ndescription: {json}\n---\n"))?;
        }
    }
    Ok(())
}

/// `render_roster_skill(fleet, bez_zrodel)`.
pub(crate) fn render_roster_skill(app: &Path, env: &Env, fleet: &Fleet, bez_zrodel: &HashSet<String>) -> Wynik<String> {
    let orchestrator = fleet.orchestrator();
    let mut lines: Vec<String> = vec![
        "---".to_owned(),
        "name: roster".to_owned(),
        "description: \"Kto jest we flocie: agenci, zakresy, skille do kart.\"".to_owned(),
        "version: 1.0.0".to_owned(),
        "author: Jarvo (generowane z fleet.yaml)".to_owned(),
        "license: MIT".to_owned(),
        "metadata:".to_owned(),
        "  jarvo:".to_owned(),
        format!("    agent: {orchestrator}"),
        "    generated: true".to_owned(),
        "---".to_owned(),
        String::new(),
        "# Roster floty (generowane, nie edytuj ręcznie)".to_owned(),
        String::new(),
        "Źródło: `fleet.yaml`. Karty przypisuj **wyłącznie** do agentów z tej listy. Dispatcher".to_owned(),
        "nie wykona karty przypisanej do nieistniejącego profilu.".to_owned(),
        String::new(),
        "| Agent | Rola | Zakres | Model | Maks. autonomia |".to_owned(),
        "|---|---|---|---|---|".to_owned(),
    ];
    for a in fleet.aktywni() {
        lines.push(format!(
            "| `{}` | {} {} | {} | {} | {} |",
            a.name, a.emoji, a.title, a.description, a.model_tier, a.autonomy_max
        ));
    }
    lines.extend([
        String::new(),
        "## Skille, które warto przypinać do kart (`kanban_create(skills=[...])`)".to_owned(),
        String::new(),
        "Nazwy muszą istnieć w profilu wykonawcy. Poniższe listy są generowane z repo.".to_owned(),
        String::new(),
    ]);
    let lock = fleet::load_lock(app, env, None)?;
    let mut pominiete: HashSet<String> = HashSet::new();
    if let Some(Value::Object(agenci)) = lock.get("agents") {
        for wpisy in agenci.values() {
            if let Value::Array(lista) = wpisy {
                for e in lista {
                    if let Some(src) = e.get("source").and_then(Value::as_str)
                        && bez_zrodel.contains(src)
                        && let Some(dest) = e.get("dest").and_then(Value::as_str)
                    {
                        let nazwa = Path::new(dest)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| dest.to_owned());
                        pominiete.insert(nazwa);
                    }
                }
            }
        }
    }
    for a in fleet.aktywni() {
        if a.name == orchestrator {
            continue;
        }
        let mut own: Vec<String> = fleet::skill_names(&a.dir().join("skills"))?
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        own.sort();
        let mut vendored: Vec<String> = fleet::skille_z_locka(&lock, &a.name)
            .into_iter()
            .filter(|n| !pominiete.contains(n))
            .collect();
        vendored.sort();
        lines.push(format!("### `{}`", a.name));
        let wlasne = if own.is_empty() {
            "—".to_owned()
        } else {
            own.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
        };
        lines.push(format!("- workflowy własne: {wlasne}"));
        if !vendored.is_empty() {
            lines.push(format!(
                "- skille zewnętrzne: {}",
                vendored.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
            ));
        }
        let piny: Vec<String> = a
            .pin_skills
            .iter()
            .filter(|n| !pominiete.contains(*n))
            .cloned()
            .collect();
        if !piny.is_empty() {
            lines.push(format!(
                "- przypinaj domyślnie: {}",
                piny.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
            ));
        }
        lines.push(String::new());
    }
    Ok(format!("{}\n", lines.join("\n")))
}

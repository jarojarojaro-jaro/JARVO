//! Strona jarvo.pl (`site/`): dokument, zasoby, polecenia instalacji, przekierowania `.htaccess` i wysyłka na serwer.
//! Same skrypty `install.sh` i `install.ps1` sprawdza `tests/bootstrap`.

use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const STRONA: &str = "https://jarvo.pl/";
const PUBLICZNE_REPO: &str = "https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/";
const CURL: &str = "curl -fsSL https://jarvo.pl/install.sh | bash";
const IRM: &str = "irm https://jarvo.pl/install.ps1 | iex";
const SYSTEMY: [(&str, &str, &str); 3] = [
    ("macos", "macOS", CURL),
    ("linux", "Linux", CURL),
    ("windows", "Windows", IRM),
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_owned()
}

fn czytaj(nazwa: &str) -> String {
    fs::read_to_string(repo().join("site").join(nazwa)).unwrap()
}

struct Element<'a> {
    nazwa: &'a str,
    atrybuty: BTreeMap<&'a str, &'a str>,
    srodek: &'a str,
}

impl<'a> Element<'a> {
    fn atrybut(&self, nazwa: &str) -> Option<&'a str> {
        self.atrybuty.get(nazwa).copied()
    }
}

/// Elementy w kolejności dokumentu; każdy otwarty znacznik musi mieć swoje zamknięcie.
fn elementy(html: &str) -> Vec<Element<'_>> {
    let znacznik = Regex::new(r#"(?s)<!--.*?-->|<(/?)([A-Za-z][A-Za-z0-9]*)((?:[^>"']|"[^"]*"|'[^']*')*)>"#).unwrap();
    let atrybut = Regex::new(r#"([^\s=/"']+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"']+)))?"#).unwrap();
    let mut wynik = Vec::new();
    let mut otwarte: Vec<(usize, usize)> = Vec::new();
    for z in znacznik.captures_iter(html) {
        let (Some(nazwa), Some(reszta)) = (z.get(2), z.get(3)) else {
            continue;
        };
        let (nazwa, calosc) = (nazwa.as_str(), z.get(0).unwrap());
        if z[1].is_empty() {
            let atrybuty = atrybut
                .captures_iter(reszta.as_str())
                .map(|a| {
                    let wartosc = [2, 3, 4].into_iter().find_map(|i| a.get(i));
                    (a.get(1).unwrap().as_str(), wartosc.map_or("", |w| w.as_str()))
                })
                .collect();
            if !matches!(nazwa, "meta" | "link" | "img" | "br" | "source") && !calosc.as_str().ends_with("/>") {
                otwarte.push((wynik.len(), calosc.end()));
            }
            wynik.push(Element {
                nazwa,
                atrybuty,
                srodek: "",
            });
        } else {
            let (i, od) = otwarte.pop().expect("zamknięcie bez otwarcia");
            assert_eq!(wynik[i].nazwa, nazwa, "pozycja {}", calosc.start());
            wynik[i].srodek = &html[od..calosc.start()];
        }
    }
    assert!(otwarte.is_empty(), "niezamknięty znacznik");
    wynik
}

fn znak(r: &mut &str, z: char) -> bool {
    let tekst = r.trim_start();
    let reszta = tekst.strip_prefix(z);
    *r = reszta.unwrap_or(tekst);
    reszta.is_some()
}

/// Obiekty, listy i napisy bez znaków ucieczki: tyle używają stałe instalacji w app.js.
fn literal(r: &mut &str) -> Value {
    if znak(r, '{') {
        let mut obiekt = Map::new();
        while !znak(r, '}') {
            let (klucz, reszta) = r.split_once(':').unwrap();
            *r = reszta;
            obiekt.insert(klucz.trim().to_owned(), literal(r));
            znak(r, ',');
        }
        obiekt.into()
    } else if znak(r, '[') {
        let mut lista = Vec::new();
        while !znak(r, ']') {
            lista.push(literal(r));
            znak(r, ',');
        }
        lista.into()
    } else {
        let cudzyslow = if znak(r, '`') { '`' } else { '"' };
        assert!(cudzyslow == '`' || znak(r, '"'), "to nie jest napis");
        let (tekst, reszta) = r.split_once(cudzyslow).unwrap();
        *r = reszta;
        tekst.into()
    }
}

fn stala(js: &str, nazwa: &str) -> Value {
    let (_, mut r) = js.split_once(&format!("const {nazwa} = ")).unwrap();
    literal(&mut r)
}

struct Instalacja {
    system: String,
    polecenia: Vec<String>,
    kroki: Vec<String>,
}

/// Polecenia i kroki z okna „Start building”.
fn instalacja_z_okna() -> Vec<Instalacja> {
    let js = czytaj("app.js");
    let baza = stala(&js, "BASE");
    let napis = |v: &Value| v.as_str().unwrap().replace("${BASE}", baza.as_str().unwrap());
    let systemy = stala(&js, "OS");
    let systemy = systemy.as_object().unwrap().iter();
    systemy
        .map(|(system, o)| Instalacja {
            system: system.clone(),
            polecenia: o["tabs"].as_object().unwrap().values().map(napis).collect(),
            kroki: o["steps"].as_array().unwrap().iter().map(napis).collect(),
        })
        .collect()
}

/// Wszystko, co przeglądarka pobiera razem ze stroną: z dokumentu, stylu, skryptu i manifestu.
fn zasoby(html: &[Element]) -> Vec<String> {
    let mut wynik: Vec<String> = html
        .iter()
        .filter_map(|e| match e.nazwa {
            "link" if e.atrybut("rel") == Some("canonical") => None,
            "link" => e.atrybut("href"),
            _ => e.atrybut("src"),
        })
        .map(str::to_owned)
        .collect();
    let (css, js) = (czytaj("style.css"), czytaj("app.js"));
    for (tekst, wzor) in [
        (&css, r#"url\(\s*["']?([^"')]+)"#),
        (&js, r#"["'`](assets/[^"'`]+)["'`]"#),
        (&js, r#"(?:\b(?:fetch|import)\(|\.src\s*=)\s*["'`]([^"'`]+)"#),
    ] {
        let wzor = Regex::new(wzor).unwrap();
        wynik.extend(wzor.captures_iter(tekst).map(|z| z[1].to_owned()));
    }
    let manifest: Value = serde_json::from_str(&czytaj("site.webmanifest")).unwrap();
    let ikony = manifest["icons"].as_array().unwrap().iter();
    wynik.extend(ikony.map(|i| i["src"].as_str().unwrap().to_owned()));
    wynik
}

fn naglowki(htaccess: &str) -> BTreeMap<&str, &str> {
    let wzor = Regex::new(r#"(?m)^\s*Header always set (\S+) "([^"]*)"$"#).unwrap();
    wzor.captures_iter(htaccess)
        .map(|z| (z.get(1).unwrap().as_str(), z.get(2).unwrap().as_str()))
        .collect()
}

/// Adres i flagi reguły `mod_rewrite`, która obsłuży żądanie `https://jarvo.pl/<sciezka>`.
fn przekierowanie(htaccess: &str, sciezka: &str) -> Option<(String, String)> {
    let (_, blok) = htaccess.split_once("<IfModule mod_rewrite.c>").unwrap();
    let (blok, _) = blok.split_once("</IfModule>").unwrap();
    let (mut wlaczone, mut warunki) = (false, true);
    for wiersz in blok.lines() {
        match wiersz.split_whitespace().collect::<Vec<_>>()[..] {
            ["RewriteEngine", stan] => wlaczone = stan == "On",
            ["RewriteCond", zmienna, wzor, ..] => {
                let wartosc = match zmienna {
                    "%{HTTPS}" => "on",
                    "%{HTTP_HOST}" => "jarvo.pl",
                    _ => panic!("nieznany warunek: {wiersz}"),
                };
                warunki &= match wzor.strip_prefix("!=") {
                    Some(inna) => wartosc != inna,
                    None => Regex::new(wzor).unwrap().is_match(wartosc),
                };
            }
            ["RewriteRule", wzor, cel, flagi] => {
                let wzor = Regex::new(wzor).unwrap();
                if wlaczone
                    && warunki
                    && let Some(grupy) = wzor.captures(sciezka)
                {
                    let mut adres = String::new();
                    grupy.expand(cel, &mut adres);
                    return Some((adres, flagi.to_owned()));
                }
                warunki = true;
            }
            _ => {}
        }
    }
    None
}

/// Plik w repo, który dostanie osoba pobierająca instalator z podanego adresu.
fn plik_instalatora(htaccess: &str, adres: &str) -> PathBuf {
    let cel = match adres.strip_prefix(STRONA) {
        Some(sciezka) => przekierowanie(htaccess, sciezka).expect(adres).0,
        None => adres.to_owned(),
    };
    repo().join(cel.strip_prefix(PUBLICZNE_REPO).expect(adres))
}

#[test]
fn kazdy_zasob_strony_istnieje_a_kotwice_maja_cel() {
    let html = czytaj("index.html");
    let html = elementy(&html);
    let zasoby = zasoby(&html);
    assert!(zasoby.len() > 20, "{zasoby:?}");
    for adres in zasoby {
        let plik = adres.split('?').next().unwrap();
        assert!(repo().join("site").join(plik).is_file(), "{adres}");
    }
    let id: BTreeSet<&str> = html.iter().filter_map(|e| e.atrybut("id")).collect();
    let linki = html.iter().filter(|e| e.nazwa == "a");
    for adres in linki.filter_map(|e| e.atrybut("href")) {
        match adres.strip_prefix('#') {
            Some(cel) => assert!(id.contains(cel), "{adres}"),
            None => assert!(adres.contains("://"), "{adres}"),
        }
    }
}

/// Stary style.css z pamięci przeglądarki psuł nową stronę, dlatego adres zmienia się razem z treścią.
#[test]
fn styl_i_skrypt_maja_w_adresie_sume_tresci() {
    let html = czytaj("index.html");
    let html = elementy(&html);
    let style = html.iter().filter(|e| e.atrybut("rel") == Some("stylesheet"));
    let style: Vec<_> = style.filter_map(|e| e.atrybut("href")).collect();
    let skrypty = html.iter().filter(|e| e.nazwa == "script");
    let skrypty: Vec<_> = skrypty.filter_map(|e| e.atrybut("src")).collect();
    for (plik, adresy) in [("style.css", style), ("app.js", skrypty)] {
        let tresc = fs::read(repo().join("site").join(plik)).unwrap();
        let suma = format!("{:x}", Sha256::digest(tresc));
        assert_eq!(adresy, [format!("{plik}?v={}", &suma[..8])]);
    }
}

#[test]
fn strona_nie_laduje_nic_z_zewnatrz_i_miesci_sie_w_csp() {
    let html = czytaj("index.html");
    let html = elementy(&html);
    let obcy = Regex::new(r"(?i)^(?:[a-z][a-z0-9+.-]*:)?//").unwrap();
    for adres in zasoby(&html) {
        assert!(!obcy.is_match(&adres), "{adres}");
    }
    let css = czytaj("style.css");
    let reguly = Regex::new(r"(?s)/\*.*?\*/|@([a-zA-Z-]+)").unwrap();
    let reguly = reguly.captures_iter(&css).filter_map(|z| z.get(1));
    assert!(!reguly.map(|r| r.as_str()).any(|r| r.eq_ignore_ascii_case("import")));
    for e in &html {
        assert_ne!(e.nazwa, "style");
        for nazwa in e.atrybuty.keys() {
            assert!(*nazwa != "style" && !nazwa.starts_with("on"), "{}: {nazwa}", e.nazwa);
        }
        if e.nazwa == "script" && e.atrybut("src").is_none() {
            assert_eq!(e.atrybut("type"), Some("application/ld+json"));
        }
    }
    let htaccess = czytaj(".htaccess");
    let csp = naglowki(&htaccess)["Content-Security-Policy"];
    let csp: BTreeMap<_, _> = csp.split(';').filter_map(|d| d.trim().split_once(' ')).collect();
    for zrodlo in ["default-src", "script-src", "style-src", "font-src", "connect-src"] {
        assert_eq!(csp[zrodlo], "'self'", "{zrodlo}");
    }
    assert_eq!(csp["frame-ancestors"], "'none'");
}

#[test]
fn okno_ma_polecenie_i_cztery_kroki_dla_trzech_systemow() {
    let okno = instalacja_z_okna();
    assert_eq!(okno.len(), SYSTEMY.len());
    for (o, (system, _, polecenie)) in okno.iter().zip(SYSTEMY) {
        assert_eq!(o.system, system);
        assert_eq!(o.polecenia, [polecenie], "{system}");
        assert_eq!(o.kroki.len(), 4, "{system}");
        // Instalacja natywna: bez kroków z Dockerem i integracją WSL.
        for krok in &o.kroki {
            for obcy in ["Docker Desktop", "WSL integration"] {
                assert!(!krok.contains(obcy), "{krok}");
            }
        }
    }
    let html = czytaj("index.html");
    let przyciski: Vec<_> = elementy(&html)
        .iter()
        .filter(|e| e.atrybut("role") == Some("radio"))
        .map(|e| (e.atrybut("data-os").unwrap(), e.srodek.rsplit('>').next().unwrap()))
        .collect();
    assert_eq!(przyciski, SYSTEMY.map(|(system, napis, _)| (system, napis)));
}

#[test]
fn bez_js_te_same_polecenia_i_kroki_co_w_oknie() {
    let html = czytaj("index.html");
    let bez_js: Vec<_> = elementy(&html)
        .iter()
        .filter(|e| e.nazwa == "noscript")
        .flat_map(|e| elementy(e.srodek))
        .collect();
    assert!(
        bez_js
            .iter()
            .any(|e| e.nazwa == "a" && e.atrybut("href") == Some("#bez-js"))
    );
    let sekcja = bez_js.iter().find(|e| e.atrybut("id") == Some("bez-js")).unwrap();
    let bloki = elementy(sekcja.srodek);
    let bloki: Vec<_> = bloki.iter().filter(|e| e.nazwa == "div").collect();
    let okno = instalacja_z_okna();
    assert_eq!(bloki.len(), okno.len());
    for ((blok, o), (system, napis, _)) in bloki.iter().zip(&okno).zip(SYSTEMY) {
        let blok = elementy(blok.srodek);
        let srodki = |nazwa: &str| {
            let wybrane = blok.iter().filter(move |e| e.nazwa == nazwa);
            wybrane.map(|e| e.srodek).collect::<Vec<_>>()
        };
        assert_eq!(srodki("h3"), [napis]);
        assert_eq!(o.system, system);
        let polecenia: Vec<_> = o.polecenia.iter().map(|p| format!("<code>{p}</code>")).collect();
        assert_eq!(srodki("p"), polecenia, "{system}");
        assert_eq!(srodki("li"), o.kroki, "{system}");
    }
}

#[test]
fn domena_i_dokumentacja_prowadza_do_instalatorow_z_publicznego_repo() {
    let htaccess = czytaj(".htaccess");
    for plik in ["install.sh", "install.ps1"] {
        let (adres, flagi) = przekierowanie(&htaccess, plik).unwrap();
        assert_eq!(adres, format!("{PUBLICZNE_REPO}jarvo/bootstrap/{plik}"));
        assert_eq!(flagi, "[R=302,L]");
    }
    for inny in [
        "",
        "index.html",
        "install.exe",
        "install.sh.bak",
        "xinstall.sh",
        "installXsh",
        "zażółć/install.sh",
    ] {
        assert_eq!(przekierowanie(&htaccess, inny), None, "{inny}");
    }
    let wzor = r"curl -fsSL (https://\S+) \| (?:[A-Z_]+=\S+ )*bash|irm (https://\S+) \| iex";
    let wzor = Regex::new(wzor).unwrap();
    for dokument in ["README.md", "docs/INSTALER.md"] {
        let tekst = fs::read_to_string(repo().join(dokument)).unwrap();
        let mut polecenia = BTreeSet::new();
        for z in wzor.captures_iter(&tekst) {
            let adres = z.get(1).or(z.get(2)).unwrap().as_str();
            assert!(plik_instalatora(&htaccess, adres).is_file(), "{dokument}: {adres}");
            polecenia.insert(z.get(0).unwrap().as_str().to_owned());
        }
        for krotkie in [CURL, IRM] {
            let pelne = krotkie.replace(STRONA, &format!("{PUBLICZNE_REPO}jarvo/bootstrap/"));
            assert!(polecenia.contains(krotkie), "{dokument}: {krotkie}");
            assert!(polecenia.contains(&pelne), "{dokument}: {pelne}");
        }
    }
}

#[test]
fn seo_dostepnosc_i_naglowki_bezpieczenstwa() {
    let htaccess = czytaj(".htaccess");
    let naglowki = naglowki(&htaccess);
    assert!(naglowki["Strict-Transport-Security"].starts_with("max-age="));
    assert_eq!(naglowki["X-Content-Type-Options"], "nosniff");

    let html = czytaj("index.html");
    let html = elementy(&html);
    let kanoniczne = html.iter().filter(|e| e.atrybut("rel") == Some("canonical"));
    let kanoniczne: Vec<_> = kanoniczne.filter_map(|e| e.atrybut("href")).collect();
    assert_eq!(kanoniczne, [STRONA]);
    let mapa = czytaj("sitemap.xml");
    let mapa = elementy(&mapa);
    assert!(mapa.iter().any(|e| e.nazwa == "loc" && e.srodek == STRONA));
    let robots = czytaj("robots.txt");
    let adres_mapy = robots.lines().find_map(|w| w.strip_prefix("Sitemap: ")).unwrap();
    assert_eq!(adres_mapy.strip_prefix(STRONA), Some("sitemap.xml"));

    let dane = html.iter().find(|e| e.atrybut("type") == Some("application/ld+json"));
    let dane: Value = serde_json::from_str(dane.unwrap().srodek).unwrap();
    let graf = dane["@graph"].as_array().unwrap();
    for typ in ["Organization", "WebSite", "SoftwareApplication"] {
        assert!(graf.iter().any(|d| d["@type"] == typ), "{typ}");
    }
    let opis = html.iter().find(|e| e.atrybut("name") == Some("description")).unwrap();
    let dlugosc = opis.atrybut("content").unwrap().chars().count();
    assert!((50..=160).contains(&dlugosc), "{dlugosc}");

    let naglowek: Vec<_> = html.iter().filter(|e| e.nazwa == "h1").collect();
    assert_eq!(naglowek.len(), 1);
    let napis = elementy(naglowek[0].srodek);
    assert_eq!(napis[0].atrybut("alt"), Some("FROM IDEA TO REALITY."));
    for obraz in html.iter().filter(|e| e.nazwa == "img") {
        let adres = obraz.atrybut("src").unwrap();
        assert!(obraz.atrybut("alt").is_some(), "{adres}");
        for wymiar in ["width", "height"] {
            let wartosc = obraz.atrybut(wymiar).expect(adres);
            assert!(wartosc.parse::<u32>().is_ok_and(|w| w > 0), "{adres}: {wymiar}");
        }
    }
}

#[test]
fn obraz_udostepniania_ma_wymiary_z_meta() {
    let html = czytaj("index.html");
    let html = elementy(&html);
    let meta: BTreeMap<_, _> = html
        .iter()
        .filter(|e| e.nazwa == "meta")
        .filter_map(|e| Some((e.atrybut("property").or(e.atrybut("name"))?, e.atrybut("content")?)))
        .collect();
    assert_eq!(meta["og:image"], meta["twitter:image"]);
    let plik = meta["og:image"].strip_prefix(STRONA).unwrap();
    assert_eq!(plik, "assets/og.png");
    let png = fs::read(repo().join("site").join(plik)).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let wymiar = |od: usize| u32::from_be_bytes(png[od..od + 4].try_into().unwrap());
    assert_eq!((wymiar(16), wymiar(20)), (1200, 630));
    assert_eq!((meta["og:image:width"], meta["og:image:height"]), ("1200", "630"));
}

/// Prawdziwe skrypty z funkcjami `curl` i `uname` podstawionymi przez `BASH_ENV`: nic nie wychodzi do sieci.
#[cfg(unix)]
mod na_atrapach {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use std::process::{Command, Output, Stdio};

    const SHA: &str = "fb7e3ffa0e77b125f7f24457f8316026bbb3a07b";

    const POBIERANIE: &str = r#"
curl() {
  printf '%s\t' "$@" >> "$DZIENNIK"; echo >> "$DZIENNIK"
  [ "$*" = "-fsSL $ADRES" ] || return 22
  cat "$PLIK"
}
uname() { if [ "${1:-}" = -m ]; then echo "$MASZYNA"; else echo "$SYSTEM"; fi; }
"#;

    const WYSYLANIE: &str = r#"
curl() {
  printf '%s\t' "$@" >> "$DZIENNIK"; echo >> "$DZIENNIK"
  case "${!#}" in *"$ODMOWA") return 22 ;; esac
}
"#;

    fn bash(t: &Katalog, atrapy: &str) -> Command {
        let plik = t.sciezka().join("atrapy.sh");
        fs::write(&plik, atrapy).unwrap();
        fs::write(t.sciezka().join("dziennik"), "").unwrap();
        let mut cmd = Command::new("bash");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("JARVO_") {
                cmd.env_remove(k);
            }
        }
        cmd.current_dir(t.sciezka())
            .stdin(Stdio::null())
            .env("HOME", t.sciezka())
            .env("BASH_ENV", plik)
            .env("DZIENNIK", t.sciezka().join("dziennik"));
        cmd
    }

    fn wywolania(t: &Katalog) -> Vec<Vec<String>> {
        let dziennik = fs::read_to_string(t.sciezka().join("dziennik")).unwrap();
        let wiersze = dziennik.lines();
        wiersze
            .map(|w| w.split_terminator('\t').map(str::to_owned).collect())
            .collect()
    }

    #[test]
    fn polecenie_ze_strony_uruchamia_bootstrap_dla_systemu() {
        let htaccess = czytaj(".htaccess");
        let okno = instalacja_z_okna();
        let adres = format!("{STRONA}install.sh");
        for (system, uname, maszyna, platforma) in [
            ("macos", "Darwin", "arm64", "macos-arm64"),
            ("linux", "Linux", "x86_64", "linux-x64"),
            ("linux", "Linux", "aarch64", "linux-arm64"),
        ] {
            let t = Katalog::nowy();
            let root = t.sciezka().join("zażółć gęślą jaźń");
            let o = okno.iter().find(|o| o.system == system).unwrap();
            let r = bash(&t, POBIERANIE)
                .arg("-c")
                .arg(&o.polecenia[0])
                .env("ADRES", &adres)
                .env("PLIK", plik_instalatora(&htaccess, &adres))
                .env("SYSTEM", uname)
                .env("MASZYNA", maszyna)
                .env("JARVO_ROOT", &root)
                .env("JARVO_REF", SHA)
                .env("JARVO_DRY_RUN", "1")
                .output()
                .unwrap();
            let plan = String::from_utf8_lossy(&r.stdout);
            assert!(r.status.success(), "{plan}\n{}", String::from_utf8_lossy(&r.stderr));
            let cel = format!("platforma {platforma}, katalog {}", root.display());
            assert!(plan.contains(&cel), "{plan}");
            let start = format!("/app/{}/jarvo/start.py instaluj", &SHA[..12]);
            assert!(plan.contains(&start), "{plan}");
            assert_eq!(wywolania(&t), [["-fsSL", adres.as_str()]]);
            assert!(!root.exists());
        }
    }

    /// Kopiuje drzewo i zwraca nazwy plików względem jego początku.
    fn kopiuj(zrodlo: &Path, cel: &Path, przed: &str) -> Vec<String> {
        fs::create_dir_all(cel).unwrap();
        let mut pliki = Vec::new();
        for wpis in fs::read_dir(zrodlo).unwrap() {
            let wpis = wpis.unwrap();
            let nazwa = wpis.file_name().into_string().unwrap();
            let (sciezka, do_celu) = (format!("{przed}{nazwa}"), cel.join(&nazwa));
            if wpis.file_type().unwrap().is_dir() {
                pliki.extend(kopiuj(&wpis.path(), &do_celu, &format!("{sciezka}/")));
            } else {
                fs::copy(wpis.path(), do_celu).unwrap();
                pliki.push(sciezka);
            }
        }
        pliki
    }

    /// Katalog próby ze skryptem wysyłki i stroną oraz nazwy plików strony.
    fn strona_do_wyslania() -> (Katalog, Vec<String>) {
        let t = Katalog::nowy();
        fs::create_dir(t.sciezka().join("scripts")).unwrap();
        let skrypt = "scripts/deploy-site.sh";
        fs::copy(repo().join(skrypt), t.sciezka().join(skrypt)).unwrap();
        let site = t.sciezka().join("site");
        let mut pliki = kopiuj(&repo().join("site"), &site, "");
        let polski = "assets/zażółć gęślą jaźń.svg";
        fs::write(site.join(polski), "<svg/>").unwrap();
        pliki.push(polski.to_owned());
        (t, pliki)
    }

    fn wyslij(t: &Katalog, wejscie: &str, env: &[(&str, &str)]) -> (Output, Vec<Vec<String>>) {
        let odpowiedzi = t.sciezka().join("wejscie");
        fs::write(&odpowiedzi, wejscie).unwrap();
        let wynik = bash(t, WYSYLANIE)
            .arg("scripts/deploy-site.sh")
            .stdin(fs::File::open(odpowiedzi).unwrap())
            .env("ODMOWA", "/nic-takiego")
            .env("JARVO_FTP_HOST", "ftp.example.test")
            .env("JARVO_FTP_USER", "żółw@example.test")
            .env("JARVO_FTP_DIR", "/jarvo/")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        (wynik, wywolania(t))
    }

    const HASLO: &str = "hasło próby";

    #[test]
    fn wysylka_obejmuje_cala_strone_z_index_html_na_koncu() {
        let (t, pliki) = strona_do_wyslania();
        let (wynik, wywolania) = wyslij(&t, "", &[("JARVO_FTP_PASS", HASLO)]);
        let ekran = String::from_utf8_lossy(&wynik.stdout);
        let bledy = String::from_utf8_lossy(&wynik.stderr);
        assert!(wynik.status.success(), "{ekran}\n{bledy}");
        assert!(!ekran.contains(HASLO) && !bledy.contains(HASLO));

        let logowanie = format!("żółw@example.test:{HASLO}");
        let mut wyslane = Vec::new();
        for w in &wywolania {
            let [flagi @ .., zrodlo, adres] = w.as_slice() else {
                panic!("{w:?}");
            };
            assert_eq!(flagi[..4], ["-sS", "--fail", "--ssl-reqd", "--ftp-create-dirs"]);
            assert_eq!(flagi[4..], ["--user", logowanie.as_str(), "-T"]);
            let plik = adres.strip_prefix("ftp://ftp.example.test/jarvo/").unwrap();
            assert_eq!(Path::new(zrodlo), t.sciezka().join("site").join(plik));
            wyslane.push(plik);
        }
        assert_eq!(wyslane.last(), Some(&"index.html"));
        let html = czytaj("index.html");
        for adres in zasoby(&elementy(&html)) {
            assert!(wyslane.contains(&adres.split('?').next().unwrap()), "{adres}");
        }
        // Bez narzędzi, README i instalatorów, które podaje przekierowanie w .htaccess.
        let mut oczekiwane: Vec<&str> = pliki
            .iter()
            .map(String::as_str)
            .filter(|p| p.starts_with("assets/"))
            .collect();
        oczekiwane.extend([".htaccess", "robots.txt", "sitemap.xml", "llms.txt"]);
        oczekiwane.extend(["site.webmanifest", "favicon.ico"]);
        oczekiwane.extend(["index.html", "style.css", "app.js"]);
        oczekiwane.sort_unstable();
        wyslane.sort_unstable();
        assert_eq!(wyslane, oczekiwane);
    }

    #[test]
    fn blad_wysylki_zatrzymuje_przed_index_html() {
        let (t, _) = strona_do_wyslania();
        let (wynik, wywolania) = wyslij(&t, "", &[("JARVO_FTP_PASS", HASLO), ("ODMOWA", "/style.css")]);
        assert_eq!(wynik.status.code(), Some(22));
        assert!(!String::from_utf8_lossy(&wynik.stdout).contains("Gotowe"));
        let adresy: Vec<_> = wywolania.iter().map(|w| w.last().unwrap().as_str()).collect();
        assert_eq!(adresy.last(), Some(&"ftp://ftp.example.test/jarvo/style.css"));
        assert!(!adresy.contains(&"ftp://ftp.example.test/jarvo/index.html"));
    }

    #[test]
    fn haslo_z_wejscia_a_bez_hasla_nic_nie_wysyla() {
        let (t, _) = strona_do_wyslania();
        let (wynik, wywolania) = wyslij(&t, "", &[]);
        assert_eq!(wynik.status.code(), Some(1));
        assert!(wywolania.is_empty());

        let (wynik, wywolania) = wyslij(&t, &format!("{HASLO}\n"), &[("JARVO_FTP_PLAIN", "1")]);
        assert!(wynik.status.success(), "{}", String::from_utf8_lossy(&wynik.stderr));
        assert!(!wywolania.is_empty());
        let logowanie = format!("żółw@example.test:{HASLO}");
        for w in &wywolania {
            // JARVO_FTP_PLAIN: serwer bez FTPS, więc bez wymuszonego TLS.
            assert!(w.iter().all(|f| f != "--ssl-reqd"), "{w:?}");
            assert!(w.contains(&logowanie), "{w:?}");
        }
    }
}

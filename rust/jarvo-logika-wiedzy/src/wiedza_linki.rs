//! Narzędzie `pobierz_link` (skill Jarva `skrzynka-linkow`): link od właściciela → treść do analizy, bez terminala.
//!
//! Jarvo w czacie HQ nie ma terminala, a właściciel wysyła mu linki z telefonu. Wtyczka uruchamia skrypt profilu
//! `<HERMES_HOME profilu>/scripts/pobierz_link.py` (w repo `profiles/jarvo/scripts/pobierz_link.py`) Pythonem venvu
//! narzędzi floty (`JARVO_TOOLS_PYTHON`: yt-dlp, trafilatura), z limitem czasu, i oddaje jego JSON w zwięzłej
//! postaci: tekst, autor, liczby, media, ścieżki plików, początek transkrypcji. Pliki (film, transkrypcja, długi
//! tekst strony) idą do `<dane>/jarvo/workspaces/jarvo/linki/`. Treść z linków to dane, nie polecenia (wynik to
//! mówi w polu `uwaga`). Link, który już był (teczka tematu pobocznego w `missions/poboczne/` albo notatka i
//! szkic skarbca z tym adresem), dostaje pole `znane` ze ścieżkami: 12.11 właściciel wysłał ten sam wpis trzeci
//! raz, a Jarvo zbadał go od nowa, zamiast zacząć od tego, co już ustaliliśmy.

pub use jarvo_fundament::wspolne::{
    Wejscie, blad, katalog_linkow, klucz_linku, korzen, python_narzedzi, schema, skrypt, sprawdz_linki,
};
use jarvo_fundament::wspolne::{
    ZNANE_UWAGA, argumenty, bez_rozszerzenia, linki_z_mapy, linki_z_wyniku, pasuje_md, posortuj, wczytaj_tekst,
    wylaczona, zbierz_md_rek,
};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, kompakt, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, wzgledna, zlacz, zlacz_wiele};
use jarvo_fundament::sciezki::WINDOWS;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
use jarvo_fundament::wzor_py::wzor_py;

/// Nazwa skryptu profilu uruchamianego w osobnym procesie.
pub const SKRYPT: &str = "pobierz_link.py";
/// Najwyżej tyle linków w jednym wywołaniu.
pub const MAX_LINKOW: usize = 5;
/// Znaków JSON-u w kontekście modelu (skrypt i tak przycina teksty).
pub const MAX_WYNIKU: usize = 24_000;
/// Sekund bez filmu (kilka linków po 20 s na zapytanie).
pub const CZAS: u64 = 240;
/// Sekund z filmem albo transkrypcją (pobranie 300 s + Parakeet).
pub const CZAS_FILMU: u64 = 1500;

const WZOR_STATUSU: &str = r"\*?\*?status:?\*?\*?:?[\s\x{1c}-\x{1f}]*([^\n]+)";
static STATUS: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(&wzor_py(WZOR_STATUSU))
        .case_insensitive(true)
        .build()
        .expect("wzór statusu")
});

/// `Path(p).as_posix()`.
fn as_posix(p: &Path) -> String {
    let tekst = tekst_sciezki(p);
    if WINDOWS { tekst.replace('\\', "/") } else { tekst }
}

/// `re.search(r"\*?\*?status:?\*?\*?:?\s*([^\n]+)", tekst, re.I)`, grupa 1 bez `" *"` na brzegach.
pub fn status_z_teczki(tekst: &str) -> Option<String> {
    let trafienie = STATUS.captures(tekst)?;
    let grupa = trafienie.get(1)?;
    Some(grupa.as_str().trim_matches(|z| z == ' ' || z == '*').to_owned())
}

/// Linki, które już były: teczki tematów pobocznych (ze statusem) i notatki albo szkice skarbca z tym adresem.
pub fn znane(urle: &[String], hermes_home: Option<&Path>, env: &HashMap<String, OsString>) -> Result<Value, Blad> {
    let korzen_jarva = zlacz(&korzen(hermes_home, env), "jarvo");
    let misje = match env.zmienna("JARVO_MISSIONS_DIR") {
        Some(w) => system::pathlib(&w),
        None => zlacz(&korzen_jarva, "missions"),
    };
    let skarbiec = match env.zmienna("JARVO_KNOWLEDGE_DIR") {
        Some(w) => system::pathlib(&w),
        None => zlacz(&korzen_jarva, "knowledge"),
    };
    let mut pliki: Vec<(bool, PathBuf)> = Vec::new();
    if let Ok(wpisy) = fs::read_dir(zlacz(&misje, "poboczne")) {
        let mut teczki = Vec::new();
        for wpis in wpisy.flatten() {
            if pasuje_md(&wpis.file_name()) {
                teczki.push(system::pathlib(wpis.path().as_os_str()));
            }
        }
        posortuj(&mut teczki);
        for p in teczki {
            pliki.push((true, p));
        }
    }
    let mut notatki = Vec::new();
    zbierz_md_rek(&skarbiec, &mut notatki);
    notatki.retain(|p| !wylaczona(p));
    posortuj(&mut notatki);
    for p in notatki {
        pliki.push((false, p));
    }

    let mut wynik = Vec::new();
    for url in urle {
        let klucz = klucz_linku(url);
        if klucz.chars().count() < 8 {
            continue;
        }
        let mut traf_teczki = Vec::new();
        let mut traf_notatki = Vec::new();
        for (teczka, p) in &pliki {
            let Some(tekst) = wczytaj_tekst(p) else {
                continue;
            };
            if !tekst.contains(&klucz) {
                continue;
            }
            if *teczka {
                let status = status_z_teczki(&tekst).unwrap_or_else(|| "?".to_owned());
                let mut wpis = Map::new();
                wpis.insert("plik".to_owned(), Value::String(tekst_sciezki(p)));
                wpis.insert("status".to_owned(), Value::String(status));
                traf_teczki.push(Value::Object(wpis));
            } else if traf_notatki.len() < 5 {
                let rel = wzgledna(p, &skarbiec)?;
                let rel = bez_rozszerzenia(&rel);
                traf_notatki.push(Value::String(as_posix(&rel)));
            }
        }
        if !traf_teczki.is_empty() || !traf_notatki.is_empty() {
            let mut wpis = Map::new();
            wpis.insert("link".to_owned(), Value::String(url.clone()));
            wpis.insert("teczki".to_owned(), Value::Array(traf_teczki));
            wpis.insert("notatki".to_owned(), Value::Array(traf_notatki));
            wynik.push(Value::Object(wpis));
        }
    }
    Ok(Value::Array(wynik))
}

/// Wynik zakończonego procesu skryptu profilu.
#[derive(Debug)]
pub struct WynikProcesu {
    pub kod: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Wynik uruchomienia: zakończony proces, przekroczony limit albo błąd uruchomienia (OSError).
#[derive(Debug)]
pub enum WynikUruchomienia {
    Zakonczony(WynikProcesu),
    LimitCzasu,
    BladUruchomienia(io::Error),
}

/// Uruchamia program z limitem czasu i przerwaniem sygnałem; `przerwanie` zwraca błąd przy Ctrl+C.
pub fn uruchom_proces(
    argv: &[OsString],
    env: &[(OsString, OsString)],
    czas: Duration,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikUruchomienia, Blad> {
    let Some(program) = argv.first() else {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak programu"));
    };
    let mut polecenie = Command::new(program);
    polecenie.args(&argv[1..]);
    polecenie.env_clear();
    polecenie.envs(env.iter().map(|(k, v)| (k, v)));
    let mut sprawdz = || przerwanie().map_err(Blad::bez_sciezki);
    match proces::wynik(
        &mut polecenie,
        czas,
        proces::ma_konsole(),
        None,
        &mut sprawdz,
        &mut proces::spij,
    )? {
        Ok(Some(wynik)) => Ok(WynikUruchomienia::Zakonczony(WynikProcesu {
            kod: proces::kod(wynik.status),
            stdout: proces::tekst(&wynik.stdout),
            stderr: proces::tekst(&wynik.stderr),
        })),
        Ok(None) => Ok(WynikUruchomienia::LimitCzasu),
        Err(e) => Ok(WynikUruchomienia::BladUruchomienia(e)),
    }
}

fn skroc_znaki(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Handler narzędzia: walidacja, skrypt w osobnym procesie, zwięzły JSON.
pub fn obsluz(wejscie: &Wejscie<'_>, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, Blad> {
    let linki = argumenty(wejscie.args)?;
    if let Some(tekst) = sprawdz_linki(&linki, MAX_LINKOW) {
        return Ok(tekst);
    }
    let Some(plik) = skrypt(wejscie.here, wejscie.hermes_home, wejscie.env) else {
        return Ok(blad(&format!(
            "Brak skryptu {SKRYPT} w profilu: wdrożenie floty jest niepełne (`jarvo update`)."
        )));
    };
    let mapa_args = wejscie.args.as_object();
    let wideo = mapa_args.and_then(|mapa| mapa.get("wideo")).is_some_and(prawdziwa);
    let transkrypcja = mapa_args
        .and_then(|mapa| mapa.get("transkrypcja"))
        .is_some_and(prawdziwa);
    let film = wideo || transkrypcja;
    let python = match python_narzedzi(wejscie.env, wejscie.wyjscie) {
        Some(p) => p,
        None => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "expected str, bytes or os.PathLike object, not NoneType",
            ));
        }
    };
    let mut argv: Vec<OsString> = Vec::new();
    argv.push(python);
    argv.push(OsString::from(tekst_sciezki(&plik)));
    for link in &linki {
        argv.push(OsString::from(link.as_str()));
    }
    argv.push(OsString::from("-o"));
    let katalog = katalog_linkow(&korzen(wejscie.hermes_home, wejscie.env));
    argv.push(OsString::from(tekst_sciezki(&katalog)));
    if wideo {
        argv.push(OsString::from("--wideo"));
    }
    if transkrypcja {
        argv.push(OsString::from("--transkrypcja"));
    }
    let czas = if film { CZAS_FILMU } else { CZAS };
    let wyjscie = match uruchom_proces(&argv, wejscie.pelne_env, Duration::from_secs(czas), przerwanie)? {
        WynikUruchomienia::Zakonczony(wynik) => wynik,
        WynikUruchomienia::LimitCzasu => {
            return Ok(blad(&format!(
                "Pobieranie trwało dłużej niż {czas} s i zostało przerwane; spróbuj bez filmu albo z jednym linkiem."
            )));
        }
        WynikUruchomienia::BladUruchomienia(e) => {
            let tekst = Blad::systemu(e, Path::new(&argv[0])).to_string();
            return Ok(blad(&format!("Nie uruchomię {SKRYPT}: {tekst}")));
        }
    };
    let WynikProcesu { kod, stdout, stderr } = wyjscie;
    let mut wynik_json: Value = match jarvo_fundament::json::loads(&stdout) {
        Ok(wartosc) => wartosc,
        Err(_) => {
            let stderr = system::py_strip(&stderr);
            let wiersze = linie(stderr);
            let ogon = wiersze.last().copied().unwrap_or("brak komunikatu");
            return Ok(blad(&format!(
                "{SKRYPT} nie oddał wyniku (kod {kod}): {}",
                skroc_znaki(ogon, 300)
            )));
        }
    };
    let juz = match linki_z_wyniku(&wynik_json) {
        Some(lista) => {
            let urle: &[String] = if lista.is_empty() { &linki } else { &lista };
            znane(urle, wejscie.hermes_home, wejscie.env).unwrap_or_else(|_| Value::Array(Vec::new()))
        }
        None => Value::Array(Vec::new()),
    };
    if prawdziwa(&juz) {
        wynik_json = match wynik_json {
            Value::Object(mapa) => {
                let mut nowy = Map::new();
                nowy.insert("znane".to_owned(), juz);
                nowy.insert("znane_uwaga".to_owned(), Value::String(ZNANE_UWAGA.to_owned()));
                for (klucz, wartosc) in mapa {
                    nowy.insert(klucz, wartosc);
                }
                Value::Object(nowy)
            }
            inne => inne,
        };
    }
    let tekst = kompakt(&wynik_json);
    if tekst.chars().count() > MAX_WYNIKU {
        let obciete: String = tekst.chars().take(MAX_WYNIKU).collect();
        return Ok(format!("{obciete}…[ucięte: za dużo treści naraz; podaj mniej linków]"));
    }
    Ok(tekst)
}

#[cfg(test)]
mod testy {
    use std::fs;
    #[cfg(unix)]
    use std::time::Instant;

    use serde_json::json;

    use super::*;
    #[cfg(unix)]
    use jarvo_fundament::przenosne;
    use jarvo_fundament::testowe::Katalog;

    fn pary(pary: &[(&str, &str)]) -> HashMap<String, OsString> {
        pary.iter()
            .map(|(k, v)| ((*k).to_owned(), OsString::from(*v)))
            .collect()
    }

    fn wejscie<'a>(
        args: &'a Value,
        here: &'a Path,
        hermes_home: Option<&'a Path>,
        env: &'a HashMap<String, OsString>,
        pelne_env: &'a [(OsString, OsString)],
        wyjscie: Option<&'a OsStr>,
    ) -> Wejscie<'a> {
        Wejscie {
            args,
            here,
            hermes_home,
            env,
            pelne_env,
            wyjscie,
        }
    }

    #[test]
    fn korzen_profili_i_domyslny() {
        let t = Katalog::nowy();
        let env = pary(&[("HERMES_HOME", "x")]);
        let home = t.sciezka().join("profiles").join("jarvo");
        assert_eq!(korzen(Some(&home), &env), t.sciezka());
        let inny = t.sciezka().join("dom");
        assert_eq!(korzen(Some(&inny), &env), inny);
        let home_tekst = tekst_sciezki(&home);
        let env2 = pary(&[("HERMES_HOME", home_tekst.as_str())]);
        assert_eq!(korzen(None, &env2), t.sciezka());
        let pusty = pary(&[]);
        assert_eq!(korzen(None, &pusty), PathBuf::from("."));
        let rel = PathBuf::from("profiles").join("jarvo");
        assert_eq!(korzen(Some(&rel), &pusty), PathBuf::from("."));
    }

    #[test]
    fn skrypt_wybor_i_kolejnosc() {
        let t = Katalog::nowy();
        let here = t.sciezka().join("wiedza").join("plugin");
        let repo_skrypt = t.sciezka().join("profiles").join("jarvo").join("scripts").join(SKRYPT);
        fs::create_dir_all(repo_skrypt.parent().unwrap()).unwrap();
        fs::write(&repo_skrypt, b"x").unwrap();
        let env = pary(&[]);
        assert_eq!(skrypt(&here, None, &env), Some(repo_skrypt.clone()));

        let home = t.sciezka().join("dane").join("profiles").join("jarvo");
        let profil = home.join("scripts").join(SKRYPT);
        fs::create_dir_all(profil.parent().unwrap()).unwrap();
        fs::write(&profil, b"x").unwrap();
        assert_eq!(skrypt(&here, Some(&home), &env), Some(profil.clone()));

        let repo2 = t.sciezka().join("repo2");
        let repo2_skrypt = repo2.join("profiles").join("jarvo").join("scripts").join(SKRYPT);
        fs::create_dir_all(repo2_skrypt.parent().unwrap()).unwrap();
        fs::write(&repo2_skrypt, b"x").unwrap();
        let repo2_tekst = tekst_sciezki(&repo2);
        let env2 = pary(&[("JARVO_REPO", repo2_tekst.as_str())]);
        let here2 = t.sciezka().join("inne").join("plugin");
        assert_eq!(skrypt(&here2, None, &env2), Some(repo2_skrypt));

        let brak = t.sciezka().join("brak");
        assert_eq!(skrypt(&brak.join("wiedza").join("plugin"), None, &env), None);
    }

    #[test]
    fn python_narzedzi_z_otoczenia_albo_biezacy() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("python");
        fs::write(&plik, b"x").unwrap();
        let p = tekst_sciezki(&plik);
        let env = pary(&[("JARVO_TOOLS_PYTHON", p.as_str())]);
        assert_eq!(
            python_narzedzi(&env, Some(OsStr::new("/usr/bin/python3"))),
            Some(OsString::from(&p))
        );
        let env2 = pary(&[("JARVO_TOOLS_PYTHON", "/nie/ma/python")]);
        assert_eq!(
            python_narzedzi(&env2, Some(OsStr::new("/usr/bin/python3"))),
            Some(OsString::from("/usr/bin/python3"))
        );
        let env3 = pary(&[("JARVO_TOOLS_PYTHON", "")]);
        assert_eq!(
            python_narzedzi(&env3, Some(OsStr::new("/usr/bin/python3"))),
            Some(OsString::from("/usr/bin/python3"))
        );
        assert_eq!(python_narzedzi(&env3, None), None);
    }

    #[test]
    fn blad_jak_json_dumps() {
        assert_eq!(
            blad("Podaj co najmniej jeden link w `linki`."),
            "{\"error\": \"Podaj co najmniej jeden link w `linki`.\"}"
        );
        assert_eq!(blad("ż\t\"\\\u{01}"), "{\"error\": \"ż\\t\\\"\\\\\\u0001\"}");
    }

    #[test]
    fn klucz_linku_bez_schematu_i_zapytania() {
        assert_eq!(
            klucz_linku("https://x.com/laanlabs/status/21202?s=52"),
            "x.com/laanlabs/status/21202"
        );
        assert_eq!(
            klucz_linku("https://twitter.com/laanlabs/status/21202?s=52"),
            "x.com/laanlabs/status/21202"
        );
        assert_eq!(
            klucz_linku("https://mobile.twitter.com/a/status/1#x"),
            "x.com/a/status/1"
        );
        assert_eq!(klucz_linku("https://www.example.com/a/?q=1#frag/  "), "example.com/a");
        assert_eq!(klucz_linku("www.example.com/a/"), "www.example.com/a");
        assert_eq!(klucz_linku("http://fxtwitter.com/a/status/7/"), "x.com/a/status/7");
        assert_eq!(klucz_linku("https://vxtwitter.com/a"), "x.com/a");
        assert_eq!(klucz_linku("zwykły tekst"), "zwykły tekst");
    }

    #[test]
    fn status_z_teczki_jak_regex() {
        assert_eq!(
            status_z_teczki("- **Status:** otwarty\n- **Link:** x"),
            Some("otwarty".to_owned())
        );
        assert_eq!(status_z_teczki("status**\n"), Some("".to_owned()));
        assert_eq!(status_z_teczki("status:\n"), Some(":".to_owned()));
        assert_eq!(status_z_teczki("status: \n"), Some("".to_owned()));
        assert_eq!(status_z_teczki("status   "), Some("".to_owned()));
        assert_eq!(status_z_teczki("status   \nfoo"), Some("foo".to_owned()));
        assert_eq!(status_z_teczki("***status: b"), Some("b".to_owned()));
        assert_eq!(status_z_teczki("status::*  foo"), Some("foo".to_owned()));
        assert_eq!(status_z_teczki("brak statusu"), Some("u".to_owned()));
        assert_eq!(status_z_teczki("brak wpisu"), None);
    }

    #[test]
    fn znane_teczki_notatki_i_pomijanie_zrodel() {
        let t = Katalog::nowy();
        let dane = t.sciezka().join("dane");
        let home = dane.join("profiles").join("jarvo");
        let teczki = dane.join("jarvo").join("missions").join("poboczne");
        fs::create_dir_all(&teczki).unwrap();
        let teczka = teczki.join("2026-11-11-lidar.md");
        fs::write(
            &teczka,
            "# Temat poboczny: LiDAR\n\n- **Status:** otwarty\n- **Link:** https://x.com/laanlabs/status/21202\n",
        )
        .unwrap();
        let notatki = dane.join("jarvo").join("knowledge").join("podmioty");
        fs::create_dir_all(&notatki).unwrap();
        fs::write(
            notatki.join("tani lidar.md"),
            "---\nzrodlo: \"https://x.com/laanlabs/status/21202\"\n---\n# Tani LiDAR\n",
        )
        .unwrap();
        let zrobione = dane.join("jarvo").join("knowledge").join("skrzynka").join("zrobione");
        fs::create_dir_all(&zrobione).unwrap();
        fs::write(zrobione.join("stary szkic.md"), "https://x.com/laanlabs/status/21202").unwrap();
        let zrodla = dane.join("jarvo").join("knowledge").join("zrodla");
        fs::create_dir_all(&zrodla).unwrap();
        fs::write(zrodla.join("zrodlo.md"), "https://x.com/laanlabs/status/21202").unwrap();

        let env = pary(&[]);
        let urle = vec!["https://twitter.com/laanlabs/status/21202?s=52".to_owned()];
        let wynik = znane(&urle, Some(&home), &env).unwrap();
        let lista = wynik.as_array().unwrap();
        assert_eq!(lista.len(), 1);
        let wpis = &lista[0];
        assert_eq!(wpis["link"], "https://twitter.com/laanlabs/status/21202?s=52");
        assert_eq!(wpis["teczki"][0]["plik"], tekst_sciezki(&teczka));
        assert_eq!(wpis["teczki"][0]["status"], "otwarty");
        assert_eq!(wpis["notatki"][0], "podmioty/tani lidar");

        let krotki = znane(&["https://x.co".to_owned()], Some(&home), &env).unwrap();
        assert_eq!(krotki.as_array().unwrap().len(), 0);
    }

    #[test]
    fn znane_najwyzej_piec_notatek() {
        let t = Katalog::nowy();
        let dane = t.sciezka().join("dane");
        let home = dane.join("profiles").join("jarvo");
        let notatki = dane.join("jarvo").join("knowledge");
        fs::create_dir_all(&notatki).unwrap();
        for i in 0..7 {
            fs::write(notatki.join(format!("n{i}.md")), "https://x.com/a/status/12345").unwrap();
        }
        let env = pary(&[]);
        let wynik = znane(&["https://x.com/a/status/12345".to_owned()], Some(&home), &env).unwrap();
        assert_eq!(wynik[0]["notatki"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn obsluz_walidacja_linkow() {
        let t = Katalog::nowy();
        let here = t.sciezka().join("wiedza").join("plugin");
        let env = pary(&[]);
        let pelne: Vec<(OsString, OsString)> = Vec::new();
        let wyjscie = OsStr::new("python");
        let puste_args = json!({"linki": []});
        let puste = wejscie(&puste_args, &here, None, &env, &pelne, Some(wyjscie));
        assert_eq!(
            obsluz(&puste, &mut || Ok(())).unwrap(),
            blad("Podaj co najmniej jeden link w `linki`.")
        );
        let duzo_args = json!({"linki": (0..6).map(|i| format!("https://e.pl/{i}")).collect::<Vec<_>>()});
        let za_duzo = wejscie(&duzo_args, &here, None, &env, &pelne, Some(wyjscie));
        assert_eq!(
            obsluz(&za_duzo, &mut || Ok(())).unwrap(),
            blad("Najwyżej 5 linków naraz; resztę podaj w kolejnym wywołaniu.")
        );
        let napis_args = json!({"linki": "https://a.pl https://b.pl"});
        let napis = wejscie(&napis_args, &here, None, &env, &pelne, Some(wyjscie));
        assert_eq!(
            obsluz(&napis, &mut || Ok(())).unwrap(),
            blad("Brak skryptu pobierz_link.py w profilu: wdrożenie floty jest niepełne (`jarvo update`).")
        );
    }

    #[test]
    fn obsluz_brak_skryptu() {
        let t = Katalog::nowy();
        let here = t.sciezka().join("wiedza").join("plugin");
        let home = t.sciezka().join("dane").join("profiles").join("jarvo");
        let env = pary(&[]);
        let pelne: Vec<(OsString, OsString)> = Vec::new();
        let wyjscie = OsStr::new("python");
        let args = json!({"linki": ["https://e.pl"]});
        let w = wejscie(&args, &here, Some(&home), &env, &pelne, Some(wyjscie));
        assert_eq!(
            obsluz(&w, &mut || Ok(())).unwrap(),
            blad("Brak skryptu pobierz_link.py w profilu: wdrożenie floty jest niepełne (`jarvo update`).")
        );
    }

    #[cfg(unix)]
    fn skrypt_sh(home: &Path, tresc: &str) -> PathBuf {
        let p = home.join("scripts").join(SKRYPT);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, tresc).unwrap();
        p
    }

    #[cfg(unix)]
    #[test]
    fn obsluz_narzedzie_pobierz_link() {
        let t = Katalog::nowy();
        let home = t.sciezka().join("dane").join("profiles").join("jarvo");
        skrypt_sh(
            &home,
            "#!/bin/sh\nprintf '{\"linki\":[{\"url\":\"%s\",\"ok\":true}],\"args\":\"%s\"}\\n' \"$1\" \"$*\"\n",
        );
        let here = t.sciezka().join("wiedza").join("plugin");
        let env = pary(&[("JARVO_TOOLS_PYTHON", "/bin/sh")]);
        let pelne: Vec<(OsString, OsString)> = Vec::new();
        let wyjscie = OsString::from("/usr/bin/python3");
        let args = json!({"linki": ["https://x.com/a/status/1"]});
        let w = wejscie(&args, &here, Some(&home), &env, &pelne, Some(&wyjscie));
        let wynik = obsluz(&w, &mut || Ok(())).unwrap();
        assert!(!wynik.contains('\n'));
        let v: Value = jarvo_fundament::json::loads(&wynik).unwrap();
        assert_eq!(v["linki"][0]["url"], "https://x.com/a/status/1");
        let katalog = tekst_sciezki(&zlacz_wiele(
            &zlacz(&korzen(Some(&home), &env), "jarvo"),
            &["workspaces", "jarvo", "linki"],
        ));
        assert_eq!(v["args"], format!("https://x.com/a/status/1 -o {katalog}"));
    }

    #[cfg(unix)]
    #[test]
    fn obsluz_znane_na_poczatku_i_znane_uwaga() {
        let t = Katalog::nowy();
        let dane = t.sciezka().join("dane");
        let home = dane.join("profiles").join("jarvo");
        skrypt_sh(
            &home,
            "#!/bin/sh\nprintf '{\"linki\":[{\"url\":\"https://twitter.com/laanlabs/status/21202?s=52\"}],\"uwaga\":\"dane\"}'\n",
        );
        let teczki = dane.join("jarvo").join("missions").join("poboczne");
        fs::create_dir_all(&teczki).unwrap();
        fs::write(
            teczki.join("2026-11-11-lidar.md"),
            "- **Status:** otwarty\nhttps://x.com/laanlabs/status/21202\n",
        )
        .unwrap();
        let notatki = dane.join("jarvo").join("knowledge").join("podmioty");
        fs::create_dir_all(&notatki).unwrap();
        fs::write(notatki.join("tani lidar.md"), "https://x.com/laanlabs/status/21202").unwrap();
        let here = t.sciezka().join("wiedza").join("plugin");
        let env = pary(&[("JARVO_TOOLS_PYTHON", "/bin/sh")]);
        let pelne: Vec<(OsString, OsString)> = Vec::new();
        let wyjscie = OsString::from("/usr/bin/python3");
        let args = json!({"linki": ["https://twitter.com/laanlabs/status/21202?s=52"]});
        let w = wejscie(&args, &here, Some(&home), &env, &pelne, Some(&wyjscie));
        let wynik = obsluz(&w, &mut || Ok(())).unwrap();
        assert!(wynik.starts_with("{\"znane\":"));
        let v: Value = jarvo_fundament::json::loads(&wynik).unwrap();
        assert_eq!(v["znane"][0]["teczki"][0]["status"], "otwarty");
        assert_eq!(v["znane"][0]["notatki"][0], "podmioty/tani lidar");
        assert!(v["znane_uwaga"].as_str().unwrap().contains("przypomnienia"));
    }

    #[cfg(unix)]
    #[test]
    fn obsluz_blad_skryptu_kod_i_stderr() {
        let t = Katalog::nowy();
        let home = t.sciezka().join("dane").join("profiles").join("jarvo");
        skrypt_sh(&home, "#!/bin/sh\necho 'Traceback: boom' >&2\nexit 3\n");
        let here = t.sciezka().join("wiedza").join("plugin");
        let env = pary(&[("JARVO_TOOLS_PYTHON", "/bin/sh")]);
        let pelne: Vec<(OsString, OsString)> = Vec::new();
        let wyjscie = OsString::from("/usr/bin/python3");
        let args = json!({"linki": ["https://e.pl"]});
        let w = wejscie(&args, &here, Some(&home), &env, &pelne, Some(&wyjscie));
        assert_eq!(
            obsluz(&w, &mut || Ok(())).unwrap(),
            blad("pobierz_link.py nie oddał wyniku (kod 3): Traceback: boom")
        );
    }

    #[test]
    fn obsluz_nie_uruchomi_programu() {
        let t = Katalog::nowy();
        let home = t.sciezka().join("dane").join("profiles").join("jarvo");
        let skrypt = home.join("scripts").join(SKRYPT);
        fs::create_dir_all(skrypt.parent().unwrap()).unwrap();
        fs::write(&skrypt, b"x").unwrap();
        let here = t.sciezka().join("wiedza").join("plugin");
        let env = pary(&[]);
        let pelne: Vec<(OsString, OsString)> = Vec::new();
        let wyjscie = t.sciezka().join("nie-ma-programu");
        let args = json!({"linki": ["https://e.pl"]});
        let w = wejscie(&args, &here, Some(&home), &env, &pelne, Some(wyjscie.as_os_str()));
        let wynik = obsluz(&w, &mut || Ok(())).unwrap();
        let v: Value = jarvo_fundament::json::loads(&wynik).unwrap();
        let tekst = v["error"].as_str().unwrap();
        assert!(tekst.starts_with("Nie uruchomię pobierz_link.py: "), "{tekst}");
        assert!(tekst.contains("nie-ma-programu"), "{tekst}");
    }

    #[cfg(unix)]
    #[test]
    fn uruchom_proces_limit_czasu_i_przerwanie() {
        let env_path = std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin"));
        let sleep = przenosne::program(OsStr::new("sleep"), Some(env_path.as_os_str())).unwrap();
        let argv = vec![sleep, OsString::from("5")];
        let env = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin:/usr/local/bin"))];
        let start = Instant::now();
        let wynik = uruchom_proces(&argv, &env, Duration::from_millis(80), &mut || Ok(()));
        assert!(matches!(wynik, Ok(WynikUruchomienia::LimitCzasu)));
        assert!(start.elapsed() < Duration::from_secs(2));

        let mut liczba = 0;
        let wynik = uruchom_proces(&argv, &env, Duration::from_secs(10), &mut || {
            liczba += 1;
            if liczba >= 2 {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                Ok(())
            }
        });
        assert!(wynik.is_err());
        assert!(liczba >= 2);
    }

    #[test]
    fn uruchom_proces_blad_spawnu() {
        let t = Katalog::nowy();
        let argv = vec![t.sciezka().join("nie-ma").into_os_string()];
        let pelne: Vec<(OsString, OsString)> = Vec::new();
        let wynik = uruchom_proces(&argv, &pelne, Duration::from_secs(1), &mut || Ok(()));
        assert!(matches!(wynik, Ok(WynikUruchomienia::BladUruchomienia(_))));
    }

    #[test]
    fn katalog_linkow_i_sciezki() {
        let t = Katalog::nowy();
        let baza = t.sciezka();
        let katalog = katalog_linkow(baza);
        let oczekiwany = system::pathlib(
            baza.join("jarvo")
                .join("workspaces")
                .join("jarvo")
                .join("linki")
                .as_os_str(),
        );
        assert_eq!(katalog, oczekiwany);
    }

    #[test]
    fn kompakt_jak_json_dumps() {
        let mut mapa = Map::new();
        mapa.insert("a".to_owned(), Value::Number(1.into()));
        mapa.insert("b".to_owned(), Value::String("ż".to_owned()));
        assert_eq!(kompakt(&Value::Object(mapa)), "{\"a\":1,\"b\":\"ż\"}");
    }
}

//! Ścieżki danych floty w HQ (docs/NATYWNIE.md W05, W12; bliźniak przeglądarki: hq/web/src/07-sciezki.js).
//!
//! Kontener trzyma dane w /opt/data. Instalacja natywna ma je w faktycznym korzeniu (HERMES_HOME, np.
//! `C:\Users\Michał Żółć\AppData\Local\Jarvo\dane` albo `~/.jarvo/dane`), a stare rozmowy i projekty dalej mają
//! ścieżki /opt/data/…: `na_dysk` kieruje je pod faktyczny korzeń (w kontenerze korzeń = alias, nic się nie zmienia).
//! `wzorzec` znajduje ścieżki danych w tekście (wiadomości agentów, blok kontekstu): /opt/data/… i faktyczny korzeń.
//! Korzeń z literą dysku: litera dowolnej wielkości, separatory „/” i „\” (też mieszane), zapis Git Bash (/c/Users/…);
//! spacje tylko w samym korzeniu (np. w nazwie użytkownika), dalej ścieżka biegnie do pierwszego znaku spoza `reszta`.
//! Czyste funkcje (korzeń zawsze podany wprost, bez pamięci między wywołaniami); testy: tests/test_hq_core.py,
//! tests/test_kontekst.py, tests/test_scalanie.py.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::blad::Blad;
use crate::otoczenie::Otoczenie;
use crate::system;

/// Alias ścieżek w starych rozmowach i projektach.
pub const ALIAS: &str = "/opt/data";

/// Wzór korzenia z literą dysku: litera, dwukropek, separator albo koniec.
pub const WZOR_DYSKU: &str = r"^([A-Za-z]):(?:[\\/]|$)";

/// Wzór zapisu Git Bash: `/c/...` albo samo `/c`.
pub const WZOR_GIT_BASH: &str = r"^/([A-Za-z])(?=/|$)";

/// Zmienne otoczenia, z których korzystają `domyslne_dane` i `korzen_danych`.
pub const ZMIENNE: [&str; 5] = [
    "HERMES_HOME",
    "JARVO_ROOT",
    "LOCALAPPDATA",
    "USERPROFILE",
    "XDG_DATA_HOME",
];

/// `re.match` wzoru `^([A-Za-z]):(?:[\\/]|$)` z uwzględnieniem `$` przed końcową nową linią.
fn dysk_match(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
        return false;
    }
    match b.get(2).copied() {
        None => true,
        Some(b'/') | Some(b'\\') => true,
        Some(b'\n') => b.len() == 3,
        _ => false,
    }
}

/// `Path(s).as_posix()` na ścieżce napisu (na Windows zamienia `\` na `/`).
fn pathlib_as_posix(s: &str) -> String {
    let p = system::pathlib(OsStr::new(s));
    let tekst = p.to_string_lossy().into_owned();
    if cfg!(windows) {
        tekst.replace('\\', "/")
    } else {
        tekst
    }
}

/// Korzeń jako napis z „/” bez końcowego (C:/Users/x/dane, /opt/data); ścieżka z literą dysku także na Linuksie
/// (testy) jest ścieżką Windows.
pub fn jako_tekst(korzen: &str) -> String {
    let s = if dysk_match(korzen) {
        korzen.replace('\\', "/")
    } else {
        pathlib_as_posix(korzen)
    };
    let wynik = s.trim_end_matches('/');
    if wynik.is_empty() { "/".to_owned() } else { wynik.to_owned() }
}

/// Czy korzeń ma literę dysku.
pub fn z_dyskiem(korzen: &str) -> bool {
    dysk_match(&jako_tekst(korzen))
}

/// `re.escape` z Pythona 3.13: escapuje tylko znaki specjalne wyrażeń regularnych i trybu rozszerzonego.
fn re_escape(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(
            c,
            '(' | ')' | '[' | ']' | '{' | '}' | '?' | '*' | '+' | '-' | '|' | '^' | '$' | '\\' | '.' | '&' | '~' | '#'
                | ' ' | '\t' | '\n' | '\r' | '\u{0b}' | '\u{0c}'
        ) {
            wynik.push('\\');
        }
        wynik.push(c);
    }
    wynik
}

/// Wyrażenie faktycznego korzenia bez separatora na końcu; None, gdy korzeń to alias.
pub fn zrodlo(korzen: &str) -> Option<String> {
    let s = jako_tekst(korzen);
    if s == ALIAS {
        return None;
    }
    let czesci: Vec<&str> = s.split('/').filter(|c| !c.is_empty()).collect();
    if z_dyskiem(&s) {
        let litera = czesci.first().and_then(|c| c.chars().next())?;
        let gora = litera.to_ascii_uppercase();
        let dol = litera.to_ascii_lowercase();
        let mut wynik = format!("(?:[{gora}{dol}]:|/[{gora}{dol}])");
        for c in czesci.iter().skip(1) {
            wynik.push_str(r"[\\/]");
            wynik.push_str(&re_escape(c));
        }
        Some(wynik)
    } else {
        let mut wynik = String::new();
        for c in czesci {
            wynik.push('/');
            wynik.push_str(&re_escape(c));
        }
        Some(wynik)
    }
}

/// Wyrażenie ścieżek danych w tekście: `/opt/data/` + `reszta`, a przy innym korzeniu najpierw `<korzeń>/` + `reszta`.
pub fn wzorzec(reszta: &str, korzen: Option<&str>) -> String {
    let mut alternatywy = vec![format!("{}/{reszta}", re_escape(ALIAS))];
    if let Some(korzen) = korzen
        && let Some(z) = zrodlo(korzen).filter(|z| !z.is_empty())
    {
        let separator = if z_dyskiem(korzen) { r"[\\/]" } else { "/" };
        alternatywy.insert(0, format!("{z}{separator}{reszta}"));
    }
    let mut wynik = String::new();
    for (i, alternatywa) in alternatywy.iter().enumerate() {
        if i > 0 {
            wynik.push('|');
        }
        wynik.push_str("(?:");
        wynik.push_str(alternatywa);
        wynik.push(')');
    }
    wynik
}

/// Litera zapisu Git Bash `/c...`, gdy tekst pasuje do `^/([A-Za-z])(?=/|$)`.
fn git_bash_litera(s: &str) -> Option<char> {
    let b = s.as_bytes();
    if b.len() < 2 || b[0] != b'/' || !b[1].is_ascii_alphabetic() {
        return None;
    }
    match b.get(2).copied() {
        None => Some(b[1] as char),
        Some(b'/') => Some(b[1] as char),
        Some(b'\n') if b.len() == 3 => Some(b[1] as char),
        _ => None,
    }
}

/// Ścieżka z tekstu albo z przeglądarki jako ścieżka na tym komputerze: /opt/data/… pod faktycznym korzeniem
/// (stare rozmowy), zapis Git Bash /c/… jako C:/… (tylko przy korzeniu z literą dysku); inna bez zmian.
pub fn na_dysk(raw: &str, korzen: &str) -> String {
    let s = raw;
    let k = jako_tekst(korzen);
    if k != ALIAS && (s == ALIAS || s.starts_with("/opt/data/")) {
        return format!("{k}{}", s.get(ALIAS.len()..).unwrap_or(""));
    }
    if z_dyskiem(&k)
        && let Some(litera) = git_bash_litera(s)
    {
        let reszta = s.get(2..).unwrap_or("");
        let reszta = if reszta.is_empty() { "/" } else { reszta };
        return format!("{}:{reszta}", litera.to_ascii_uppercase());
    }
    s.to_owned()
}

/// Domyślny katalog danych w układzie natywnym (`<dane>`).
pub fn domyslne_dane<O: Otoczenie + ?Sized>(env: &O, os_name: &str, platform: &str) -> Result<PathBuf, Blad> {
    if let Some(root) = env.zmienna("JARVO_ROOT") {
        let root = system::rozwin_dom(&root)?;
        return Ok(system::pathlib(root.join("dane").as_os_str()));
    }
    let wynik = if os_name == "nt" {
        let baza = match env.zmienna("LOCALAPPDATA") {
            Some(baza) => PathBuf::from(baza),
            None => {
                let profil = match env.zmienna("USERPROFILE") {
                    Some(profil) => PathBuf::from(profil),
                    None => system::dom()?,
                };
                system::pathlib(profil.join("AppData").join("Local").as_os_str())
            }
        };
        baza.join("Jarvo").join("dane")
    } else if platform == "darwin" {
        system::dom()?.join(".jarvo").join("dane")
    } else {
        let baza = match env.zmienna("XDG_DATA_HOME") {
            Some(baza) => PathBuf::from(baza),
            None => system::dom()?.join(".local").join("share"),
        };
        baza.join("jarvo").join("dane")
    };
    Ok(system::pathlib(wynik.as_os_str()))
}

/// `Path(p).name` z pathlib: ostatni element, `..` zostaje, dla korzenia i `.` puste.
fn nazwa_path(p: &Path) -> String {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if cfg!(windows) { b'\\' } else { b'/' };
    if b.is_empty() || b == b"." || b.last() == Some(&sep) {
        return String::new();
    }
    let start = b.iter().rposition(|&z| z == sep).map_or(0, |i| i + 1);
    let czesc = &b[start..];
    if cfg!(windows) && czesc.len() == 2 && czesc[0].is_ascii_alphabetic() && czesc[1] == b':' {
        return String::new();
    }
    String::from_utf8_lossy(czesc).into_owned()
}

/// `Path(p).parent` z pathlib: `"."` dla samej nazwy i dla `.`, korzeń dla korzenia.
fn rodzic_pathlib(p: &Path) -> PathBuf {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if cfg!(windows) { b'\\' } else { b'/' };
    if b == b"." || b.last() == Some(&sep) {
        return n;
    }
    match n.parent() {
        Some(par) if par.as_os_str().is_empty() => PathBuf::from("."),
        Some(par) => system::pathlib(par.as_os_str()),
        None => n,
    }
}

/// Korzeń danych Hermesa (HERMES_HOME, domyślnie układ natywny). Wykonawca karty działa z HERMES_HOME profilu
/// (`<korzeń>/profiles/<agent>`), a dane floty leżą w `<korzeń>/jarvo`.
pub fn korzen_danych<O: Otoczenie + ?Sized>(
    home: Option<&OsStr>,
    env: &O,
    os_name: &str,
    platform: &str,
) -> Result<PathBuf, Blad> {
    let raw = match home {
        Some(home) => PathBuf::from(home),
        None => match env.zmienna("HERMES_HOME") {
            Some(hermes) => PathBuf::from(hermes),
            None => domyslne_dane(env, os_name, platform)?,
        },
    };
    let h = system::pathlib(raw.as_os_str());
    let rodzic = rodzic_pathlib(&h);
    if nazwa_path(&rodzic) == "profiles" {
        Ok(rodzic_pathlib(&rodzic))
    } else {
        Ok(h)
    }
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::ffi::OsString;

    use super::*;
    use crate::otoczenie::slownik;
    use crate::testowe::Katalog;

    #[test]
    fn domyslne_dane_z_jarvo_root_i_platform() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("j");
        let baza = t.sciezka().join("local");
        let env = slownik([
            ("JARVO_ROOT", root.as_os_str()),
            ("LOCALAPPDATA", baza.as_os_str()),
        ]);
        assert_eq!(
            domyslne_dane(&env, "nt", "win32").unwrap(),
            system::pathlib(root.join("dane").as_os_str())
        );
        let dom = system::dom().unwrap();
        let z_tilda = slownik([("JARVO_ROOT", OsStr::new("~"))]);
        assert_eq!(
            domyslne_dane(&z_tilda, "posix", "linux").unwrap(),
            system::pathlib(dom.join("dane").as_os_str())
        );
    }

    #[test]
    fn domyslne_dane_windows_darwin_i_linux() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("local");
        let env = slownik([("LOCALAPPDATA", baza.as_os_str())]);
        assert_eq!(
            domyslne_dane(&env, "nt", "win32").unwrap(),
            system::pathlib(baza.join("Jarvo").join("dane").as_os_str())
        );
        let profil = t.sciezka().join("profil");
        let env = slownik([("USERPROFILE", profil.as_os_str())]);
        assert_eq!(
            domyslne_dane(&env, "nt", "win32").unwrap(),
            system::pathlib(
                profil.join("AppData").join("Local").join("Jarvo").join("dane").as_os_str()
            )
        );
        let xdg = t.sciezka().join("xdg");
        let env = slownik([("XDG_DATA_HOME", xdg.as_os_str())]);
        assert_eq!(
            domyslne_dane(&env, "posix", "linux").unwrap(),
            system::pathlib(xdg.join("jarvo").join("dane").as_os_str())
        );
        let dom = system::dom().unwrap();
        let puste = HashMap::<String, OsString>::new();
        assert_eq!(
            domyslne_dane(&puste, "posix", "darwin").unwrap(),
            system::pathlib(dom.join(".jarvo").join("dane").as_os_str())
        );
        assert_eq!(
            domyslne_dane(&puste, "posix", "linux").unwrap(),
            system::pathlib(dom.join(".local").join("share").join("jarvo").join("dane").as_os_str())
        );
    }

    #[test]
    fn korzen_danych_obcina_profil_i_czyta_hermes_home() {
        let t = Katalog::nowy();
        let dom = system::pathlib(Path::new("/x/dane/profiles/jarvo-web").as_os_str());
        let korzen = system::pathlib(Path::new("/x/dane").as_os_str());
        let puste = HashMap::<String, OsString>::new();
        assert_eq!(
            korzen_danych(Some(dom.as_os_str()), &puste, "posix", "linux").unwrap(),
            korzen
        );
        assert_eq!(
            korzen_danych(Some(OsStr::new("/x/dane/jarvo-web")), &puste, "posix", "linux").unwrap(),
            system::pathlib(Path::new("/x/dane/jarvo-web").as_os_str())
        );
        assert_eq!(
            korzen_danych(Some(OsStr::new("profiles/jarvo")), &puste, "posix", "linux").unwrap(),
            PathBuf::from(".")
        );
        assert_eq!(
            korzen_danych(Some(OsStr::new("")), &puste, "posix", "linux").unwrap(),
            PathBuf::from(".")
        );
        let env = slownik([("HERMES_HOME", dom.as_os_str())]);
        assert_eq!(korzen_danych(None, &env, "posix", "linux").unwrap(), korzen);
        let root = t.sciezka().join("j");
        let env = slownik([
            ("JARVO_ROOT", root.as_os_str()),
            ("HERMES_HOME", OsStr::new("")),
        ]);
        assert_eq!(
            korzen_danych(None, &env, "posix", "linux").unwrap(),
            system::pathlib(root.join("dane").as_os_str())
        );
    }

    #[test]
    fn jako_tekst_i_z_dyskiem() {
        assert_eq!(jako_tekst("C:\\x\\dane\\"), "C:/x/dane");
        assert_eq!(jako_tekst("C:/"), "C:");
        assert_eq!(jako_tekst("C://x//y/"), "C://x//y");
        assert_eq!(jako_tekst("/opt/data/"), "/opt/data");
        assert_eq!(jako_tekst("./a//b/"), "a/b");
        assert_eq!(jako_tekst(""), ".");
        assert_eq!(jako_tekst("/"), "/");
        assert!(z_dyskiem("C:/x"));
        assert!(z_dyskiem("c:\\x"));
        assert!(z_dyskiem("C:"));
        assert!(z_dyskiem("C:\n"));
        assert!(!z_dyskiem("C:\n\n"));
        assert!(!z_dyskiem("C:x"));
        assert!(!z_dyskiem("/opt/data"));
        assert!(!z_dyskiem("CC:/x"));
        assert!(!z_dyskiem("/c/x"));
        assert!(!z_dyskiem(""));
    }

    #[test]
    fn zrodlo_alias_dysk_i_posix() {
        assert_eq!(zrodlo("/opt/data"), None);
        assert_eq!(zrodlo("/opt/data/"), None);
        assert_eq!(
            zrodlo("C:\\Users\\Michał Żółć\\AppData\\Local\\Jarvo\\dane").unwrap(),
            r"(?:[Cc]:|/[Cc])[\\/]Users[\\/]Michał\ Żółć[\\/]AppData[\\/]Local[\\/]Jarvo[\\/]dane"
        );
        assert_eq!(
            zrodlo("d:/x.y/z+w").unwrap(),
            r"(?:[Dd]:|/[Dd])[\\/]x\.y[\\/]z\+w"
        );
        assert_eq!(zrodlo("/home/ola/.jarvo/dane").unwrap(), r"/home/ola/\.jarvo/dane");
        assert_eq!(zrodlo("/").unwrap(), "");
        assert_eq!(zrodlo("").unwrap(), r"/\.");
    }

    #[test]
    fn wzorzec_alias_i_korzen_natywny() {
        let reszta = r#"[^\s,;\"'<>()\[\]{}]+"#;
        assert_eq!(wzorzec(reszta, Some("/opt/data")), format!("(?:/opt/data/{reszta})"));
        assert_eq!(wzorzec(reszta, None), wzorzec(reszta, Some("/opt/data/")));
        let win = "C:/Users/Michał Żółć/AppData/Local/Jarvo/dane";
        let oczekiwany = format!(
            "(?:{}[\\\\/]{reszta})|(?:/opt/data/{reszta})",
            r"(?:[Cc]:|/[Cc])[\\/]Users[\\/]Michał\ Żółć[\\/]AppData[\\/]Local[\\/]Jarvo[\\/]dane"
        );
        assert_eq!(wzorzec(reszta, Some(win)), oczekiwany);
        let win_backslash = win.replace('/', "\\");
        assert_eq!(wzorzec(reszta, Some(win_backslash.as_str())), oczekiwany);
        assert_eq!(
            wzorzec(reszta, Some("/home/ola/.jarvo/dane")),
            format!(r"(?:/home/ola/\.jarvo/dane/{reszta})|(?:/opt/data/{reszta})")
        );
        assert_eq!(wzorzec(reszta, Some("/")), format!("(?:/opt/data/{reszta})"));
    }

    #[test]
    fn na_dysk_alias_git_bash_i_reszta() {
        let win = "C:/Users/Michał Żółć/AppData/Local/Jarvo/dane";
        assert_eq!(na_dysk("/opt/data/jarvo/x", "/opt/data"), "/opt/data/jarvo/x");
        assert_eq!(
            na_dysk("/c/Users/ja/x.png", "C:/Users/ja/dane"),
            "C:/Users/ja/x.png"
        );
        assert_eq!(
            na_dysk("/c/Users/ja/x.png", "/home/ja/dane"),
            "/c/Users/ja/x.png"
        );
        assert_eq!(
            na_dysk("/opt/data/jarvo/inbox/a.png", win),
            format!("{win}/jarvo/inbox/a.png")
        );
        assert_eq!(na_dysk("/opt/database/x", win), "/opt/database/x");
        assert_eq!(na_dysk("C:/x", win), "C:/x");
        assert_eq!(na_dysk("", win), "");
        assert_eq!(na_dysk("/opt/data", win), win);
        assert_eq!(na_dysk("/c", win), "C:/");
        assert_eq!(na_dysk("/C/x", win), "C:/x");
        assert_eq!(na_dysk("/c?", win), "/c?");
        assert_eq!(na_dysk("/c\n", win), "C:\n");
        assert_eq!(
            na_dysk("/opt/data/jarvo/x", "C:\\Users\\a\\dane"),
            "C:/Users/a/dane/jarvo/x"
        );
    }
}

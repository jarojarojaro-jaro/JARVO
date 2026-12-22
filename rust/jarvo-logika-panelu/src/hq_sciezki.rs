//! Ścieżki danych floty w HQ (docs/NATYWNIE.md W05, W12; bliźniak przeglądarki: hq/web/src/07-sciezki.js).
//!
//! Kontener trzyma dane w /opt/data. Instalacja natywna ma je w faktycznym korzeniu (HERMES_HOME, np.
//! `C:\Users\Michał Żółć\AppData\Local\Jarvo\dane` albo `~/.jarvo/dane`), a stare rozmowy i projekty dalej mają
//! ścieżki /opt/data/…: `na_dysk` kieruje je pod faktyczny korzeń (w kontenerze korzeń = alias, nic się nie zmienia).
//! `wzorzec` znajduje ścieżki danych w tekście (wiadomości agentów, blok kontekstu): /opt/data/… i faktyczny korzeń.
//! Korzeń z literą dysku: litera dowolnej wielkości, separatory „/” i „\” (też mieszane), zapis Git Bash (/c/Users/…);
//! spacje tylko w samym korzeniu (np. w nazwie użytkownika), dalej ścieżka biegnie do pierwszego znaku spoza `reszta`.
//! Czyste funkcje (korzeń zawsze podany wprost, bez pamięci między wywołaniami); bajty nazw spoza UTF-8 zostają bez
//! zmian (surrogateescape Pythona przechodzi przez PyO3 jako `OsString`). Testy: tests/test_hq_core.py,
//! tests/test_kontekst.py, tests/test_scalanie.py.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::system;

/// Alias ścieżek w starych rozmowach i projektach.
pub const ALIAS: &str = "/opt/data";

/// Klasa separatora ścieżki z literą dysku w wyrażeniu: `\` albo `/`.
const SEPARATOR_DYSKU: &[u8] = br"[\\/]";

/// Zmienne otoczenia, z których korzystają `domyslne_dane` i `korzen_danych`.
pub const ZMIENNE: [&str; 5] = [
    "HERMES_HOME",
    "JARVO_ROOT",
    "LOCALAPPDATA",
    "USERPROFILE",
    "XDG_DATA_HOME",
];

/// `re.match` wzoru `^([A-Za-z]):(?:[\\/]|$)` na bajtach, z `$` przed końcową nową linią.
fn dysk_match(b: &[u8]) -> bool {
    if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
        return false;
    }
    match b.get(2).copied() {
        None | Some(b'/') | Some(b'\\') => true,
        Some(b'\n') => b.len() == 3,
        _ => false,
    }
}

/// `re.escape` z Pythona 3.13 na bajtach: escapuje tylko znaki specjalne wyrażeń regularnych i trybu rozszerzonego.
fn re_escape(s: &[u8]) -> Vec<u8> {
    const SPECJALNE: &[u8] = b"()[]{}?*+-|^$\\.&~# \t\n\r\x0b\x0c";
    let mut wynik = Vec::with_capacity(s.len());
    for &z in s {
        if SPECJALNE.contains(&z) {
            wynik.push(b'\\');
        }
        wynik.push(z);
    }
    wynik
}

/// Korzeń jako napis z „/” bez końcowego (C:/Users/x/dane, /opt/data); ścieżka z literą dysku także na Linuksie
/// (testy) jest ścieżką Windows. Bajty spoza UTF-8 zostają bez zmian.
pub fn jako_tekst(korzen: &OsStr) -> OsString {
    let b = system::bajty(korzen);
    let s: Vec<u8> = if dysk_match(b) {
        b.iter().map(|&z| if z == b'\\' { b'/' } else { z }).collect()
    } else {
        let p = system::pathlib(korzen);
        let pb = system::bajty(p.as_os_str());
        if cfg!(windows) {
            pb.iter().map(|&z| if z == b'\\' { b'/' } else { z }).collect()
        } else {
            pb.to_vec()
        }
    };
    let koniec = s.iter().rposition(|&z| z != b'/').map_or(0, |i| i + 1);
    if koniec == 0 {
        OsString::from("/")
    } else {
        system::z_bajtow(s[..koniec].to_vec())
    }
}

/// Czy korzeń ma literę dysku.
pub fn z_dyskiem(korzen: &OsStr) -> bool {
    let s = jako_tekst(korzen);
    dysk_match(system::bajty(&s))
}

/// Wyrażenie faktycznego korzenia bez separatora na końcu; None, gdy korzeń to alias.
fn zrodlo(korzen: &OsStr) -> Option<OsString> {
    let s = jako_tekst(korzen);
    let b = system::bajty(&s);
    if b == ALIAS.as_bytes() {
        return None;
    }
    let czesci: Vec<&[u8]> = b.split(|&z| z == b'/').filter(|c| !c.is_empty()).collect();
    let mut wynik = Vec::new();
    if dysk_match(b) {
        let litera = *czesci.first()?.first()? as char;
        let gora = litera.to_ascii_uppercase();
        let dol = litera.to_ascii_lowercase();
        wynik.extend_from_slice(format!("(?:[{gora}{dol}]:|/[{gora}{dol}])").as_bytes());
        for c in czesci.iter().skip(1) {
            wynik.extend_from_slice(SEPARATOR_DYSKU);
            wynik.extend(re_escape(c));
        }
    } else {
        for c in czesci {
            wynik.push(b'/');
            wynik.extend(re_escape(c));
        }
    }
    Some(system::z_bajtow(wynik))
}

/// Wyrażenie ścieżek danych w tekście: `/opt/data/` + `reszta`, a przy innym korzeniu najpierw `<korzeń>/` + `reszta`.
pub fn wzorzec(reszta: &OsStr, korzen: Option<&OsStr>) -> OsString {
    let mut alias = re_escape(ALIAS.as_bytes());
    alias.push(b'/');
    alias.extend_from_slice(system::bajty(reszta));
    let mut alternatywy = vec![alias];
    if let Some(korzen) = korzen
        && let Some(z) = zrodlo(korzen).filter(|z| !z.is_empty())
    {
        let separator: &[u8] = if z_dyskiem(korzen) { SEPARATOR_DYSKU } else { b"/" };
        let mut pierwsza = system::bajty(&z).to_vec();
        pierwsza.extend_from_slice(separator);
        pierwsza.extend_from_slice(system::bajty(reszta));
        alternatywy.insert(0, pierwsza);
    }
    let mut wynik = Vec::new();
    for (i, alternatywa) in alternatywy.iter().enumerate() {
        if i > 0 {
            wynik.push(b'|');
        }
        wynik.extend_from_slice(b"(?:");
        wynik.extend_from_slice(alternatywa);
        wynik.push(b')');
    }
    system::z_bajtow(wynik)
}

/// Litera zapisu Git Bash `/c...`, gdy tekst pasuje do `^/([A-Za-z])(?=/|$)`.
fn git_bash_litera(s: &[u8]) -> Option<u8> {
    if s.len() < 2 || s[0] != b'/' || !s[1].is_ascii_alphabetic() {
        return None;
    }
    match s.get(2).copied() {
        None | Some(b'/') => Some(s[1]),
        Some(b'\n') if s.len() == 3 => Some(s[1]),
        _ => None,
    }
}

/// Ścieżka z tekstu albo z przeglądarki jako ścieżka na tym komputerze: /opt/data/… pod faktycznym korzeniem
/// (stare rozmowy), zapis Git Bash /c/… jako C:/… (tylko przy korzeniu z literą dysku); inna bez zmian.
pub fn na_dysk(raw: &OsStr, korzen: &OsStr) -> OsString {
    let s = system::bajty(raw);
    let k = jako_tekst(korzen);
    let kb = system::bajty(&k);
    if kb != ALIAS.as_bytes() && (s == ALIAS.as_bytes() || s.starts_with(b"/opt/data/")) {
        let mut wynik = kb.to_vec();
        wynik.extend_from_slice(&s[ALIAS.len()..]);
        return system::z_bajtow(wynik);
    }
    if dysk_match(kb)
        && let Some(litera) = git_bash_litera(s)
    {
        let mut wynik = vec![litera.to_ascii_uppercase(), b':'];
        let reszta = &s[2..];
        if reszta.is_empty() {
            wynik.push(b'/');
        } else {
            wynik.extend_from_slice(reszta);
        }
        return system::z_bajtow(wynik);
    }
    raw.to_os_string()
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
    let rodzic = system::pathlib(system::dirname(h.as_os_str()).as_os_str());
    if system::nazwa(&rodzic) == OsStr::new("profiles") {
        Ok(system::pathlib(system::dirname(rodzic.as_os_str()).as_os_str()))
    } else {
        Ok(h)
    }
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::ffi::OsString;

    use super::*;
    use jarvo_fundament::blad::Rodzaj;
    use jarvo_fundament::otoczenie::slownik;
    use jarvo_fundament::testowe::Katalog;

    #[test]
    fn domyslne_dane_i_korzen_danych() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("j");
        let baza = t.sciezka().join("local");
        let env = slownik([("JARVO_ROOT", root.as_os_str())]);
        assert_eq!(
            domyslne_dane(&env, "nt", "win32").unwrap(),
            system::pathlib(root.join("dane").as_os_str())
        );
        let env = slownik([("LOCALAPPDATA", baza.as_os_str())]);
        assert_eq!(
            domyslne_dane(&env, "nt", "win32").unwrap(),
            system::pathlib(baza.join("Jarvo").join("dane").as_os_str())
        );
        let env = slownik([("XDG_DATA_HOME", baza.as_os_str())]);
        assert_eq!(
            domyslne_dane(&env, "posix", "linux").unwrap(),
            system::pathlib(baza.join("jarvo").join("dane").as_os_str())
        );
        let puste = HashMap::<String, OsString>::new();
        let dom = system::dom().unwrap();
        assert_eq!(
            domyslne_dane(&puste, "posix", "darwin").unwrap(),
            system::pathlib(dom.join(".jarvo").join("dane").as_os_str())
        );
        let env = slownik([("HERMES_HOME", OsStr::new("/x/dane/profiles/jarvo"))]);
        assert_eq!(
            korzen_danych(None, &env, "posix", "linux").unwrap(),
            PathBuf::from("/x/dane")
        );
        assert_eq!(
            korzen_danych(Some(OsStr::new("profiles/jarvo")), &puste, "posix", "linux").unwrap(),
            PathBuf::from(".")
        );
    }

    #[test]
    fn nieznany_uzytkownik_i_krawedzie_nazw() {
        let env = slownik([("JARVO_ROOT", OsStr::new("~uzytkownik-ktorego-nie-ma-123"))]);
        let dane = domyslne_dane(&env, "posix", "linux");
        if cfg!(windows) {
            // ntpath.expanduser tworzy ścieżkę obok bieżącego profilu bez sprawdzania konta.
            let dom = system::dom().unwrap();
            assert_eq!(
                dane.unwrap(),
                dom.with_file_name("uzytkownik-ktorego-nie-ma-123").join("dane")
            );
        } else {
            assert!(matches!(
                dane.unwrap_err(),
                Blad::Komunikat { rodzaj: Rodzaj::BrakDomu, ref tekst }
                    if tekst == "Could not determine home directory."
            ));
        }
        assert!(z_dyskiem(OsStr::new("C:\n")));
        assert!(!z_dyskiem(OsStr::new("C:\n\n")));
        assert_eq!(na_dysk(OsStr::new("/c\n"), OsStr::new("C:/x")), OsString::from("C:\n"));
        assert_eq!(na_dysk(OsStr::new("/c?"), OsStr::new("C:/x")), OsString::from("/c?"));
        assert_eq!(zrodlo(OsStr::new("")), Some(OsString::from(r"/\.")));
        assert_eq!(zrodlo(OsStr::new("/")), Some(OsString::new()));
        assert_eq!(
            wzorzec(OsStr::new("x"), Some(OsStr::new("/"))),
            OsString::from("(?:/opt/data/x)")
        );
    }

    #[cfg(unix)]
    #[test]
    fn zachowuje_bajty_spoza_utf8() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let korzen = OsStr::from_bytes(b"/home/u\xff/dane");
        let raw = OsStr::from_bytes(b"/opt/data/jarvo/\xfe.png");
        assert_eq!(na_dysk(raw, korzen).into_vec(), b"/home/u\xff/dane/jarvo/\xfe.png");
        assert_eq!(jako_tekst(OsStr::from_bytes(b"/a/\xff//")).into_vec(), b"/a/\xff");
        let wzor = wzorzec(OsStr::new("x"), Some(korzen));
        assert_eq!(wzor.into_vec(), b"(?:/home/u\xff/dane/x)|(?:/opt/data/x)");
        let puste = HashMap::<String, OsString>::new();
        let p = korzen_danych(
            Some(OsStr::from_bytes(b"/home/u\xff/dane/profiles/jarvo")),
            &puste,
            "posix",
            "linux",
        )
        .unwrap();
        assert_eq!(p.as_os_str().as_bytes(), b"/home/u\xff/dane");
    }
}

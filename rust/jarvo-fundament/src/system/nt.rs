//! `ntpath` i `pathlib.PureWindowsPath` z Pythona 3.13 na bajtach ścieżki (WTF-8, jak `OsStr` na Windows).
//! Separatorami są wyłącznie znaki ASCII, więc cięcie bajtów nie psuje znaków spoza ASCII. Testy na każdym systemie.

/// Separator ścieżki.
pub(crate) const SEP: u8 = b'\\';

/// Czy bajt jest separatorem ścieżki (`\` albo `/`).
pub(crate) fn jest_sep(b: u8) -> bool {
    b == b'\\' || b == b'/'
}

fn znajdz_sep(p: &[u8], od: usize) -> Option<usize> {
    p.get(od..)?.iter().position(|&b| jest_sep(b)).map(|i| i + od)
}

/// `ntpath.splitroot`: (dysk, korzeń, reszta).
pub(crate) fn splitroot(p: &[u8]) -> (&[u8], &[u8], &[u8]) {
    let pusty = &p[..0];
    if p.first().is_some_and(|&b| jest_sep(b)) {
        if p.get(1).is_some_and(|&b| jest_sep(b)) {
            // UNC \\serwer\udział albo \\?\UNC\serwer\udział, urządzenie \\.\urządzenie albo \\?\urządzenie
            let unc = p.len() >= 8
                && p[..8]
                    .iter()
                    .map(|&b| if b == b'/' { b'\\' } else { b.to_ascii_uppercase() })
                    .eq(*b"\\\\?\\UNC\\");
            let start = if unc { 8 } else { 2 };
            let Some(i) = znajdz_sep(p, start) else {
                return (p, pusty, pusty);
            };
            let Some(j) = znajdz_sep(p, i + 1) else {
                return (p, pusty, pusty);
            };
            (&p[..j], &p[j..j + 1], &p[j + 1..])
        } else {
            (pusty, &p[..1], &p[1..])
        }
    } else if p.get(1) == Some(&b':') {
        if p.get(2).is_some_and(|&b| jest_sep(b)) {
            (&p[..2], &p[2..3], &p[3..])
        } else {
            (&p[..2], pusty, &p[2..])
        }
    } else {
        (pusty, pusty, p)
    }
}

/// `os.path.isabs`: UNC, urządzenie albo dysk z korzeniem.
pub fn isabs(p: &[u8]) -> bool {
    let poczatek: Vec<u8> = p.iter().take(3).map(|&b| if b == b'/' { b'\\' } else { b }).collect();
    poczatek.get(1..3) == Some(&b":\\"[..]) || poczatek.starts_with(b"\\\\")
}

/// `os.path.normpath`.
pub(crate) fn normpath(p: &[u8]) -> Vec<u8> {
    let p: Vec<u8> = p.iter().map(|&b| if b == b'/' { SEP } else { b }).collect();
    let (dysk, korzen, reszta) = splitroot(&p);
    let mut czesci: Vec<&[u8]> = reszta.split(|&b| b == SEP).collect();
    let mut i = 0;
    while i < czesci.len() {
        if czesci[i].is_empty() || czesci[i] == b"." {
            czesci.remove(i);
        } else if czesci[i] == b".." {
            if i > 0 && czesci[i - 1] != b".." {
                czesci.drain(i - 1..=i);
                i -= 1;
            } else if i == 0 && !korzen.is_empty() {
                czesci.remove(i);
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    if dysk.is_empty() && korzen.is_empty() && czesci.is_empty() {
        czesci.push(b".");
    }
    [dysk, korzen, &czesci.join(&SEP)].concat()
}

/// `os.path.join(a, b)`.
pub(crate) fn join(a: &[u8], b: &[u8]) -> Vec<u8> {
    let (dysk_a, korzen_a, sciezka_a) = splitroot(a);
    let (dysk_b, korzen_b, sciezka_b) = splitroot(b);
    if !korzen_b.is_empty() {
        // druga ścieżka bezwzględna
        let dysk = if !dysk_b.is_empty() || dysk_a.is_empty() {
            dysk_b
        } else {
            dysk_a
        };
        zloz(dysk, korzen_b, sciezka_b)
    } else if !dysk_b.is_empty() && !dysk_b.eq_ignore_ascii_case(dysk_a) {
        // inny dysk: pierwsza ścieżka odpada
        zloz(dysk_b, korzen_b, sciezka_b)
    } else {
        // druga ścieżka względna wobec pierwszej (ten sam dysk, także w innej wielkości liter)
        let dysk = if dysk_b.is_empty() { dysk_a } else { dysk_b };
        zloz(dysk, korzen_a, &polacz_wzglednie(sciezka_a, sciezka_b))
    }
}

fn polacz_wzglednie(a: &[u8], b: &[u8]) -> Vec<u8> {
    // `if result_path and result_path[-1] not in seps: result_path += sep`
    let mut wynik = a.to_vec();
    if wynik.last().is_some_and(|&z| !jest_sep(z)) {
        wynik.push(SEP);
    }
    wynik.extend_from_slice(b);
    wynik
}

fn zloz(dysk: &[u8], korzen: &[u8], sciezka: &[u8]) -> Vec<u8> {
    // separator między UNC a ścieżką bez korzenia
    if !sciezka.is_empty() && korzen.is_empty() && dysk.last().is_some_and(|&z| !b":\\/".contains(&z)) {
        return [dysk, &[SEP], sciezka].concat();
    }
    [dysk, korzen, sciezka].concat()
}

/// `os.path.split`: (głowa bez końcowych separatorów, ostatni element).
pub(crate) fn split(p: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let (dysk, korzen, reszta) = splitroot(p);
    let i = reszta.iter().rposition(|&b| jest_sep(b)).map_or(0, |i| i + 1);
    let (glowa, ogon) = reszta.split_at(i);
    let koniec = glowa.iter().rposition(|&b| !jest_sep(b)).map_or(0, |k| k + 1);
    ([dysk, korzen, &glowa[..koniec]].concat(), ogon.to_vec())
}

/// `str(PureWindowsPath(p))`.
pub(crate) fn pathlib(p: &[u8]) -> Vec<u8> {
    if p.is_empty() {
        return b".".to_vec();
    }
    let p: Vec<u8> = p.iter().map(|&b| if b == b'/' { SEP } else { b }).collect();
    let (dysk, korzen, reszta) = splitroot(&p);
    let mut korzen = korzen.to_vec();
    if korzen.is_empty() && dysk.first() == Some(&SEP) && dysk.last() != Some(&SEP) {
        let czesci: Vec<&[u8]> = dysk.split(|&b| b == SEP).collect();
        // `drv_parts[2] not in '?.'`: sprawdzenie podnapisu, pusty też się w nim mieści
        let zwykly_unc = czesci.len() == 4 && ![&b""[..], b"?", b".", b"?."].contains(&czesci[2]);
        if zwykly_unc || czesci.len() == 6 {
            korzen = vec![SEP];
        }
    }
    let ogon: Vec<&[u8]> = reszta
        .split(|&b| b == SEP)
        .filter(|c| !c.is_empty() && *c != b".")
        .collect();
    let mut wynik = if !dysk.is_empty() || !korzen.is_empty() {
        [dysk, &korzen, &ogon.join(&SEP)].concat()
    } else if ogon.first().is_some_and(|c| !splitroot(c).0.is_empty()) {
        [&b".\\"[..], &ogon.join(&SEP)].concat()
    } else {
        ogon.join(&SEP)
    };
    if wynik.is_empty() {
        wynik = b".".to_vec();
    }
    wynik
}

/// `os.path.expanduser` przy danych zmiennych `USERPROFILE`, `HOMEPATH`, `HOMEDRIVE` i `USERNAME`
/// (`None`: zmiennej nie ma).
pub(crate) fn expanduser(p: &[u8], zmienna: impl Fn(&str) -> Option<Vec<u8>>) -> Vec<u8> {
    if p.first() != Some(&b'~') {
        return p.to_vec();
    }
    let i = p[1..].iter().position(|&b| jest_sep(b)).map_or(p.len(), |i| i + 1);
    let mut dom = match (zmienna("USERPROFILE"), zmienna("HOMEPATH")) {
        (Some(profil), _) => profil,
        (None, None) => return p.to_vec(),
        (None, Some(sciezka)) => join(&zmienna("HOMEDRIVE").unwrap_or_default(), &sciezka),
    };
    if i != 1 {
        let cel = &p[1..i];
        if zmienna("USERNAME").as_deref() != Some(cel) {
            let (rodzic, nazwa) = split(&dom);
            if zmienna("USERNAME").as_deref() != Some(&nazwa[..]) {
                return p.to_vec();
            }
            dom = join(&rodzic, cel);
        }
    }
    [&dom[..], &p[i..]].concat()
}

/// `Path(p).absolute()` przy danym katalogu bieżącym i katalogu bieżącym dysku (`os.path.abspath(dysk)`).
pub(crate) fn absolute(p: &[u8], biezacy: &[u8], biezacy_dysku: impl Fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let p = pathlib(p);
    if isabs(&p) {
        return p;
    }
    let (dysk, korzen, reszta) = splitroot(&p);
    if !korzen.is_empty() {
        let (dysk_biezacego, _, _) = splitroot(biezacy);
        return pathlib(&[dysk_biezacego, korzen, reszta].concat());
    }
    let baza = if dysk.is_empty() {
        biezacy.to_vec()
    } else {
        biezacy_dysku(dysk)
    };
    if p == b"." || reszta.is_empty() {
        return baza;
    }
    pathlib(&join(&baza, reszta))
}

#[cfg(test)]
mod testy {
    use super::*;

    fn s(b: Vec<u8>) -> String {
        String::from_utf8(b).unwrap()
    }

    #[test]
    fn splitroot_jak_ntpath() {
        assert_eq!(splitroot(b"C:\\Windows"), (&b"C:"[..], &b"\\"[..], &b"Windows"[..]));
        assert_eq!(splitroot(b"C:Windows"), (&b"C:"[..], &b""[..], &b"Windows"[..]));
        assert_eq!(
            splitroot(b"\\\\serwer\\udzial\\x"),
            (&b"\\\\serwer\\udzial"[..], &b"\\"[..], &b"x"[..])
        );
        assert_eq!(splitroot(b"//?/UNC/s/u/x"), (&b"//?/UNC/s/u"[..], &b"/"[..], &b"x"[..]));
        assert_eq!(splitroot(b"\\Windows"), (&b""[..], &b"\\"[..], &b"Windows"[..]));
        assert_eq!(splitroot(b"\\\\serwer"), (&b"\\\\serwer"[..], &b""[..], &b""[..]));
    }

    #[test]
    fn normpath_i_isabs_jak_ntpath() {
        assert_eq!(s(normpath(b"C:/a/./b/../c/")), "C:\\a\\c");
        assert_eq!(s(normpath(b"\\..\\a")), "\\a");
        assert_eq!(s(normpath(b"..\\a")), "..\\a");
        assert_eq!(s(normpath(b"")), ".");
        assert!(isabs(b"C:\\x") && isabs(b"C:/x") && isabs(b"\\\\s\\u") && !isabs(b"C:x") && !isabs(b"\\x"));
    }

    #[test]
    fn join_jak_ntpath() {
        assert_eq!(s(join(b"C:\\bin", b"x.exe")), "C:\\bin\\x.exe");
        assert_eq!(s(join(b"C:", b"x.exe")), "C:x.exe");
        assert_eq!(s(join(b"C:\\bin\\", b"x.exe")), "C:\\bin\\x.exe");
        assert_eq!(s(join(b"\\\\s\\u", b"x")), "\\\\s\\u\\x");
        assert_eq!(s(join(b"C:\\a", b"D:\\b")), "D:\\b");
        assert_eq!(s(join(b"C:\\a", b"\\b")), "C:\\b");
        assert_eq!(s(join(b"c:\\a", b"C:b")), "C:\\a\\b");
        assert_eq!(s(join(b"", b"x")), "x");
        assert_eq!(s(join(b"\\\\s\\u", b"D:x")), "D:x");
    }

    #[test]
    fn split_jak_ntpath() {
        assert_eq!(split(b"C:\\a\\b"), (b"C:\\a".to_vec(), b"b".to_vec()));
        assert_eq!(split(b"C:\\b"), (b"C:\\".to_vec(), b"b".to_vec()));
        assert_eq!(split(b"x"), (b"".to_vec(), b"x".to_vec()));
    }

    #[test]
    fn pathlib_jak_purewindowspath() {
        assert_eq!(s(pathlib(b"C:/Users/x/")), "C:\\Users\\x");
        assert_eq!(s(pathlib(b"C:\\a\\.\\b")), "C:\\a\\b");
        assert_eq!(s(pathlib(b"//serwer/udzial")), "\\\\serwer\\udzial\\");
        assert_eq!(s(pathlib(b"a\\C:b")), "a\\C:b");
        assert_eq!(s(pathlib(b"")), ".");
    }

    #[test]
    fn expanduser_jak_ntpath() {
        let env = |n: &str| match n {
            "USERPROFILE" => Some(b"C:\\Users\\jaro".to_vec()),
            "USERNAME" => Some(b"jaro".to_vec()),
            _ => None,
        };
        assert_eq!(s(expanduser(b"~\\x", env)), "C:\\Users\\jaro\\x");
        assert_eq!(s(expanduser(b"~ola/x", env)), "C:\\Users\\ola/x");
        assert_eq!(s(expanduser(b"x\\~", env)), "x\\~");
        let bez_profilu = |n: &str| match n {
            "HOMEPATH" => Some(b"\\Users\\a".to_vec()),
            "HOMEDRIVE" => Some(b"D:".to_vec()),
            _ => None,
        };
        assert_eq!(s(expanduser(b"~", bez_profilu)), "D:\\Users\\a");
        assert_eq!(s(expanduser(b"~", |_| None)), "~");
    }

    #[test]
    fn absolute_bez_rozwijania_kropek() {
        let dysk = |d: &[u8]| [d, b"\\cwd-dysku"].concat();
        assert_eq!(s(absolute(b"C:\\a\\..\\b", b"C:\\cwd", dysk)), "C:\\a\\..\\b");
        assert_eq!(s(absolute(b"x", b"C:\\cwd", dysk)), "C:\\cwd\\x");
        assert_eq!(s(absolute(b"\\x", b"D:\\cwd", dysk)), "D:\\x");
        assert_eq!(s(absolute(b"E:x", b"C:\\cwd", dysk)), "E:\\cwd-dysku\\x");
    }
}

//! `posixpath` i `pathlib.PurePosixPath` z Pythona 3.13 na bajtach ścieżki (Linux i macOS; testy na każdym systemie).

/// Separator ścieżki.
pub(crate) const SEP: u8 = b'/';

/// Czy bajt jest separatorem ścieżki.
pub(crate) fn jest_sep(b: u8) -> bool {
    b == SEP
}

/// `posixpath.splitroot` bez dysku: (korzeń, reszta). Jeden albo co najmniej trzy ukośniki to korzeń `/`, dokładnie
/// dwa to korzeń `//` (POSIX zostawia jego znaczenie systemowi).
pub(crate) fn splitroot(p: &[u8]) -> (&[u8], &[u8]) {
    if p.first() != Some(&SEP) {
        (&p[..0], p)
    } else if p.get(1) != Some(&SEP) || p.get(2) == Some(&SEP) {
        (&p[..1], &p[1..])
    } else {
        (&p[..2], &p[2..])
    }
}

/// `os.path.isabs`.
pub fn isabs(p: &[u8]) -> bool {
    p.first() == Some(&SEP)
}

/// `os.path.normpath`.
pub(crate) fn normpath(p: &[u8]) -> Vec<u8> {
    if p.is_empty() {
        return b".".to_vec();
    }
    let (korzen, reszta) = splitroot(p);
    let mut czesci: Vec<&[u8]> = Vec::new();
    for c in reszta.split(|&b| b == SEP) {
        if c.is_empty() || c == b"." {
            continue;
        }
        if c != b".." || (korzen.is_empty() && czesci.is_empty()) || czesci.last() == Some(&&b".."[..]) {
            czesci.push(c);
        } else {
            czesci.pop();
        }
    }
    let mut wynik = korzen.to_vec();
    wynik.extend(czesci.join(&SEP));
    if wynik.is_empty() { b".".to_vec() } else { wynik }
}

/// `os.path.join(a, b)`.
pub(crate) fn join(a: &[u8], b: &[u8]) -> Vec<u8> {
    if isabs(b) || a.is_empty() {
        b.to_vec()
    } else if a.ends_with(&[SEP]) {
        [a, b].concat()
    } else {
        [a, &[SEP], b].concat()
    }
}

/// `os.path.split`: (głowa bez końcowych ukośników, chyba że to same ukośniki; ostatni element).
pub(crate) fn split(p: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let i = p.iter().rposition(|&b| b == SEP).map_or(0, |i| i + 1);
    let (glowa, ogon) = p.split_at(i);
    let glowa = if !glowa.is_empty() && glowa.iter().any(|&b| b != SEP) {
        let koniec = glowa.iter().rposition(|&b| b != SEP).map_or(0, |i| i + 1);
        &glowa[..koniec]
    } else {
        glowa
    };
    (glowa.to_vec(), ogon.to_vec())
}

/// `str(PurePosixPath(p))`: bez `.` i pustych elementów, `..` zostaje, `//` na początku też.
pub(crate) fn pathlib(p: &[u8]) -> Vec<u8> {
    let (korzen, reszta) = splitroot(p);
    let czesci: Vec<&[u8]> = reszta
        .split(|&b| b == SEP)
        .filter(|c| !c.is_empty() && *c != b".")
        .collect();
    let mut wynik = korzen.to_vec();
    wynik.extend(czesci.join(&SEP));
    if wynik.is_empty() { b".".to_vec() } else { wynik }
}

/// `os.path.expanduser` przy danym `$HOME` (`None`: zmiennej nie ma) i bazie użytkowników (`uzytkownik(None)` to
/// bieżący, `uzytkownik(Some(nazwa))` to podany); bez wpisu w bazie ścieżka zostaje bez zmian.
pub(crate) fn expanduser(
    p: &[u8],
    home: Option<&[u8]>,
    uzytkownik: impl Fn(Option<&[u8]>) -> Option<Vec<u8>>,
) -> Vec<u8> {
    if p.first() != Some(&b'~') {
        return p.to_vec();
    }
    let i = p[1..].iter().position(|&b| b == SEP).map_or(p.len(), |i| i + 1);
    let dom = if i == 1 {
        match home {
            Some(h) => h.to_vec(),
            None => match uzytkownik(None) {
                Some(d) => d,
                None => return p.to_vec(),
            },
        }
    } else {
        match uzytkownik(Some(&p[1..i])) {
            Some(d) => d,
            None => return p.to_vec(),
        }
    };
    let koniec = dom.iter().rposition(|&b| b != SEP).map_or(0, |k| k + 1);
    let wynik = [&dom[..koniec], &p[i..]].concat();
    if wynik.is_empty() { vec![SEP] } else { wynik }
}

/// `Path(p).absolute()` przy danym katalogu bieżącym: ścieżka względna doklejona do niego, bez rozwijania `..`.
pub(crate) fn absolute(p: &[u8], biezacy: &[u8]) -> Vec<u8> {
    let p = pathlib(p);
    if isabs(&p) {
        return p;
    }
    if p == b"." {
        return biezacy.to_vec();
    }
    pathlib(&join(biezacy, &p))
}

#[cfg(test)]
mod testy {
    use super::*;

    fn s(b: Vec<u8>) -> String {
        String::from_utf8(b).unwrap()
    }

    #[test]
    fn separator_tylko_ukosnik() {
        assert!(jest_sep(b'/') && !jest_sep(b'\\') && !jest_sep(b'a'));
    }

    #[test]
    fn normpath_jak_posixpath() {
        assert_eq!(s(normpath(b"")), ".");
        assert_eq!(s(normpath(b"/a//b/./c/../d/")), "/a/b/d");
        assert_eq!(s(normpath(b"//a/b")), "//a/b");
        assert_eq!(s(normpath(b"///a/b")), "/a/b");
        assert_eq!(s(normpath(b"../../a")), "../../a");
        assert_eq!(s(normpath(b"/../a")), "/a");
        assert_eq!(s(normpath(b"a/..")), ".");
    }

    #[test]
    fn join_i_split_jak_posixpath() {
        assert_eq!(s(join(b"/usr/bin", b"x")), "/usr/bin/x");
        assert_eq!(s(join(b"/usr/bin/", b"x")), "/usr/bin/x");
        assert_eq!(s(join(b"", b"x")), "x");
        assert_eq!(s(join(b"/a", b"/b")), "/b");
        assert_eq!(split(b"./skrypt"), (b".".to_vec(), b"skrypt".to_vec()));
        assert_eq!(split(b"/usr/bin/"), (b"/usr/bin".to_vec(), b"".to_vec()));
        assert_eq!(split(b"//x"), (b"//".to_vec(), b"x".to_vec()));
        assert_eq!(split(b"x"), (b"".to_vec(), b"x".to_vec()));
    }

    #[test]
    fn pathlib_jak_purepath() {
        assert_eq!(s(pathlib(b"")), ".");
        assert_eq!(s(pathlib(b"/a/./b//c/")), "/a/b/c");
        assert_eq!(s(pathlib(b"a/../b")), "a/../b");
        assert_eq!(s(pathlib(b"//a")), "//a");
        assert_eq!(s(pathlib(b"///a")), "/a");
        assert_eq!(s(pathlib(b"./a")), "a");
    }

    #[test]
    fn expanduser_jak_posixpath() {
        let baza = |u: Option<&[u8]>| match u {
            None => Some(b"/home/biezacy".to_vec()),
            Some(b"jaro") => Some(b"/home/jaro/".to_vec()),
            Some(_) => None,
        };
        assert_eq!(s(expanduser(b"~/x", Some(b"/dom/"), baza)), "/dom/x");
        assert_eq!(s(expanduser(b"~", Some(b""), baza)), "/");
        assert_eq!(s(expanduser(b"~/x", None, baza)), "/home/biezacy/x");
        assert_eq!(s(expanduser(b"~jaro/y", Some(b"/dom"), baza)), "/home/jaro/y");
        assert_eq!(s(expanduser(b"~obcy/y", Some(b"/dom"), baza)), "~obcy/y");
        assert_eq!(s(expanduser(b"a/~", Some(b"/dom"), baza)), "a/~");
    }

    #[test]
    fn absolute_bez_rozwijania_kropek() {
        assert_eq!(s(absolute(b"/a/../b/", b"/cwd")), "/a/../b");
        assert_eq!(s(absolute(b"x/./y", b"/cwd")), "/cwd/x/y");
        assert_eq!(s(absolute(b".", b"/cwd")), "/cwd");
        assert_eq!(s(absolute(b"x", b"/")), "/x");
    }
}

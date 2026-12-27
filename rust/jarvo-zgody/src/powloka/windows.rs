//! Rozbiór kodu cmd i PowerShella na te same proste polecenia, które rozbiór powłoki daje strażnikowi kasowania.

use std::sync::LazyLock;

use regex::Regex;

use super::{Arg, Jezyk, Polecenie, Rozbieracz, Slowo, podciag, zaczyna, znajdz_znak};
use crate::kasowanie::{PS_Z_WARTOSCIA, nazwa_programu, parametr_ps, skrot_ps, wartosc_opcji};

/// Tyle nawiasów w nawiasach czyta rozbiór; głębiej uznaje kod za nieczytelny, zanim skończy się stos.
const MAX_NAWIASOW: usize = 60;

// PowerShell przyjmuje też cudzysłowy drukarskie, wklejone z edytora tekstu
const APOSTROFY: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'];
const CUDZYSLOWY: [char; 4] = ['"', '\u{201c}', '\u{201d}', '\u{201e}'];

/// Bloki `{ … }` i nawiasy oddają swoje polecenia na tę samą listę, w kolejności wykonania: `ForEach-Object { A } | B`
/// to `ForEach-Object`, `A`, `B`, a `A (B)` to `B`, `A`.
pub(crate) fn rozbierz_powershell(tekst: &str) -> Result<Vec<Polecenie>, String> {
    let mut r = Rozbieracz::nowy(tekst);
    r.powershell(0, 0)?;
    Ok(z_jezykiem(r.polecenia, Jezyk::PowerShell))
}

/// W cmd cudzysłów to tylko `"`, znak specjalny osłania `^`, a pojedyncze `&` znaczy „potem”.
pub(crate) fn rozbierz_cmd(tekst: &str) -> Result<Vec<Polecenie>, String> {
    let mut r = Rozbieracz::nowy(tekst);
    r.cmd()?;
    let mut polecenia = z_jezykiem(r.polecenia, Jezyk::Cmd);
    for p in &mut polecenia {
        rozdziel_slowa_cmd(&mut p.slowa);
        for (_, cel) in &mut p.przekierowania {
            for (rodzaj, _) in cel.czesci.iter_mut().filter(|(r, _)| *r == ',') {
                *rodzaj = 's';
            }
        }
        bez_przedrostkow_cmd(&mut p.slowa);
        rozdziel_opcje_cmd(&mut p.slowa);
    }
    Ok(polecenia)
}

/// Co znaczą `,`, `;` i `=` poza cudzysłowem, zależy w cmd od polecenia.
#[derive(Clone, Copy, PartialEq)]
enum Rozdzielacze {
    /// Należą do słowa: `set X=a;b`, `cd a,b` i programy, które same czytają swoje argumenty (`dd of=x`).
    Zwykle,
    /// Rozdzielają słowa oprócz `=`: przedrostki i programy wołane z opcjami cmd (`call;taskkill`).
    BezRownosci,
    /// Rozdzielają słowa: `rd;/s;/q;cel`.
    Wszystkie,
}

const KASUJACE_CMD: [&str; 4] = ["rd", "rmdir", "del", "erase"];

/// Dzieli słowa na rozdzielaczach albo oddaje im zwykłe znaki. Rozstrzyga pierwsze znane polecenie w wierszu.
fn rozdziel_slowa_cmd(slowa: &mut Vec<Slowo>) {
    if !slowa.iter().any(|s| s.czesci.iter().any(|(r, _)| *r == ',')) {
        return;
    }
    let mut tryb = Rozdzielacze::Zwykle;
    let mut warunek = false;
    for kawalek in slowa.iter().flat_map(|s| s.czesci.split(|(r, _)| *r == ',')) {
        let t: String = kawalek.iter().map(|(_, t)| t.as_str()).collect();
        let nazwa = t.trim_start_matches('@').split('/').next().unwrap_or("");
        match nazwa_programu(nazwa).as_str() {
            "cd" | "chdir" | "pushd" | "set" | "powershell" | "pwsh" => {
                tryb = Rozdzielacze::Zwykle;
                break;
            }
            n if KASUJACE_CMD.contains(&n) => {
                tryb = Rozdzielacze::Wszystkie;
                break;
            }
            "if" => {
                warunek = true;
                tryb = Rozdzielacze::BezRownosci;
            }
            "call" | "do" | "else" | "for" | "start" | "cmd" | "taskkill" => tryb = Rozdzielacze::BezRownosci,
            _ => {}
        }
    }
    let dzieli = |t: &str| match tryb {
        Rozdzielacze::Zwykle => false,
        Rozdzielacze::BezRownosci => t.contains([',', ';']),
        // `if a==b rd …`
        Rozdzielacze::Wszystkie => !(warunek && t == "=="),
    };
    let mut nowe = Vec::with_capacity(slowa.len());
    for slowo in slowa.drain(..) {
        let mut czesci = Vec::with_capacity(slowo.czesci.len());
        for (rodzaj, t) in slowo.czesci {
            if rodzaj != ',' {
                czesci.push((rodzaj, t));
            } else if !dzieli(&t) {
                czesci.push(('s', t));
            } else if !czesci.is_empty() {
                nowe.push(Slowo {
                    czesci: std::mem::take(&mut czesci),
                });
            }
        }
        if !czesci.is_empty() {
            nowe.push(Slowo { czesci });
        }
    }
    *slowa = nowe;
}

/// cmd zaczyna opcję od ukośnika także bez spacji: `rd/s/q x`, `taskkill/F`, a w `del` i `rd` też na końcu słowa
/// (`C:\dir/s/q`).
fn rozdziel_opcje_cmd(slowa: &mut Vec<Slowo>) {
    static OPCJE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?://?(?:[sqfp]|a(?::[-rhsailo]+)?))+$").expect("wzór opcji cmd na końcu słowa")
    });
    let Some(pierwsze) = slowa.first().map(Slowo::surowe) else {
        return;
    };
    let ile = pierwsze.find('/').unwrap_or(pierwsze.len());
    let prog = nazwa_programu(&pierwsze[..ile]);
    let kasuje = KASUJACE_CMD.contains(&prog.as_str());
    if ile < pierwsze.len() && (kasuje || matches!(prog.as_str(), "taskkill" | "cmd" | "powershell")) {
        let opcje = utnij(&mut slowa[0], ile);
        slowa.insert(1, opcje);
    }
    if !kasuje {
        return;
    }
    let mut nowe = Vec::with_capacity(slowa.len());
    for mut slowo in slowa.drain(..) {
        // `/q"C:\dir"`: opcje przyklejone przed nazwą w cudzysłowie albo ze zmiennej
        if slowo.czesci.len() > 1
            && let ('s', t) = &slowo.czesci[0]
            && OPCJE.find(t).is_some_and(|o| o.start() == 0)
        {
            let czesci = slowo.czesci.split_off(1);
            nowe.push(std::mem::replace(&mut slowo, Slowo { czesci }));
        }
        // opcja w cudzysłowie należy do nazwy, a po cudzysłowie zostaje pusta część `d`
        let opcje = match slowo.czesci.last() {
            Some(('s', t)) => OPCJE.find(t).map(|o| o.len()),
            _ => None,
        };
        let dlugosc: usize = slowo.czesci.iter().map(|(_, t)| t.len()).sum();
        match opcje {
            Some(o) if o < dlugosc => {
                let opcje = utnij(&mut slowo, dlugosc - o);
                nowe.extend([slowo, opcje]);
            }
            _ => nowe.push(slowo),
        }
    }
    *slowa = nowe;
}

/// Zostawia w słowie pierwszych `ile` bajtów, a resztę oddaje.
fn utnij(slowo: &mut Slowo, mut ile: usize) -> Slowo {
    let mut i = 0usize;
    while slowo.czesci[i].1.len() <= ile {
        ile -= slowo.czesci[i].1.len();
        i += 1;
    }
    let mut reszta = slowo.czesci.split_off(i);
    if ile > 0 {
        let ogon = reszta[0].1.split_off(ile);
        let glowa = std::mem::replace(&mut reszta[0].1, ogon);
        slowo.czesci.push((reszta[0].0, glowa));
    }
    Slowo { czesci: reszta }
}

/// Koniec zmiennej cmd od `i`: `%X%`, `%X:a=b%`, `!X!`, a z pętli `for` i parametrów `%i`, `%%~fi`, `%1`.
fn koniec_zmiennej_cmd(t: &[char], i: usize) -> Option<usize> {
    let znak = |j: usize| t.get(j).is_some_and(|z| z.is_alphanumeric() || *z == '_');
    let ograniczenie = t[i];
    let mut j = i + 1;
    while znak(j) {
        j += 1;
    }
    if j > i + 1 && t.get(j) == Some(&ograniczenie) {
        return Some(j + 1);
    }
    if ograniczenie == '!' {
        return None;
    }
    if j > i + 1 && t.get(j) == Some(&':') {
        let linia = t[j..].iter().position(|z| matches!(z, '%' | '\n'))? + j;
        return (t[linia] == '%').then_some(linia + 1);
    }
    j = if t.get(i + 1) == Some(&'%') { i + 2 } else { i + 1 };
    let po_tyldzie = t.get(j) == Some(&'~');
    j += usize::from(po_tyldzie);
    let poczatek = j;
    while znak(j) {
        j += 1;
    }
    (j == poczatek + 1 || (po_tyldzie && j > poczatek)).then_some(j)
}

/// Zdejmuje to, co w cmd stoi przed poleceniem: `@`, `call`, `start`, `else`, `do`, `if … ` z warunkiem i nagłówek `for`.
/// `cd..`, `cd\x` i `cd/d x` rozdziela na polecenie i jego cel.
fn bez_przedrostkow_cmd(slowa: &mut Vec<Slowo>) {
    while let Some(pierwsze) = slowa.first_mut() {
        // `do @rd`
        if let Some((_, t)) = pierwsze.czesci.first_mut()
            && t.starts_with('@')
        {
            t.remove(0);
        }
        let ile = match pierwsze.surowe().to_lowercase().as_str() {
            "call" | "else" | "do" => 1,
            "start" => opcje_start(slowa),
            "if" => warunek_cmd(slowa),
            "for" => slowa.len(),
            _ => break,
        };
        slowa.drain(..ile.min(slowa.len()));
    }
    let Some(pierwsze) = slowa.first().map(Slowo::surowe) else {
        return;
    };
    let ile = pierwsze.chars().take_while(char::is_ascii_alphabetic).count();
    let (prog, cel) = pierwsze.split_at(ile);
    if cel.starts_with(['/', '\\', '.']) && (prog.eq_ignore_ascii_case("cd") || prog.eq_ignore_ascii_case("chdir")) {
        let slowo = |t: &str| Slowo {
            czesci: vec![('s', t.to_owned())],
        };
        slowa.splice(..1, [slowo(prog), slowo(cel)]);
    }
}

/// Ile słów zajmuje `start` z opcjami i tytułem w cudzysłowie, w dowolnej kolejności: `start /wait "" program`.
fn opcje_start(slowa: &[Slowo]) -> usize {
    let mut i = 1usize;
    let mut tytul = false;
    while let Some(s) = slowa.get(i) {
        let t = s.surowe().to_lowercase();
        if t.starts_with('/') {
            i += if matches!(t.as_str(), "/d" | "/node" | "/affinity") {
                2
            } else {
                1
            };
        } else if !tytul && s.czesci.first().is_some_and(|(r, _)| *r == 'd') {
            tytul = true;
            i += 1;
        } else {
            break;
        }
    }
    i
}

/// Ile słów zajmuje `if` z warunkiem: `if /i not exist plik`, `if defined X`, `if a==b`, `if %X% equ 1`.
fn warunek_cmd(slowa: &[Slowo]) -> usize {
    // pusty cudzysłów to też strona porównania: `if "%X%"=="" polecenie`
    let czesc = |(r, t): &(char, String)| match t.as_str() {
        "" if *r == 'd' => "\"\"".to_owned(),
        _ => t.to_lowercase(),
    };
    let slowo = |i: usize| {
        slowa
            .get(i)
            .map_or_else(String::new, |s| s.czesci.iter().map(czesc).collect())
    };
    let mut i = 1usize;
    while matches!(slowo(i).as_str(), "/i" | "not") {
        i += 1;
    }
    let lewa = slowo(i);
    let prawa = slowo(i + 1);
    i + match lewa.as_str() {
        "exist" | "errorlevel" | "defined" | "cmdextversion" => 2,
        _ if lewa.contains("==") && !lewa.ends_with("==") => 1,
        _ if lewa.ends_with("==") || (prawa.starts_with("==") && prawa.len() > 2) => 2,
        _ => 3,
    }
}

fn z_jezykiem(mut polecenia: Vec<Polecenie>, jezyk: Jezyk) -> Vec<Polecenie> {
    for p in &mut polecenia {
        p.jezyk = jezyk;
    }
    polecenia
}

impl Rozbieracz {
    fn cmd(&mut self) -> Result<(), String> {
        let mut i = 0usize;
        let mut nawiasy = 0usize;
        let mut cudzyslow = false;
        while let Some(&c) = self.tekst.get(i) {
            let nastepny = self.tekst.get(i + 1).copied();
            if matches!(c, '%' | '!')
                && let Some(koniec) = koniec_zmiennej_cmd(&self.tekst, i)
            {
                let t = podciag(&self.tekst, i, koniec);
                let nazwa = t[1..].strip_suffix(c).unwrap_or_default();
                if nazwa.is_empty() || nazwa.contains(':') {
                    self.dodaj('x', &t);
                } else {
                    // cmd nie rozróżnia wielkości liter w nazwach zmiennych
                    self.dodaj('d', &format!("${{{}}}", nazwa.to_uppercase()));
                }
                i = koniec;
                continue;
            }
            match c {
                '"' => {
                    self.dodaj('d', "");
                    cudzyslow = !cudzyslow;
                }
                // niezamknięty cudzysłów kończy się w cmd razem z linią
                '\n' => {
                    cudzyslow = false;
                    self.zamknij_polecenie("\n")?;
                }
                _ if cudzyslow => self.dodaj_znak('s', c),
                '^' => {
                    i += usize::from(zaczyna(&self.tekst, i + 1, "\r\n"));
                    if let Some(&z) = self.tekst.get(i + 1)
                        && z != '\n'
                    {
                        self.dodaj_znak('s', z);
                    }
                    i += 1;
                }
                ' ' | '\t' | '\r' => self.zamknij_slowo(),
                ',' | ';' | '=' => self.dodaj_znak(',', c),
                // małpa przed poleceniem tylko wyłącza jego wypisanie: `@ rd`, `do @(rd …)`
                '@' if !self.w_slowie && (self.biez.slowa.is_empty() || matches!(nastepny, Some(' ' | '\t' | '('))) => {
                }
                '(' if !self.w_slowie => {
                    nawiasy += 1;
                    self.zamknij_polecenie(";")?;
                }
                ')' if nawiasy > 0 => {
                    nawiasy -= 1;
                    self.zamknij_polecenie(";")?;
                }
                '|' | '&' => {
                    let lacznik = match (c, nastepny) {
                        ('|', Some('|')) => "||",
                        ('&', Some('&')) => "&&",
                        ('|', _) => "|",
                        _ => ";",
                    };
                    self.zamknij_polecenie(lacznik)?;
                    i += usize::from(lacznik.len() > 1);
                }
                '>' | '<' => {
                    i = self.przekierowanie(i, &[">>", ">&", ">", "<&", "<"])?;
                    continue;
                }
                _ => self.dodaj_znak('s', c),
            }
            i += 1;
        }
        self.zamknij_polecenie("")
    }

    /// Czyta od `i` do końca tekstu albo do `)` zamykającego nawias (`nawiasy` > 0) i oddaje jego miejsce.
    fn powershell(&mut self, mut i: usize, nawiasy: usize) -> Result<usize, String> {
        while let Some(&c) = self.tekst.get(i) {
            let nastepny = self.tekst.get(i + 1).copied();
            match c {
                '`' if zaczyna(&self.tekst, i, "`\n") || zaczyna(&self.tekst, i, "`\r\n") => {
                    self.zamknij_slowo();
                    i += if nastepny == Some('\r') { 3 } else { 2 };
                }
                '`' => i = self.grawis(i),
                _ if APOSTROFY.contains(&c) => i = self.apostrofy(i + 1)?,
                _ if CUDZYSLOWY.contains(&c) => i = self.cudzyslow(i + 1, false, nawiasy)?,
                '@' if !self.w_slowie
                    && nastepny.is_some_and(|z| APOSTROFY.contains(&z) || CUDZYSLOWY.contains(&z)) =>
                {
                    i = self.blok_tekstu(i + 2, nawiasy)?;
                }
                '@' if nastepny == Some('(') => i = self.nawias(i, i + 1, nawiasy)?,
                '$' => i = self.zmienna(i, nawiasy)?,
                '(' => i = self.nawias(i, i, nawiasy)?,
                ')' if nawiasy > 0 => {
                    self.zamknij_polecenie(";")?;
                    return Ok(i);
                }
                '#' if !self.w_slowie => i = znajdz_znak(&self.tekst, i, '\n').unwrap_or(self.tekst.len()),
                '<' if nastepny == Some('#') => {
                    while i < self.tekst.len() && !zaczyna(&self.tekst, i, "#>") {
                        i += 1;
                    }
                    i += 2;
                }
                ' ' | '\t' | '\r' | '\u{a0}' => {
                    self.zamknij_slowo();
                    i += 1;
                }
                ',' => i = self.przecinek(i),
                '=' if self.przypisanie_powershella() => i += 1,
                '{' | '}' | ')' | ';' | '\n' => {
                    self.zamknij_polecenie(";")?;
                    i += 1;
                }
                '|' | '&' => {
                    let lacznik = match (c, nastepny) {
                        ('|', Some('|')) => "||",
                        ('&', Some('&')) => "&&",
                        ('|', _) => "|",
                        _ => ";",
                    };
                    // `&` na początku polecenia wywołuje program o podanej nazwie, a puste polecenie znika
                    self.zamknij_polecenie(lacznik)?;
                    i += if lacznik == ";" { 1 } else { lacznik.len() };
                }
                '>' => i = self.przekierowanie(i, &[">>", ">&", ">"])?,
                _ => {
                    self.dodaj_znak('u', c);
                    i += 1;
                }
            }
        }
        if nawiasy > 0 {
            return Err("niezamknięty nawias".to_owned());
        }
        self.zamknij_polecenie("")?;
        Ok(i)
    }

    /// Lista `a, b` to jedno słowo, także ze spacją albo nową linią przy przecinku.
    fn przecinek(&mut self, i: usize) -> usize {
        if !self.w_slowie
            && self.biez.slowa.len() > 1
            && let Some(poprzednie) = self.biez.slowa.pop()
        {
            self.czesci = poprzednie.czesci;
            self.w_slowie = true;
        }
        if self.w_slowie {
            self.dodaj(',', ",");
        }
        i + 1 + self.tekst[i + 1..].iter().take_while(|z| z.is_whitespace()).count()
    }

    /// `$x =`, `$x +=` i `[int]$x =` przed poleceniem: samo polecenie zaczyna się za znakiem równości.
    fn przypisanie_powershella(&mut self) -> bool {
        let pierwsze = self.biez.slowa.first().map_or(&self.czesci, |s| &s.czesci);
        let zmienna = pierwsze.first().is_some_and(|(_, t)| t.starts_with(['$', '[']));
        if zmienna {
            self.biez = Polecenie {
                do_zmiennej: true,
                ..Polecenie::default()
            };
            self.czesci.clear();
            self.w_slowie = false;
        }
        zmienna
    }

    /// Przekierowanie od `i`, także z numerem strumienia (`2>`, `*>`).
    fn przekierowanie(&mut self, i: usize, operatory: &[&'static str]) -> Result<usize, String> {
        let op = operatory
            .iter()
            .find(|o| zaczyna(&self.tekst, i, o))
            .copied()
            .unwrap_or(">");
        match self.czesci.as_slice() {
            [(_, t)] if t == "*" || t.chars().all(|z| z.is_ascii_digit()) => {
                self.czesci.clear();
                self.w_slowie = false;
            }
            _ => self.zamknij_slowo(),
        }
        if self.oczekuje.replace(op).is_some() {
            return Err("dwa przekierowania".to_owned());
        }
        Ok(i + op.len())
    }

    fn grawis(&mut self, i: usize) -> usize {
        if let Some(&z) = self.tekst.get(i + 1) {
            self.dodaj_znak(
                's',
                match z {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    _ => z,
                },
            );
        }
        i + 2
    }

    fn apostrofy(&mut self, mut i: usize) -> Result<usize, String> {
        self.dodaj('s', "");
        while let Some(&c) = self.tekst.get(i) {
            if APOSTROFY.contains(&c) {
                if !self.tekst.get(i + 1).is_some_and(|z| APOSTROFY.contains(z)) {
                    return Ok(i + 1);
                }
                i += 1;
            }
            self.dodaj_znak('s', c);
            i += 1;
        }
        Err("niezamknięty cudzysłów".to_owned())
    }

    /// Napis w cudzysłowie od `i`; `blok` = `@"…"@`, który kończy się dopiero na początku linii.
    fn cudzyslow(&mut self, mut i: usize, blok: bool, nawiasy: usize) -> Result<usize, String> {
        self.dodaj('s', "");
        while let Some(&c) = self.tekst.get(i) {
            let nastepny = self.tekst.get(i + 1).copied();
            if blok && zaczyna(&self.tekst, i, "\n\"@") {
                return Ok(i + 3);
            }
            if !blok && CUDZYSLOWY.contains(&c) {
                if !nastepny.is_some_and(|z| CUDZYSLOWY.contains(&z)) {
                    return Ok(i + 1);
                }
                i += 1;
            }
            i = match c {
                '`' => self.grawis(i),
                '$' => self.zmienna(i, nawiasy)?,
                _ => {
                    self.dodaj_znak('s', c);
                    i + 1
                }
            };
        }
        Err("niezamknięty cudzysłów".to_owned())
    }

    /// `@'…'@` i `@"…"@`: treść zaczyna się w następnej linii.
    fn blok_tekstu(&mut self, i: usize, nawiasy: usize) -> Result<usize, String> {
        let nowa = znajdz_znak(&self.tekst, i, '\n').ok_or("niezamknięty tekst @'…'@")?;
        if CUDZYSLOWY.contains(&self.tekst[i - 1]) {
            return self.cudzyslow(nowa, true, nawiasy);
        }
        let mut koniec = nowa;
        while !zaczyna(&self.tekst, koniec, "\n'@") {
            koniec = znajdz_znak(&self.tekst, koniec + 1, '\n').ok_or("niezamknięty tekst @'…'@")?;
        }
        self.dodaj('s', &podciag(&self.tekst, nowa, koniec));
        Ok(koniec + 3)
    }

    /// Zmienna albo `$( … )` od `i`. Znane są tylko katalog domowy i bieżący, reszta to nieznana treść.
    fn zmienna(&mut self, i: usize, nawiasy: usize) -> Result<usize, String> {
        let koniec = match self.tekst.get(i + 1) {
            Some('(') => return self.nawias(i, i + 1, nawiasy),
            Some('{') => znajdz_znak(&self.tekst, i, '}').ok_or("niezamknięte ${")? + 1,
            Some('$' | '?' | '^') => i + 2,
            _ => {
                let nazwa = |z: &char| z.is_alphanumeric() || matches!(z, '_' | ':');
                i + 1 + self.tekst[i + 1..].iter().take_while(|z| nazwa(z)).count()
            }
        };
        let t = podciag(&self.tekst, i, koniec);
        match t.to_uppercase().as_str() {
            "$" => self.dodaj_znak('s', '$'),
            znana @ ("$HOME" | "$PWD") => self.dodaj('d', znana),
            _ => self.dodaj('x', &t),
        }
        Ok(koniec)
    }

    /// Nawias od `otwarcie`: jego polecenia idą na listę przed bieżącym, a w słowie zostaje nieznana treść.
    fn nawias(&mut self, i: usize, otwarcie: usize, nawiasy: usize) -> Result<usize, String> {
        if nawiasy >= MAX_NAWIASOW {
            return Err("za dużo nawiasów w nawiasach".to_owned());
        }
        let biez = std::mem::take(&mut self.biez);
        self.biez.do_zmiennej = biez.do_zmiennej;
        let czesci = std::mem::take(&mut self.czesci);
        let w_slowie = std::mem::take(&mut self.w_slowie);
        let oczekuje = self.oczekuje.take();
        let koniec = self.powershell(otwarcie + 1, nawiasy + 1)? + 1;
        // `$p.Kill()` i `(Get-Process x).Kill()` to Stop-Process bez podanego celu
        if matches!(czesci.last(), Some(('u', t)) if t.to_lowercase().ends_with(".kill")) {
            self.polecenia.push(Polecenie {
                slowa: vec![Slowo {
                    czesci: vec![('u', "Stop-Process".to_owned())],
                }],
                lacznik: ";".to_owned(),
                ..Polecenie::default()
            });
        }
        self.biez = biez;
        self.czesci = czesci;
        self.w_slowie = w_slowie;
        self.oczekuje = oczekuje;
        self.dodaj('x', &podciag(&self.tekst, i, koniec));
        Ok(koniec)
    }
}

/// Zmiana katalogu z cmd i PowerShella zapisana jak w powłoce: `cd`, `pushd` albo `popd` z samym celem.
pub(crate) fn przejscie(jezyk: Jezyk, prog: &mut String, argi: &mut Vec<Arg>) {
    let nazwa = match (jezyk, prog.as_str()) {
        (Jezyk::Powloka, _) => return,
        (_, "cd" | "chdir") | (Jezyk::PowerShell, "sl" | "set-location") => "cd",
        (_, "pushd") | (Jezyk::PowerShell, "push-location") => "pushd",
        (_, "popd") | (Jezyk::PowerShell, "pop-location") => "popd",
        (Jezyk::Cmd, "set") => "set",
        _ => return,
    };
    nazwa.clone_into(prog);
    if jezyk == Jezyk::Cmd {
        // `cd /d C:\Moje pliki` i `set X=a b`: spacje bez cudzysłowu należą do wartości
        argi.retain(|a| !a.pokaz.eq_ignore_ascii_case("/d"));
        if argi.len() > 1 {
            let teksty: Option<Vec<&str>> = argi.iter().map(|a| a.tekst.as_deref()).collect();
            let pokaz: Vec<&str> = argi.iter().map(|a| a.pokaz.as_str()).collect();
            *argi = vec![Arg {
                tekst: teksty.map(|t| t.join(" ")),
                pokaz: pokaz.join(" "),
            }];
        }
        if nazwa == "set"
            && let Some(t) = argi.first_mut().and_then(|a| a.tekst.as_mut())
            && let Some((zmienna, wartosc)) = t.split_once('=')
        {
            *t = format!("{}={wartosc}", zmienna.to_uppercase());
        }
        return;
    }
    let mut cel = None;
    let mut i = 0usize;
    while let Some(a) = argi.get(i) {
        i += 1;
        match parametr_ps(a) {
            Some((o, w)) if skrot_ps(&o, &["path", "literalpath", "lp"]) => cel = wartosc_opcji(w, argi, &mut i),
            Some((o, None)) if "stackname".starts_with(&o) || skrot_ps(&o, PS_Z_WARTOSCIA) => i += 1,
            Some(_) => {}
            None => cel = Some(a.clone()),
        }
    }
    *argi = cel.into_iter().collect();
}

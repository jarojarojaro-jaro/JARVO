//! Napisy: SRT, WebVTT i ASS w obie strony.

use crate::Wynik;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Rodzaj {
    Srt,
    Vtt,
    Ass,
}

pub(crate) struct Kwestia {
    pub od: u64,
    pub do_: u64,
    /// Tekst z prostymi znacznikami <b>, <i>, <u>; reszta to zwykłe znaki.
    pub tekst: String,
    pub gora: bool,
}

/// Bajty na tekst: UTF-8, UTF-16 ze znacznikiem albo polskie strony kodowe (Windows-1250, ISO 8859-2).
pub(crate) fn na_tekst(d: &[u8]) -> Wynik<String> {
    if let Some((kod, ile)) = encoding_rs::Encoding::for_bom(d) {
        return Ok(kod.decode_without_bom_handling(&d[ile..]).0.into_owned());
    }
    if d.contains(&0) {
        return zly!(
            "to nie jest plik tekstowy z napisami",
            "this is not a text file with subtitles"
        );
    }
    if let Ok(s) = std::str::from_utf8(d) {
        return Ok(s.to_owned());
    }
    // ą, ś, ź mają w obu stronach kodowych inne numery: liczymy, których jest więcej
    let ile = |z: &[u8]| d.iter().filter(|x| z.contains(x)).count();
    let kod = if ile(&[0xB1, 0xB6, 0xBC, 0xA1, 0xA6, 0xAC]) > ile(&[0xB9, 0x9C, 0x9F, 0xA5, 0x8C, 0x8F]) {
        encoding_rs::ISO_8859_2
    } else {
        encoding_rs::WINDOWS_1250
    };
    Ok(kod.decode_without_bom_handling(d).0.into_owned())
}

fn linie(s: &str) -> Vec<&str> {
    let mut v = Vec::new();
    for l in s.split('\n') {
        v.push(l.strip_suffix('\r').unwrap_or(l));
    }
    v
}

/// „01:02:03,456”, „02:03.456” albo ASS „1:02:03.45”.
fn czas(s: &str) -> Option<u64> {
    let b = s.trim().as_bytes();
    let mut pola: Vec<u64> = Vec::new();
    let mut n: u64 = 0;
    let mut cyfr = 0;
    let mut i = 0;
    while i < b.len() && b[i] != b',' && b[i] != b'.' {
        if b[i] == b':' {
            if cyfr == 0 {
                return None;
            }
            pola.push(n);
            n = 0;
            cyfr = 0;
        } else if b[i] >= b'0' && b[i] <= b'9' && cyfr < 6 {
            n = n * 10 + (b[i] - b'0') as u64;
            cyfr += 1;
        } else {
            return None;
        }
        i += 1;
    }
    if cyfr == 0 {
        return None;
    }
    pola.push(n);
    if pola.len() < 2 || pola.len() > 3 {
        return None;
    }
    let mut ms: u64 = 0;
    let mut waga: u64 = 100;
    if i < b.len() {
        i += 1;
        if i == b.len() {
            return None;
        }
        while i < b.len() {
            if b[i] < b'0' || b[i] > b'9' {
                return None;
            }
            ms += (b[i] - b'0') as u64 * waga;
            waga /= 10;
            i += 1;
        }
    }
    let k = pola.len();
    let g = if k == 3 { pola[0] } else { 0 };
    if pola[k - 1] > 59 || pola[k - 2] > 59 {
        return None;
    }
    Some(((g * 60 + pola[k - 2]) * 60 + pola[k - 1]) * 1000 + ms)
}

/// Wiersz „początek --> koniec ustawienia”.
fn wiersz_czasu(l: &str) -> Option<(u64, u64, &str)> {
    let p = l.find("-->")?;
    let od = czas(&l[..p])?;
    let r = l[p + 3..].trim_start();
    let k = r.find([' ', '\t']).unwrap_or(r.len());
    Some((od, czas(&r[..k])?, r[k..].trim()))
}

/// Zostawia <b>, <i>, <u>; inne znaczniki (font, c, v, czas w środku) wypadają, zwykłe „<” zostaje znakiem.
fn oczysc(t: &str, encje: bool) -> String {
    let mut o = String::new();
    let mut r = t;
    while !r.is_empty() {
        let c = r.chars().next().unwrap_or(' ');
        if c == '<'
            && let Some(k) = r.find('>')
        {
            let w = &r[1..k];
            let nazwa = w.strip_prefix('/').unwrap_or(w);
            let konc = nazwa.find([' ', '.', '\t']).unwrap_or(nazwa.len());
            let n = nazwa[..konc].to_lowercase();
            let zwykly = n == "b" || n == "i" || n == "u";
            let obcy = n == "font"
                || n == "c"
                || n == "v"
                || n == "ruby"
                || n == "rt"
                || n == "lang"
                || n == "s"
                || (encje && (n.is_empty() || czas(nazwa).is_some()));
            if zwykly || obcy {
                if zwykly {
                    o.push_str(if w.starts_with('/') { "</" } else { "<" });
                    o.push_str(&n);
                    o.push('>');
                }
                r = &r[k + 1..];
                continue;
            }
        }
        if c == '{'
            && !encje
            && r.starts_with("{\\")
            && let Some(k) = r.find('}')
        {
            r = &r[k + 1..];
            continue;
        }
        if c == '&' && encje {
            let mut byla = false;
            for (e, z) in [
                ("&amp;", "&"),
                ("&lt;", "<"),
                ("&gt;", ">"),
                ("&nbsp;", "\u{A0}"),
                ("&lrm;", "\u{200E}"),
                ("&rlm;", "\u{200F}"),
            ] {
                if r.starts_with(e) {
                    o.push_str(z);
                    r = &r[e.len()..];
                    byla = true;
                    break;
                }
            }
            if byla {
                continue;
            }
        }
        o.push(c);
        r = &r[c.len_utf8()..];
    }
    o
}

fn tylko_cyfry(l: &str) -> bool {
    let t = l.trim();
    !t.is_empty() && t.bytes().all(|c: u8| c.is_ascii_digit())
}

/// SRT i VTT mają ten sam szkielet: wiersz czasu, potem tekst do pustego wiersza.
fn czytaj_bloki(s: &str, vtt: bool) -> Wynik<Vec<Kwestia>> {
    let l = linie(s);
    let mut v = Vec::new();
    let mut i = 0;
    if vtt {
        if !l[0].starts_with("WEBVTT") {
            return zly!(
                "plik VTT nie zaczyna się od WEBVTT",
                "the VTT file does not start with WEBVTT"
            );
        }
        while i < l.len() && !l[i].trim().is_empty() {
            i += 1;
        }
    }
    while i < l.len() {
        if l[i].trim().is_empty() {
            i += 1;
            continue;
        }
        if vtt
            && (l[i].starts_with("NOTE") || l[i].starts_with("STYLE") || l[i].starts_with("REGION"))
            && !l[i].contains("-->")
        {
            while i < l.len() && !l[i].trim().is_empty() {
                i += 1;
            }
            continue;
        }
        // numer albo nazwa kwestii przed wierszem czasu
        if !l[i].contains("-->") {
            if i + 1 < l.len() && l[i + 1].contains("-->") && (vtt || tylko_cyfry(l[i])) {
                i += 1;
            } else {
                return zly!(
                    "wiersz {}: spodziewałem się czasu „00:00:01,000 --> 00:00:02,000”, jest „{}”",
                    "line {}: expected a time like “00:00:01,000 --> 00:00:02,000”, found “{}”",
                    i + 1,
                    skrot(l[i])
                );
            }
        }
        let (od, do_, ust) = match wiersz_czasu(l[i]) {
            Some(x) => x,
            None => {
                return zly!(
                    "wiersz {}: nieczytelny czas „{}”",
                    "line {}: unreadable time “{}”",
                    i + 1,
                    skrot(l[i])
                );
            }
        };
        if do_ < od {
            return zly!(
                "wiersz {}: koniec napisu jest przed początkiem",
                "line {}: the subtitle ends before it starts",
                i + 1
            );
        }
        i += 1;
        let mut t = String::new();
        while i < l.len() {
            if l[i].trim().is_empty() {
                // pusty wiersz w środku kwestii SRT: koniec dopiero, gdy dalej jest numer i czas albo koniec pliku
                if vtt || koniec_bloku(&l, i) {
                    break;
                }
            }
            if l[i].contains("-->") && wiersz_czasu(l[i]).is_some() {
                return zly!(
                    "wiersz {}: czas w środku napisu (brakuje pustego wiersza)",
                    "line {}: a time inside a subtitle (missing blank line)",
                    i + 1
                );
            }
            if !t.is_empty() {
                t.push('\n');
            }
            t.push_str(l[i]);
            i += 1;
        }
        let gora = if vtt {
            ust.contains("line:0") || ust.contains("line:5%") || ust.contains("line:10%")
        } else {
            t.contains("{\\an8}") || t.contains("{\\an7}") || t.contains("{\\an9}")
        };
        v.push(Kwestia {
            od,
            do_,
            tekst: oczysc(&t, vtt),
            gora,
        });
    }
    Ok(v)
}

fn koniec_bloku(l: &[&str], mut i: usize) -> bool {
    while i < l.len() && l[i].trim().is_empty() {
        i += 1;
    }
    i >= l.len() || l[i].contains("-->") || (i + 1 < l.len() && tylko_cyfry(l[i]) && l[i + 1].contains("-->"))
}

fn skrot(s: &str) -> String {
    let t = s.trim();
    match t.char_indices().nth(40) {
        Some((i, _)) => format!("{}…", &t[..i]),
        None => t.to_owned(),
    }
}

fn czytaj_ass(s: &str) -> Wynik<Vec<Kwestia>> {
    let mut v: Vec<Kwestia> = Vec::new();
    let mut zdarzenia = false;
    let mut kol: Vec<String> = Vec::new();
    let mut nr = 0;
    for l in linie(s) {
        nr += 1;
        let t = l.trim();
        if t.starts_with('[') {
            zdarzenia = t.eq_ignore_ascii_case("[events]");
        } else if zdarzenia && t.starts_with("Format:") {
            kol = t[7..].split(',').map(|x| x.trim().to_lowercase()).collect();
        } else if zdarzenia && t.starts_with("Dialogue:") {
            let ile = kol.len();
            let mut pola: Vec<&str> = Vec::new();
            let mut r = t[9..].trim_start();
            while pola.len() + 1 < ile {
                match r.find(',') {
                    Some(k) => {
                        pola.push(&r[..k]);
                        r = &r[k + 1..];
                    }
                    None => {
                        return zly!(
                            "wiersz {}: za mało pól w Dialogue",
                            "line {}: too few fields in Dialogue",
                            nr
                        );
                    }
                }
            }
            pola.push(r);
            let (mut od, mut do_, mut tekst) = (None, None, "");
            for (k, p) in kol.iter().zip(pola.iter()) {
                if k == "start" {
                    od = czas(p);
                } else if k == "end" {
                    do_ = czas(p);
                } else if k == "text" {
                    tekst = p;
                }
            }
            match (od, do_) {
                (Some(a), Some(b)) if b >= a => {
                    let gora = tekst.contains("\\an8");
                    if tekst.contains("\\p1") {
                        continue; // rysunek, nie napis
                    }
                    let x = z_ass(tekst);
                    if !x.trim().is_empty() {
                        v.push(Kwestia {
                            od: a,
                            do_: b,
                            tekst: x,
                            gora,
                        });
                    }
                }
                _ => {
                    return zly!(
                        "wiersz {}: nieczytelny czas w Dialogue",
                        "line {}: unreadable time in Dialogue",
                        nr
                    );
                }
            }
        }
    }
    Ok(v)
}

/// Tekst ASS: „\N” to nowy wiersz, {\i1} to kursywa, inne nadpisania stylu wypadają.
fn z_ass(t: &str) -> String {
    let mut o = String::new();
    let mut r = t;
    let mut otwarte: Vec<char> = Vec::new();
    while !r.is_empty() {
        if r.starts_with("\\{") || r.starts_with("\\}") {
            o.push(r.as_bytes()[1] as char);
            r = &r[2..];
            continue;
        }
        if r.starts_with("\\\u{2060}") {
            o.push('\\');
            r = &r["\\\u{2060}".len()..];
            continue;
        }
        if r.starts_with("\\N") || r.starts_with("\\n") {
            o.push('\n');
            r = &r[2..];
            continue;
        }
        if r.starts_with("\\h") {
            o.push('\u{A0}');
            r = &r[2..];
            continue;
        }
        if r.starts_with('{')
            && let Some(k) = r.find('}')
        {
            for z in r[1..k].split('\\') {
                for n in ['b', 'i', 'u'] {
                    if z.len() == 2 && z.starts_with(n) {
                        let jest = otwarte.contains(&n);
                        if z.ends_with('1') && !jest {
                            o.push('<');
                            o.push(n);
                            o.push('>');
                            otwarte.push(n);
                        } else if z.ends_with('0') && jest {
                            o.push_str("</");
                            o.push(n);
                            o.push('>');
                            otwarte.retain(|x| *x != n);
                        }
                    }
                }
            }
            r = &r[k + 1..];
            continue;
        }
        let c = r.chars().next().unwrap_or(' ');
        o.push(c);
        r = &r[c.len_utf8()..];
    }
    while let Some(n) = otwarte.pop() {
        o.push_str("</");
        o.push(n);
        o.push('>');
    }
    o
}

pub(crate) fn rozpoznaj(s: &str) -> Option<Rodzaj> {
    if s.starts_with("WEBVTT") {
        return Some(Rodzaj::Vtt);
    }
    if s.contains("[Script Info]") || s.contains("[Events]") {
        return Some(Rodzaj::Ass);
    }
    if s.contains("-->") {
        return Some(Rodzaj::Srt);
    }
    None
}

pub(crate) fn czytaj(s: &str, r: Rodzaj) -> Wynik<Vec<Kwestia>> {
    let mut v = match r {
        Rodzaj::Srt => czytaj_bloki(s, false)?,
        Rodzaj::Vtt => czytaj_bloki(s, true)?,
        Rodzaj::Ass => czytaj_ass(s)?,
    };
    v.retain(|k| !k.tekst.trim().is_empty());
    v.sort_by_key(|a| (a.od, a.do_));
    if v.is_empty() {
        return zly!("w pliku nie ma żadnego napisu", "the file has no subtitles");
    }
    Ok(v)
}

fn dwie(o: &mut String, n: u64) {
    if n < 10 {
        o.push('0');
    }
    o.push_str(&n.to_string());
}

fn wpisz_czas(o: &mut String, ms: u64, r: Rodzaj) {
    let g = ms / 3_600_000;
    if r == Rodzaj::Ass {
        o.push_str(&g.to_string());
    } else {
        dwie(o, g);
    }
    o.push(':');
    dwie(o, ms / 60_000 % 60);
    o.push(':');
    dwie(o, ms / 1000 % 60);
    o.push(if r == Rodzaj::Srt { ',' } else { '.' });
    let u = ms % 1000;
    if r == Rodzaj::Ass {
        dwie(o, u / 10);
    } else {
        if u < 100 {
            o.push('0');
        }
        dwie(o, u);
    }
}

/// Znak „&” i „<” w tekście VTT trzeba zapisać jako encję; <b>, <i>, <u> zostają znacznikami.
fn do_vtt(t: &str) -> String {
    let mut o = String::new();
    let mut r = t;
    'z: while !r.is_empty() {
        for z in ["<b>", "</b>", "<i>", "</i>", "<u>", "</u>"] {
            if r.starts_with(z) {
                o.push_str(z);
                r = &r[z.len()..];
                continue 'z;
            }
        }
        let c = r.chars().next().unwrap_or(' ');
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            _ => o.push(c),
        }
        r = &r[c.len_utf8()..];
    }
    o
}

/// Pusty wiersz kończy kwestię w obu formatach, więc w środku tekstu wypada.
fn bez_pustych(t: &str) -> String {
    let mut o = String::new();
    for l in t.split('\n') {
        if l.trim().is_empty() {
            continue;
        }
        if !o.is_empty() {
            o.push('\n');
        }
        o.push_str(l.trim_end());
    }
    o
}

const GLOWA_ASS: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nWrapStyle: 0\nScaledBorderAndShadow: yes\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,64,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,3,1,2,60,60,50,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

pub(crate) fn zapisz(v: &[Kwestia], r: Rodzaj) -> String {
    let mut o = String::new();
    match r {
        Rodzaj::Vtt => o.push_str("WEBVTT\n\n"),
        Rodzaj::Ass => o.push_str(GLOWA_ASS),
        Rodzaj::Srt => {}
    }
    let mut n = 0;
    for k in v.iter() {
        n += 1;
        let t = bez_pustych(&k.tekst);
        if r == Rodzaj::Ass {
            o.push_str("Dialogue: 0,");
            wpisz_czas(&mut o, k.od, r);
            o.push(',');
            wpisz_czas(&mut o, k.do_, r);
            o.push_str(",Default,,0,0,0,,");
            if k.gora {
                o.push_str("{\\an8}");
            }
            let mut x = t
                .replace('{', "\\{")
                .replace('}', "\\}")
                .replace("\\n", "\\\u{2060}n")
                .replace("\\N", "\\\u{2060}N")
                .replace("\\h", "\\\u{2060}h")
                .replace('\n', "\\N");
            for z in ["b", "i", "u"] {
                x = x
                    .replace(&format!("<{}>", z), &format!("{{\\{}1}}", z))
                    .replace(&format!("</{}>", z), &format!("{{\\{}0}}", z));
            }
            o.push_str(&x);
            o.push('\n');
            continue;
        }
        if r == Rodzaj::Srt {
            o.push_str(&n.to_string());
            o.push('\n');
        }
        wpisz_czas(&mut o, k.od, r);
        o.push_str(" --> ");
        wpisz_czas(&mut o, k.do_, r);
        if r == Rodzaj::Vtt && k.gora {
            o.push_str(" line:0");
        }
        o.push('\n');
        if r == Rodzaj::Srt {
            if k.gora {
                o.push_str("{\\an8}");
            }
            o.push_str(&t);
        } else {
            o.push_str(&do_vtt(&t));
        }
        o.push_str("\n\n");
    }
    o
}

/// Wynik czytany od nowa musi mieć te same kwestie: liczba, czasy i tekst.
pub(crate) fn sprawdz(v: &[Kwestia], wynik: &str, r: Rodzaj) -> Wynik<()> {
    let w = czytaj(wynik, r)?;
    if w.len() != v.len() {
        return zly!(
            "kontrola: w wyniku jest {} napisów zamiast {}",
            "check: the result has {} subtitles instead of {}",
            w.len(),
            v.len()
        );
    }
    let krok = if r == Rodzaj::Ass { 10 } else { 1 };
    let mut wzor: Vec<&Kwestia> = v.iter().collect();
    wzor.sort_by_key(|k| (k.od / krok, k.do_ / krok));
    for (i, (a, b)) in wzor.iter().zip(w.iter()).enumerate() {
        if a.od / krok != b.od / krok || a.do_ / krok != b.do_ / krok {
            return zly!(
                "kontrola: napis {} ma inny czas",
                "check: subtitle {} has a different time",
                i + 1
            );
        }
        if bez_pustych(&a.tekst) != bez_pustych(&b.tekst) {
            return zly!(
                "kontrola: napis {} ma inny tekst",
                "check: subtitle {} has a different text",
                i + 1
            );
        }
    }
    Ok(())
}

pub(crate) fn zamien(d: &[u8], na: &str) -> Wynik<Vec<u8>> {
    let r = match na {
        "srt" => Rodzaj::Srt,
        "vtt" => Rodzaj::Vtt,
        _ => Rodzaj::Ass,
    };
    let t = na_tekst(d)?;
    let Some(ze) = rozpoznaj(&t) else {
        return zly!(
            "to nie są napisy SRT, VTT ani ASS",
            "these are not SRT, VTT or ASS subtitles"
        );
    };
    let v = czytaj(&t, ze)?;
    let o = zapisz(&v, r);
    sprawdz(&v, &o, r)?;
    Ok(o.into_bytes())
}

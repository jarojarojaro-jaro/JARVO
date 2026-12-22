//! Graf silników, najtańsze trasy konwersji i informacja o dostępnych formatach.

use std::cmp::Ordering;
use std::collections::{BTreeSet, BinaryHeap, HashMap};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::biblioteki;
use super::dokumenty;
use super::ffmpeg;
use super::formaty::{
    format_info, format_znany, indeks_formatu, indeks_grupy, norm, Opcje, ALIASY, FORMATY,
    MAX_KROKOW, PRZEJSCIOWE,
};
use super::narzedzia::{
    as_posix, brak_chrome, chromium, program, soffice, ze_snapa, Blad,
};
use super::pdf;

pub const SILNIKI: &[&str] = &[
    "pillow",
    "ffmpeg",
    "pdfium",
    "pikepdf",
    "ghostscript",
    "qpdf",
    "pandoc",
    "chromium",
    "libreoffice",
];

const TYLKO_PIERWSZY: &[(&str, &str)] = &[("pdf", "txt")];

pub fn dostepny(nazwa: &str) -> bool {
    match nazwa {
        "pillow" => biblioteki::pillow_dostepny(),
        "ffmpeg" => ffmpeg::ffmpeg_dostepny(),
        "pdfium" => pdf::pdfium_dostepny(),
        "pikepdf" => biblioteki::pikepdf_dostepny(),
        "ghostscript" => pdf::gs_dostepny(),
        "qpdf" => pdf::qpdf_dostepny(),
        "pandoc" => dokumenty::pandoc_dostepny(),
        "chromium" => dokumenty::chromium_dostepny(),
        "libreoffice" => dokumenty::lo_dostepny(),
        _ => false,
    }
}

fn krawedzie(nazwa: &str) -> Vec<(String, String, f64)> {
    match nazwa {
        "pillow" => biblioteki::pillow_krawedzie(),
        "ffmpeg" => ffmpeg::ffmpeg_krawedzie(),
        "pdfium" => pdf::pdfium_krawedzie(),
        "pikepdf" => biblioteki::pikepdf_krawedzie(),
        "ghostscript" => pdf::gs_krawedzie(),
        "qpdf" => pdf::qpdf_krawedzie(),
        "pandoc" => dokumenty::pandoc_krawedzie(),
        "chromium" => dokumenty::chromium_krawedzie(),
        "libreoffice" => dokumenty::lo_krawedzie(),
        _ => Vec::new(),
    }
}

pub type Krawedz = (String, f64, &'static str);

fn graf() -> HashMap<String, Vec<Krawedz>> {
    let mut g: HashMap<String, Vec<Krawedz>> = HashMap::new();
    for &sil in SILNIKI {
        if !dostepny(sil) {
            continue;
        }
        for (a, b, koszt) in krawedzie(sil) {
            g.entry(a).or_default().push((b, koszt, sil));
        }
    }
    g
}

#[derive(Clone)]
struct Wezel {
    koszt: f64,
    n: usize,
    f: String,
    droga: Vec<(String, String, String)>,
}

impl PartialEq for Wezel {
    fn eq(&self, other: &Self) -> bool {
        self.koszt.total_cmp(&other.koszt) == Ordering::Equal
            && self.n == other.n
            && self.f == other.f
            && self.droga == other.droga
    }
}

impl Eq for Wezel {}

impl PartialOrd for Wezel {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Wezel {
    fn cmp(&self, other: &Self) -> Ordering {
        self.koszt
            .total_cmp(&other.koszt)
            .then_with(|| self.n.cmp(&other.n))
            .then_with(|| self.f.cmp(&other.f))
            .then_with(|| self.droga.cmp(&other.droga))
    }
}

pub fn trasy(z: &str) -> HashMap<String, Vec<(String, String, String)>> {
    let g = graf();
    let mut best: HashMap<String, Vec<(String, String, String)>> = HashMap::new();
    let mut kolejka: BinaryHeap<std::cmp::Reverse<Wezel>> = BinaryHeap::new();
    kolejka.push(std::cmp::Reverse(Wezel {
        koszt: 0.0,
        n: 0,
        f: z.to_owned(),
        droga: Vec::new(),
    }));
    let mut widziane: HashMap<(String, usize), f64> = HashMap::new();
    while let Some(std::cmp::Reverse(w)) = kolejka.pop() {
        if w.f != z && !best.contains_key(&w.f) {
            best.insert(w.f.clone(), w.droga.clone());
        }
        if w.n == MAX_KROKOW || (w.f != z && !PRZEJSCIOWE.contains(&w.f.as_str())) {
            continue;
        }
        let Some(lista) = g.get(&w.f) else {
            continue;
        };
        for (b, k, sil) in lista {
            if b.as_str() == w.f.as_str()
                || b.as_str() == z
                || (w.n > 0
                    && TYLKO_PIERWSZY
                        .iter()
                        .any(|(a, c)| *a == w.f.as_str() && *c == b.as_str()))
            {
                continue;
            }
            let klucz = (b.clone(), w.n + 1);
            let nowy = w.koszt + *k;
            if widziane.get(&klucz).copied().unwrap_or(1e9) <= nowy {
                continue;
            }
            widziane.insert(klucz, nowy);
            let mut droga = w.droga.clone();
            droga.push((w.f.clone(), b.clone(), (*sil).to_owned()));
            kolejka.push(std::cmp::Reverse(Wezel {
                koszt: nowy,
                n: w.n + 1,
                f: b.clone(),
                droga,
            }));
        }
    }
    best
}

pub fn trasa(
    z: &str,
    na: &str,
    opt: Option<&Opcje>,
) -> Option<Vec<(String, String, String)>> {
    if z == na {
        if !opt.is_some_and(Opcje::zmienia) {
            return None;
        }
        let g = graf();
        let mut najlepsza: Option<(f64, usize, String)> = None;
        if let Some(lista) = g.get(z) {
            for (i, (b, k, sil)) in lista.iter().enumerate() {
                if b.as_str() == z {
                    let lepsza = match &najlepsza {
                        None => true,
                        Some((nk, ni, ns)) => {
                            *k < *nk
                                || (*k == *nk
                                    && (i < *ni || (i == *ni && *sil < ns.as_str())))
                        }
                    };
                    if lepsza {
                        najlepsza = Some((*k, i, (*sil).to_owned()));
                    }
                }
            }
        }
        return najlepsza.map(|(_, _, sil)| vec![(z.to_owned(), z.to_owned(), sil)]);
    }
    trasy(z).remove(na)
}

pub fn podpowiedz(z: &str, na: &str) -> String {
    let wymaga_lo = |f: &str| {
        matches!(
            f,
            "xls" | "xlsx" | "ods" | "csv" | "ppt" | "pptx" | "odp" | "doc"
        )
    };
    if (wymaga_lo(na) || wymaga_lo(z)) && soffice().is_none() {
        return format!(
            " Arkusze, prezentacje i stare pliki Office wymagają LibreOffice: {}",
            rada_libreoffice()
        );
    }
    if z == "pdf"
        && format_info(na).is_some_and(|(g, _, _)| {
            matches!(g, "dokument" | "tekst" | "arkusz" | "prezentacja")
        })
    {
        return " Z PDF nie zrobisz Worda ani arkusza: sam tekst daje --na txt (skan bez tekstu: skill odczyt-ekranu, jarvo skrypt ocr).".to_owned();
    }
    if format_info(z).is_some_and(|(g, _, _)| matches!(g, "wideo" | "audio"))
        && format_info(na).is_some_and(|(g, _, _)| {
            matches!(g, "obraz" | "pdf" | "dokument" | "tekst")
        })
    {
        return " Z filmu i dźwięku da się zrobić tylko inny film, GIF albo dźwięk.".to_owned();
    }
    if chromium().is_none() && (na == "pdf" || (z == "svg" && na == "png")) {
        return format!(" Druk do PDF i SVG przez przeglądarkę: {}", brak_chrome());
    }
    String::new()
}

pub fn rada_libreoffice() -> String {
    for nazwa in ["soffice", "libreoffice"] {
        if let Some(p) = program(nazwa)
            && ze_snapa(&p)
        {
            return "ten ze snapa nie widzi plików Jarva (piaskownica snapa), więc zainstaluj LibreOffice z pakietów systemu (np. apt install libreoffice) albo z libreoffice.org.".to_owned();
        }
    }
    "zainstaluj go na tym komputerze zwykłym instalatorem z libreoffice.org; Jarvo znajdzie go sam (Program Files, Aplikacje, pakiet systemu albo /opt), bez żadnych ustawień.".to_owned()
}

pub fn cele(src_fmt: &str) -> Result<Vec<Value>, Blad> {
    let z = norm(src_fmt);
    if !format_znany(&z) {
        return Err(Blad(format!("Nie znam formatu „{src_fmt}”.")));
    }
    let t = trasy(&z);
    let mut cele_fmt: Vec<String> = t.keys().cloned().collect();
    cele_fmt.sort_by_key(|f| {
        let grupa = format_info(f).and_then(|(g, _, _)| indeks_grupy(g)).unwrap_or(usize::MAX);
        let kolejnosc = indeks_formatu(f).unwrap_or(usize::MAX);
        (grupa, kolejnosc)
    });
    let mut out = Vec::new();
    for f in cele_fmt {
        let (grupa, nazwa, opis) = format_info(&f).unwrap_or(("", "", ""));
        let Some(droga) = t.get(&f) else {
            continue;
        };
        let trasa: Vec<Value> = droga
            .iter()
            .map(|(a, b, s)| Value::String(format!("{a}→{b} ({s})")))
            .collect();
        let mut mapa = Map::new();
        mapa.insert("format".to_owned(), Value::String(f.clone()));
        mapa.insert("grupa".to_owned(), Value::String(grupa.to_owned()));
        mapa.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
        mapa.insert("opis".to_owned(), Value::String(opis.to_owned()));
        mapa.insert("kroki".to_owned(), Value::from(droga.len() as i64));
        mapa.insert("trasa".to_owned(), Value::Array(trasa));
        out.push(Value::Object(mapa));
    }
    Ok(out)
}

pub fn formaty() -> Value {
    let g = graf();
    let wej: BTreeSet<&str> = g.keys().map(String::as_str).collect();
    let wyj: BTreeSet<&str> = g
        .values()
        .flat_map(|lista| lista.iter().map(|(b, _, _)| b.as_str()))
        .collect();
    let mut silniki = Map::new();
    for &sil in SILNIKI {
        silniki.insert(sil.to_owned(), Value::Bool(dostepny(sil)));
    }
    let python = std::env::current_exe()
        .map(|p| as_posix(&jarvo_fundament::system::pathlib(p.as_os_str())))
        .unwrap_or_default();
    let mut pomocnicy = Map::new();
    pomocnicy.insert("pdfium".to_owned(), Value::Null);
    pomocnicy.insert("pikepdf".to_owned(), Value::Null);
    let mut formaty_lista = Vec::new();
    for &(f, grupa, nazwa, opis) in FORMATY {
        let mut mapa = Map::new();
        mapa.insert("format".to_owned(), Value::String(f.to_owned()));
        mapa.insert("grupa".to_owned(), Value::String(grupa.to_owned()));
        mapa.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
        mapa.insert("opis".to_owned(), Value::String(opis.to_owned()));
        mapa.insert("odczyt".to_owned(), Value::Bool(wej.contains(f)));
        mapa.insert("zapis".to_owned(), Value::Bool(wyj.contains(f)));
        formaty_lista.push(Value::Object(mapa));
    }
    let mut rozszerzenia: BTreeSet<&str> = FORMATY.iter().map(|(f, _, _, _)| *f).collect();
    rozszerzenia.extend(ALIASY.iter().map(|(a, _)| *a));
    let mut wynik = Map::new();
    wynik.insert("silniki".to_owned(), Value::Object(silniki));
    wynik.insert("python".to_owned(), Value::String(python));
    wynik.insert("pomocnicy".to_owned(), Value::Object(pomocnicy));
    wynik.insert("formaty".to_owned(), Value::Array(formaty_lista));
    wynik.insert(
        "rozszerzenia".to_owned(),
        Value::Array(rozszerzenia.into_iter().map(|s| Value::String(s.to_owned())).collect()),
    );
    Value::Object(wynik)
}

pub fn zamien(
    sil: &str,
    src: &Path,
    dst: &Path,
    z: &str,
    na: &str,
    opt: &Opcje,
    tmp: &Path,
) -> Result<Vec<PathBuf>, Blad> {
    match sil {
        "pillow" => biblioteki::pillow_zamien(src, dst, na, opt),
        "ffmpeg" => ffmpeg::ffmpeg_zamien(src, dst, z, na, opt, tmp),
        "pdfium" => pdf::pdfium_zamien(src, dst, z, na, opt, tmp),
        "pikepdf" => biblioteki::pikepdf_zamien(src, dst, opt),
        "ghostscript" => pdf::gs_zamien(src, dst, z, na, opt, tmp),
        "qpdf" => pdf::qpdf_zamien(src, dst, z, na, opt, tmp),
        "pandoc" => dokumenty::pandoc_zamien(src, dst, z, na, opt, tmp),
        "chromium" => dokumenty::chromium_zamien(src, dst, z, na, opt, tmp),
        "libreoffice" => dokumenty::lo_zamien(src, dst, z, na, opt, tmp),
        _ => Err(Blad(format!("Nieznany silnik: {sil}"))),
    }
}

pub fn pillow_otwiera(fmt: &str) -> bool {
    biblioteki::pillow_otwiera(fmt)
}

pub fn silnik_pillow_dostepny() -> bool {
    biblioteki::pillow_dostepny()
}

pub fn obrazy_do_pdf(srcs: &[PathBuf], dst: &Path, opt: &Opcje) -> Result<(), Blad> {
    biblioteki::obrazy_do_pdf(srcs, dst, opt)
}

//! Silniki PDF: qpdf, pikepdf (przez qpdf), Ghostscript i PDFium (przez poppler-utils).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::formaty::{rdzen, strony_lista, sufiks, Opcje, MAX_STRON};
use super::narzedzia::{abspath, dolacz, mkdir_p, program, przenies, run, zapisz_tekst, Blad};

fn le_path_z_wpisow(pary: Vec<(i64, PathBuf)>, dst: &Path) -> Result<Vec<PathBuf>, Blad> {
    if pary.is_empty() {
        return Err(Blad(
            "Nie powstała żadna strona (PDF uszkodzony albo zaszyfrowany?).".to_owned(),
        ));
    }
    if pary.len() == 1 {
        let mut pary = pary;
        let (_, p) = pary.remove(0);
        przenies(&p, dst)?;
        return Ok(vec![dst.to_path_buf()]);
    }
    let max_nr = pary.iter().map(|(nr, _)| *nr).max().unwrap_or(0);
    let szer = 2usize.max(max_nr.to_string().len());
    let mut out = Vec::new();
    for (nr, p) in pary {
        let nazwa = format!(
            "{}-{:0szer$}{}",
            rdzen(dst),
            nr,
            sufiks(dst),
            szer = szer
        );
        let q = super::formaty::z_nazwa(dst, &nazwa)?;
        przenies(&p, &q)?;
        out.push(q);
    }
    Ok(out)
}

pub fn liczba_stron(pdf: &Path) -> Option<i64> {
    if program("qpdf").is_none() {
        return None;
    }
    let cmd = vec![
        "qpdf".to_owned(),
        "--show-npages".to_owned(),
        abspath(pdf).to_string_lossy().into_owned(),
    ];
    let r = super::narzedzia::proc(&cmd, Some(120.0), None, None).ok()?;
    if r.returncode != 0 && r.returncode != 3 {
        return None;
    }
    let t = jarvo_rdzen::system::py_strip(&r.stdout);
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
        t.parse::<i64>().ok()
    } else {
        None
    }
}

// --------------------------------------------------------------------------- qpdf

pub fn qpdf_dostepny() -> bool {
    program("qpdf").is_some()
}

pub fn qpdf_krawedzie() -> Vec<(String, String, f64)> {
    vec![("pdf".to_owned(), "pdf".to_owned(), 1.3)]
}

fn qpdf_opt(src: &Path, dst: &Path, jakosc: Option<i64>) -> Result<(), Blad> {
    let q = jakosc.unwrap_or(75);
    let cmd = vec![
        "qpdf".to_owned(),
        "--object-streams=generate".to_owned(),
        "--compression-level=9".to_owned(),
        "--recompress-flate".to_owned(),
        "--optimize-images".to_owned(),
        format!("--jpeg-quality={q}"),
        abspath(src).to_string_lossy().into_owned(),
        abspath(dst).to_string_lossy().into_owned(),
    ];
    run(&cmd, "qpdf", 1800, None, &[0, 3], None)?;
    Ok(())
}

pub fn qpdf_zamien(
    src: &Path,
    dst: &Path,
    _z: &str,
    _na: &str,
    opt: &Opcje,
    _tmp: &Path,
) -> Result<Vec<PathBuf>, Blad> {
    qpdf_opt(src, dst, opt.jakosc)?;
    Ok(vec![dst.to_path_buf()])
}

// --------------------------------------------------------------------------- pikepdf (przez qpdf)

pub fn pikepdf_dostepny() -> bool {
    qpdf_dostepny()
}

pub fn pikepdf_krawedzie() -> Vec<(String, String, f64)> {
    vec![("pdf".to_owned(), "pdf".to_owned(), 1.0)]
}

pub fn pikepdf_zamien(
    src: &Path,
    dst: &Path,
    _z: &str,
    _na: &str,
    opt: &Opcje,
    _tmp: &Path,
) -> Result<Vec<PathBuf>, Blad> {
    qpdf_opt(src, dst, opt.jakosc)?;
    Ok(vec![dst.to_path_buf()])
}

// --------------------------------------------------------------------------- Ghostscript

pub fn gs_dostepny() -> bool {
    program("gs").is_some()
}

pub fn gs_krawedzie() -> Vec<(String, String, f64)> {
    vec![
        ("pdf".to_owned(), "png".to_owned(), 1.5),
        ("pdf".to_owned(), "jpg".to_owned(), 1.5),
        ("pdf".to_owned(), "txt".to_owned(), 1.5),
        ("pdf".to_owned(), "pdf".to_owned(), 1.1),
    ]
}

pub fn gs_zamien(
    src: &Path,
    dst: &Path,
    _z: &str,
    na: &str,
    opt: &Opcje,
    tmp: &Path,
) -> Result<Vec<PathBuf>, Blad> {
    let gs: Vec<String> = ["gs", "-dSAFER", "-dBATCH", "-dNOPAUSE", "-dQUIET"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    if na == "txt" {
        let mut cmd = gs;
        cmd.extend([
            "-sDEVICE=txtwrite".to_owned(),
            format!("-sOutputFile={}", dst.to_string_lossy()),
            src.to_string_lossy().into_owned(),
        ]);
        run(&cmd, "Ghostscript", 600, None, &[0], None)?;
        return Ok(vec![dst.to_path_buf()]);
    }
    if na == "pdf" {
        let q = opt.jakosc.unwrap_or(75);
        let ust = if q <= 40 {
            "/screen"
        } else if q <= 80 {
            "/ebook"
        } else {
            "/printer"
        };
        let mut cmd = gs;
        cmd.extend([
            "-sDEVICE=pdfwrite".to_owned(),
            "-dCompatibilityLevel=1.6".to_owned(),
            format!("-dPDFSETTINGS={ust}"),
            format!("-sOutputFile={}", dst.to_string_lossy()),
            src.to_string_lossy().into_owned(),
        ]);
        run(&cmd, "Ghostscript", 1800, None, &[0], None)?;
        return Ok(vec![dst.to_path_buf()]);
    }
    let liczba = liczba_stron(src);
    let lista = strony_lista(opt.strony.as_deref(), liczba)?;
    if lista.is_none()
        && let Some(l) = liczba
        && l > MAX_STRON
    {
        return Err(Blad(format!(
            "PDF ma {l} stron: wybierz strony (--strony 1-20)."
        )));
    }
    let mut cmd = gs;
    if na == "png" {
        cmd.push("-sDEVICE=png16m".to_owned());
    } else {
        let q = opt.jakosc.filter(|&q| q != 0).unwrap_or(90);
        cmd.push("-sDEVICE=jpeg".to_owned());
        cmd.push(format!("-dJPEGQ={q}"));
    }
    cmd.push(format!("-r{}", opt.dpi.clamp(36, 600)));
    cmd.extend([
        "-dTextAlphaBits=4".to_owned(),
        "-dGraphicsAlphaBits=4".to_owned(),
    ]);
    if let Some(lista) = lista.as_ref().filter(|l| !l.is_empty()) {
        let s: Vec<String> = lista.iter().map(i64::to_string).collect();
        cmd.push(format!("-sPageList={}", s.join(",")));
    }
    let wyj = dolacz(tmp, &format!("gs-{}", rdzen(dst)));
    mkdir_p(&wyj)?;
    let wzor = dolacz(&wyj, &format!("s-%04d.{na}"));
    cmd.push(format!("-sOutputFile={}", wzor.to_string_lossy()));
    cmd.push(src.to_string_lossy().into_owned());
    run(&cmd, "Ghostscript", 1800, None, &[0], None)?;
    let mut pliki: Vec<PathBuf> = Vec::new();
    if let Ok(wpisy) = fs::read_dir(&wyj) {
        for wpis in wpisy.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa.starts_with("s-") && nazwa.ends_with(&format!(".{na}")) && wpis.path().is_file() {
                pliki.push(wpis.path());
            }
        }
    }
    pliki.sort();
    if pliki.is_empty() {
        return Err(Blad(
            "Ghostscript nie utworzył stron (PDF uszkodzony albo zaszyfrowany?).".to_owned(),
        ));
    }
    let numery: Vec<i64> = if let Some(lista) = lista.as_ref().filter(|l| l.len() == pliki.len()) {
        lista.clone()
    } else {
        (1..=pliki.len() as i64).collect()
    };
    let pary: Vec<(i64, PathBuf)> = numery.into_iter().zip(pliki).collect();
    le_path_z_wpisow(pary, dst)
}

// --------------------------------------------------------------------------- PDFium (poppler-utils)

pub fn pdfium_dostepny() -> bool {
    program("pdftoppm").is_some()
        && program("pdftotext").is_some()
        && program("pdfinfo").is_some()
}

pub fn pdfium_krawedzie() -> Vec<(String, String, f64)> {
    vec![
        ("pdf".to_owned(), "png".to_owned(), 1.0),
        ("pdf".to_owned(), "jpg".to_owned(), 1.0),
        ("pdf".to_owned(), "txt".to_owned(), 1.0),
    ]
}

fn pdfium_liczba_stron(pdf: &str) -> Result<i64, Blad> {
    let cmd = vec!["pdfinfo".to_owned(), pdf.to_owned()];
    let r = super::narzedzia::proc(&cmd, Some(120.0), None, None).map_err(|_| {
        Blad("Nie otworzę PDF (uszkodzony albo to nie PDF): nie uruchomię pdfinfo".to_owned())
    })?;
    if r.returncode != 0 {
        let wszystko = format!("{} {}", r.stderr, r.stdout).to_lowercase();
        if wszystko.contains("password") {
            return Err(Blad(
                "PDF jest zabezpieczony hasłem: zdejmij zabezpieczenie i spróbuj jeszcze raz."
                    .to_owned(),
            ));
        }
        let pierwsza = r
            .stderr
            .lines()
            .chain(r.stdout.lines())
            .find(|l| !jarvo_rdzen::system::py_strip(*l).is_empty())
            .unwrap_or("nieczytelny PDF");
        return Err(Blad(format!(
            "Nie otworzę PDF (uszkodzony albo to nie PDF): {}",
            jarvo_rdzen::system::py_strip(pierwsza)
        )));
    }
    for linia in r.stdout.lines() {
        if let Some(wartosc) = linia.strip_prefix("Pages:") {
            if let Ok(n) = jarvo_rdzen::system::py_strip(wartosc).parse::<i64>() {
                return Ok(n);
            }
        }
    }
    Err(Blad(
        "Nie otworzę PDF (uszkodzony albo to nie PDF): brak liczby stron".to_owned(),
    ))
}

fn pole_tekst<'a>(z: &'a Map<String, Value>, klucz: &str) -> Result<&'a str, Blad> {
    z.get(klucz)
        .and_then(Value::as_str)
        .ok_or_else(|| Blad(format!("PDFium: KeyError: '{klucz}'")))
}


fn zadanie_pdfium(z: &Map<String, Value>) -> Result<Value, Blad> {
    let pdf = pole_tekst(z, "pdf")?.to_owned();
    let liczba = pdfium_liczba_stron(&pdf)?;
    let strony = z.get("strony").and_then(Value::as_str);
    let lista = strony_lista(strony, Some(liczba))?;
    let rodzaj = pole_tekst(z, "rodzaj")?.to_owned();
    if rodzaj == "tekst" {
        let wyjscie = pole_tekst(z, "wyjscie")?.to_owned();
        let numery: Vec<i64> = lista
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| (1..=liczba).collect());
        let mut teksty: Vec<String> = Vec::new();
        for nr in numery {
            let cmd = vec![
                "pdftotext".to_owned(),
                "-enc".to_owned(),
                "UTF-8".to_owned(),
                "-f".to_owned(),
                nr.to_string(),
                "-l".to_owned(),
                nr.to_string(),
                pdf.clone(),
                "-".to_owned(),
            ];
            let r = run(&cmd, "PDFium", 300, None, &[0], None)?;
            let tekst = r
                .stdout
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            let tekst = tekst.trim_matches('\n').to_owned();
            teksty.push(tekst);
        }
        let wynik = format!("{}\n", teksty.join("\n\n"));
        zapisz_tekst(Path::new(&wyjscie), &wynik)?;
        let mut mapa = Map::new();
        mapa.insert("liczba".to_owned(), Value::from(liczba));
        mapa.insert(
            "pliki".to_owned(),
            Value::Array(vec![Value::Array(vec![
                Value::from(0),
                Value::String(wyjscie),
            ])]),
        );
        return Ok(Value::Object(mapa));
    }
    if lista.is_none() && liczba > MAX_STRON {
        return Err(Blad(format!(
            "PDF ma {liczba} stron: wybierz strony (--strony 1-20)."
        )));
    }
    let dpi = z
        .get("dpi")
        .and_then(Value::as_f64)
        .filter(|&d| d != 0.0)
        .unwrap_or(150.0)
        .clamp(36.0, 600.0);
    let jakosc = z
        .get("jakosc")
        .and_then(Value::as_i64)
        .filter(|&q| q != 0)
        .unwrap_or(90);
    let katalog = pole_tekst(z, "katalog")?.to_owned();
    let na = pole_tekst(z, "na")?.to_owned();
    let numery: Vec<i64> = lista
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| (1..=liczba).collect());
    let mut pliki: Vec<Value> = Vec::new();
    let katalog_path = Path::new(&katalog);
    for nr in numery {
        let prefix = dolacz(katalog_path, &format!("s-{nr:04}"));
        let mut cmd = vec!["pdftoppm".to_owned()];
        if na == "jpg" {
            cmd.extend([
                "-jpeg".to_owned(),
                "-jpegopt".to_owned(),
                format!("quality={jakosc}"),
            ]);
        } else {
            cmd.push("-png".to_owned());
        }
        cmd.extend([
            "-r".to_owned(),
            format!("{dpi}"),
            "-f".to_owned(),
            nr.to_string(),
            "-l".to_owned(),
            nr.to_string(),
            "-singlefile".to_owned(),
            pdf.clone(),
            prefix.to_string_lossy().into_owned(),
        ]);
        run(&cmd, "PDFium", 600, None, &[0], None)?;
        let cel = dolacz(katalog_path, &format!("s-{nr:04}.{na}"));
        if !cel.is_file() {
            return Err(Blad(format!(
                "Nie zapiszę strony jako {}.",
                na.to_uppercase()
            )));
        }
        pliki.push(Value::Array(vec![
            Value::from(nr),
            Value::String(cel.to_string_lossy().into_owned()),
        ]));
    }
    let mut mapa = Map::new();
    mapa.insert("liczba".to_owned(), Value::from(liczba));
    mapa.insert("pliki".to_owned(), Value::Array(pliki));
    Ok(Value::Object(mapa))
}

pub fn wykonaj_pdfium(z: &Value) -> Value {
    let Some(mapa) = z.as_object() else {
        let mut out = Map::new();
        out.insert(
            "blad".to_owned(),
            Value::String("PDFium: TypeError: zadanie musi być obiektem JSON".to_owned()),
        );
        return Value::Object(out);
    };
    match zadanie_pdfium(mapa) {
        Ok(v) => v,
        Err(e) => {
            let mut out = Map::new();
            out.insert("blad".to_owned(), Value::String(e.0));
            Value::Object(out)
        }
    }
}

pub fn pdfium_zamien(
    src: &Path,
    dst: &Path,
    _z: &str,
    na: &str,
    opt: &Opcje,
    tmp: &Path,
) -> Result<Vec<PathBuf>, Blad> {
    if na == "txt" {
        let mut zadanie = Map::new();
        zadanie.insert("rodzaj".to_owned(), Value::String("tekst".to_owned()));
        zadanie.insert(
            "pdf".to_owned(),
            Value::String(abspath(src).to_string_lossy().into_owned()),
        );
        zadanie.insert(
            "strony".to_owned(),
            opt.strony
                .as_ref()
                .map_or(Value::Null, |s| Value::String(s.clone())),
        );
        zadanie.insert(
            "wyjscie".to_owned(),
            Value::String(abspath(dst).to_string_lossy().into_owned()),
        );
        let wynik = wykonaj_pdfium(&Value::Object(zadanie));
        if let Some(blad) = wynik.get("blad").and_then(Value::as_str) {
            return Err(Blad(blad.to_owned()));
        }
        return Ok(vec![dst.to_path_buf()]);
    }
    let wyj = dolacz(tmp, &format!("pdfium-{}", rdzen(dst)));
    mkdir_p(&wyj)?;
    let mut zadanie = Map::new();
    zadanie.insert("rodzaj".to_owned(), Value::String("strony".to_owned()));
    zadanie.insert(
        "pdf".to_owned(),
        Value::String(abspath(src).to_string_lossy().into_owned()),
    );
    zadanie.insert(
        "strony".to_owned(),
        opt.strony
            .as_ref()
            .map_or(Value::Null, |s| Value::String(s.clone())),
    );
    zadanie.insert(
        "katalog".to_owned(),
        Value::String(wyj.to_string_lossy().into_owned()),
    );
    zadanie.insert("na".to_owned(), Value::String(na.to_owned()));
    zadanie.insert("dpi".to_owned(), Value::from(opt.dpi));
    zadanie.insert(
        "jakosc".to_owned(),
        Value::from(opt.jakosc.filter(|&q| q != 0).unwrap_or(90)),
    );
    let wynik = wykonaj_pdfium(&Value::Object(zadanie));
    if let Some(blad) = wynik.get("blad").and_then(Value::as_str) {
        return Err(Blad(blad.to_owned()));
    }
    let mut pary: Vec<(i64, PathBuf)> = Vec::new();
    if let Some(lista) = wynik.get("pliki").and_then(Value::as_array) {
        for para in lista {
            if let Some(arr) = para.as_array()
                && arr.len() >= 2
            {
                let nr = arr[0].as_i64().unwrap_or(0);
                let p = arr[1].as_str().unwrap_or("");
                pary.push((nr, PathBuf::from(p)));
            }
        }
    }
    le_path_z_wpisow(pary, dst)
}

pub fn wykonaj_pikepdf(z: &Value) -> Value {
    let Some(mapa) = z.as_object() else {
        let mut out = Map::new();
        out.insert(
            "blad".to_owned(),
            Value::String("pikepdf: TypeError: zadanie musi być obiektem JSON".to_owned()),
        );
        return Value::Object(out);
    };
    let pdf = mapa.get("pdf").and_then(Value::as_str).unwrap_or("");
    let wyjscie = mapa.get("wyjscie").and_then(Value::as_str).unwrap_or("");
    let jakosc = mapa.get("jakosc").and_then(Value::as_i64);
    if !qpdf_dostepny() {
        let mut out = Map::new();
        out.insert(
            "blad".to_owned(),
            Value::String("pikepdf: nie zmniejszę tego PDF (brak qpdf)".to_owned()),
        );
        return Value::Object(out);
    }
    match qpdf_opt(Path::new(pdf), Path::new(wyjscie), jakosc) {
        Ok(()) => {
            let mut out = Map::new();
            out.insert("obrazy".to_owned(), Value::from(0));
            Value::Object(out)
        }
        Err(e) => {
            let mut out = Map::new();
            out.insert(
                "blad".to_owned(),
                Value::String(format!("pikepdf: nie zmniejszę tego PDF ({})", e.0)),
            );
            Value::Object(out)
        }
    }
}


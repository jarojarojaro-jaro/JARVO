//! Silniki dokumentów: pandoc, Chromium (HTML → PDF, SVG → PNG) i LibreOffice.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::formaty::{nazwa_pliku, rdzen, Opcje};
use super::narzedzia::{
    as_uri, bez_piaskownicy, chromium, dolacz, linux, mkdir_p, os_pathsep, poczatek, przenies,
    quote_url, realpath, rodzic, run, soffice, unquote_url, usun_plik, TempDir, Blad,
    PIASKOWNICA_BLAD,
};
use super::svg::{wymiary_zrzutu, PNG};

const PANDOC_CZYTA: &[(&str, &str)] = &[
    ("md", "markdown"),
    ("html", "html"),
    ("docx", "docx"),
    ("odt", "odt"),
    ("epub", "epub"),
    ("rtf", "rtf"),
    ("txt", "markdown+hard_line_breaks"),
];
const PANDOC_PISZE: &[(&str, &str)] = &[
    ("md", "gfm"),
    ("html", "html5"),
    ("docx", "docx"),
    ("odt", "odt"),
    ("epub", "epub3"),
    ("rtf", "rtf"),
    ("txt", "plain"),
];
const PANDOC_MEDIA: &[&str] = &["docx", "odt", "epub"];
const STYL: &str = r#"<style>
body{font-family:Inter,"DejaVu Sans",sans-serif;font-size:11pt;line-height:1.5;max-width:780px;margin:32px auto;
padding:0 16px;color:#111}h1,h2,h3{line-height:1.2}table{border-collapse:collapse}td,th{border:1px solid #ccc;
padding:4px 8px}code,pre{font-family:"DejaVu Sans Mono",monospace;font-size:9.5pt}img{max-width:100%}
</style>"#;
const FILTR_LUA: &str = r#"local function zly(s)
  if s:match("^data:") then return false end
  return s:match("^%a[%w+.-]*:") or s:sub(1, 1) == "/" or s:sub(1, 1) == "\\" or s:match("%.%.")
end

function Image(el)
  if zly(el.src) then return pandoc.Str("") end
  return el
end

local function surowy(el)
  if not el.format:match("html") then return el end
  local t = el.text
  for war in t:gmatch("[%w:-]+%s*=%s*[\"']([^\"']*)[\"']") do
    if zly(war) then return {} end
  end
  for war in t:gmatch("[%w:-]+%s*=%s*([^\"'%s>]+)") do
    if zly(war) then return {} end
  end
  for war in t:gmatch("url%(%s*[\"']?([^\"')]+)") do
    if zly(war) then return {} end
  end
  return el
end
RawInline = surowy
RawBlock = surowy
"#;


pub(crate) fn pandoc_dostepny() -> bool {
    super::narzedzia::program("pandoc").is_some()
}

pub(crate) fn pandoc_krawedzie() -> Vec<(String, String, f64)> {
    let mut k = Vec::new();
    for (a, _) in PANDOC_CZYTA {
        for (b, _) in PANDOC_PISZE {
            if a != b {
                k.push(((*a).to_owned(), (*b).to_owned(), 1.0));
            }
        }
    }
    k
}

fn pandoc_polecenie(
    src: &Path,
    dst: &Path,
    z: &str,
    na: &str,
    opt: &Opcje,
    filtr: &Path,
    dane: Option<&Path>,
) -> Vec<String> {
    let rodzic_src = rodzic(src);
    let drugi = opt.zasoby.clone().unwrap_or_else(|| rodzic_src.clone());
    let mut zasoby_lista: Vec<String> = Vec::new();
    for x in [&rodzic_src, &drugi] {
        let r = realpath(x);
        let s = r.to_string_lossy().into_owned();
        if !zasoby_lista.contains(&s) {
            zasoby_lista.push(s);
        }
    }
    let sep = os_pathsep().to_string();
    let zasoby = zasoby_lista.join(sep.as_str());
    let mut cmd: Vec<String> = vec![
        "pandoc".to_owned(),
        "-f".to_owned(),
        PANDOC_CZYTA
            .iter()
            .find(|(f, _)| *f == z)
            .map_or(z, |(_, v)| *v)
            .to_owned(),
        "-t".to_owned(),
        PANDOC_PISZE
            .iter()
            .find(|(f, _)| *f == na)
            .map_or(na, |(_, v)| *v)
            .to_owned(),
        "-s".to_owned(),
        "--lua-filter".to_owned(),
        filtr.to_string_lossy().into_owned(),
        format!("--resource-path={zasoby}"),
        "--metadata".to_owned(),
        format!("pagetitle={}", rdzen(src)),
    ];
    if let Some(dane) = dane {
        cmd.push(format!("--data-dir={}", dane.to_string_lossy()));
    }
    if PANDOC_MEDIA.contains(&z) && matches!(na, "html" | "md") {
        cmd.push(format!("--extract-media={}-media", rdzen(dst)));
    }
    cmd.push("-o".to_owned());
    cmd.push(realpath(dst).to_string_lossy().into_owned());
    cmd.push(realpath(src).to_string_lossy().into_owned());
    cmd
}

pub(crate) fn pandoc_zamien(
    src: &Path,
    dst: &Path,
    z: &str,
    na: &str,
    opt: &Opcje,
    tmp: &Path,
) -> Result<Vec<PathBuf>, Blad> {
    let filtr = dolacz(tmp, "bezpieczne-obrazki.lua");
    super::narzedzia::zapisz_tekst(&filtr, FILTR_LUA)?;
    let dane = dolacz(tmp, "pandoc-dane");
    mkdir_p(&dane)?;
    let cmd = pandoc_polecenie(src, dst, z, na, opt, &filtr, Some(&dane));
    run(&cmd, "pandoc", 600, Some(&rodzic(dst)), &[0], None)?;
    if na == "html" {
        let t = super::narzedzia::czytaj_tekst_lossy(dst)?;
        let nowy = if let Some(pos) = t.find("</head>") {
            format!("{}{}{}", &t[..pos], STYL, &t[pos..])
        } else {
            t
        };
        super::narzedzia::zapisz_tekst(dst, &nowy)?;
    }
    Ok(vec![dst.to_path_buf()])
}

// --------------------------------------------------------------------------- Chromium

struct Serwer {
    adres: String,
    stop: Arc<AtomicBool>,
    watek: Option<JoinHandle<()>>,
}

fn typ_mime(sciezka: &Path) -> &'static str {
    let rozszerzenie = sciezka
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase);
    match rozszerzenie.as_deref() {
        Some("svg") => "image/svg+xml",
        Some("html") | Some("htm") => "text/html",
        Some("css") => "text/css",
        Some("js") => "text/javascript",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("txt") => "text/plain",
        _ => "application/octet-stream",
    }
}

fn obsluz(mut strumien: TcpStream, strona: PathBuf, korzenie: Vec<PathBuf>) {
    let _ = strumien.set_read_timeout(Some(Duration::from_secs(5)));
    let mut bufor = Vec::new();
    let mut tmp = [0u8; 4096];
    while bufor.len() < 65536 {
        match strumien.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                bufor.extend_from_slice(&tmp[..n]);
                if bufor.windows(4).any(|w| w == &b"\r\n\r\n"[..])
                    || bufor.windows(2).any(|w| w == &b"\n\n"[..])
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let tekst = String::from_utf8_lossy(&bufor);
    let pierwsza = tekst.lines().next().unwrap_or("");
    let mut czesci = pierwsza.split_whitespace();
    let metoda = czesci.next().unwrap_or("");
    let sciezka_url = czesci.next().unwrap_or("");
    if metoda != "GET" && metoda != "HEAD" {
        let _ = strumien.write_all(b"HTTP/1.0 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let bez_query = sciezka_url.split('?').next().unwrap_or("");
    let rel = unquote_url(bez_query).trim_start_matches('/').to_owned();
    let cel = if rel == "__strona.html" {
        Some(strona)
    } else {
        let mut znaleziony: Option<PathBuf> = None;
        for root in &korzenie {
            let kandydat = jarvo_fundament::sciezka::zlacz(root, rel.as_str());
            let cel = realpath(&kandydat);
            if cel.starts_with(root.as_path()) && cel.is_file() {
                znaleziony = Some(cel);
                break;
            }
        }
        znaleziony
    };
    let Some(cel) = cel else {
        let cialo = b"Not Found";
        let _ = strumien.write_all(
            format!(
                "HTTP/1.0 404 Not Found\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                cialo.len()
            )
            .as_bytes(),
        );
        let _ = strumien.write_all(cialo);
        return;
    };
    let Ok(dane) = fs::read(&cel) else {
        let _ = strumien.write_all(b"HTTP/1.0 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    };
    let mime = typ_mime(&cel);
    let naglowek = format!(
        "HTTP/1.0 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        dane.len()
    );
    let _ = strumien.write_all(naglowek.as_bytes());
    if metoda != "HEAD" {
        let _ = strumien.write_all(&dane);
    }
    let _ = strumien.flush();
}

fn serwer_start(strona: PathBuf, korzenie: Vec<PathBuf>) -> Result<Serwer, Blad> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| Blad(dw!("nie uruchomię serwera druku: {e}", "cannot start the print server: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| Blad(dw!("nie uruchomię serwera druku: {e}", "cannot start the print server: {e}")))?
        .port();
    listener
        .set_nonblocking(true)
        .map_err(|e| Blad(dw!("nie uruchomię serwera druku: {e}", "cannot start the print server: {e}")))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_watek = Arc::clone(&stop);
    let watek = thread::spawn(move || {
        while !stop_watek.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((strumien, _)) => {
                    // Windows i macOS: połączenie dziedziczy po nasłuchu tryb bez czekania
                    let _ = strumien.set_nonblocking(false);
                    let strona = strona.clone();
                    let korzenie = korzenie.clone();
                    thread::spawn(move || obsluz(strumien, strona, korzenie));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(2));
                }
                Err(_) => break,
            }
        }
    });
    Ok(Serwer {
        adres: format!("http://127.0.0.1:{port}/__strona.html"),
        stop,
        watek: Some(watek),
    })
}

impl Drop for Serwer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(w) = self.watek.take() {
            let _ = w.join();
        }
    }
}

fn z_serwerem<F>(strona: PathBuf, korzenie: Vec<PathBuf>, mut wykonaj: F) -> Result<(), Blad>
where
    F: FnMut(&str, bool) -> Result<(), Blad>,
{
    let serwer = serwer_start(strona, korzenie)?;
    let adres = serwer.adres.clone();
    let mut bez = bez_piaskownicy();
    loop {
        match wykonaj(&adres, bez) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if bez || !linux() || !PIASKOWNICA_BLAD.is_match(&e.0) {
                    return Err(e);
                }
                bez = true;
            }
        }
    }
}

pub(crate) fn chromium_dostepny() -> bool {
    chromium().is_some()
}

pub(crate) fn chromium_krawedzie() -> Vec<(String, String, f64)> {
    vec![
        ("html".to_owned(), "pdf".to_owned(), 1.0),
        ("svg".to_owned(), "png".to_owned(), 1.0),
    ]
}

fn chromium_wspolne(profil: &str, bez: bool) -> Vec<String> {
    let mut out = vec![
        chromium().unwrap_or_else(|| "chromium".to_owned()),
        "--headless".to_owned(),
    ];
    if bez {
        out.push("--no-sandbox".to_owned());
    }
    out.extend([
        "--disable-gpu".to_owned(),
        "--disable-extensions".to_owned(),
        "--no-first-run".to_owned(),
        format!("--user-data-dir={profil}"),
        "--proxy-server=127.0.0.1:9".to_owned(),
    ]);
    out
}

fn polecenie_pdf(dst: &Path, adres: &str, profil: &str, bez: bool) -> Vec<String> {
    let mut out = chromium_wspolne(profil, bez);
    out.extend([
        "--no-pdf-header-footer".to_owned(),
        "--virtual-time-budget=5000".to_owned(),
        format!("--print-to-pdf={}", realpath(dst).to_string_lossy()),
        adres.to_owned(),
    ]);
    out
}

fn polecenie_zrzut(
    dst: &Path,
    adres: &str,
    profil: &str,
    bez: bool,
    w: i64,
    h: i64,
) -> Vec<String> {
    let mut out = chromium_wspolne(profil, bez);
    out.extend([
        "--hide-scrollbars".to_owned(),
        "--force-device-scale-factor=1".to_owned(),
        "--default-background-color=00000000".to_owned(),
        format!("--window-size={w},{h}"),
        "--virtual-time-budget=5000".to_owned(),
        format!("--screenshot={}", realpath(dst).to_string_lossy()),
        adres.to_owned(),
    ]);
    out
}

fn drukuj(dst: &Path, adres: &str, bez: bool) -> Result<(), Blad> {
    let profil = TempDir::nowy("konwertuj-chrome-")
        .map_err(|e| Blad(dw!("nie utworzę katalogu tymczasowego: {e}", "cannot create a temporary folder: {e}")))?;
    let profil_tekst = profil.sciezka().to_string_lossy().into_owned();
    let cmd = polecenie_pdf(dst, adres, &profil_tekst, bez);
    run(&cmd, "Chromium", 300, None, &[0], None)?;
    Ok(())
}

fn zrzut(dst: &Path, adres: &str, bez: bool, w: i64, h: i64) -> Result<(), Blad> {
    let profil = TempDir::nowy("konwertuj-chrome-")
        .map_err(|e| Blad(dw!("nie utworzę katalogu tymczasowego: {e}", "cannot create a temporary folder: {e}")))?;
    let profil_tekst = profil.sciezka().to_string_lossy().into_owned();
    let cmd = polecenie_zrzut(dst, adres, &profil_tekst, bez, w, h);
    run(&cmd, "Chromium", 300, None, &[0], None)?;
    Ok(())
}

pub(crate) fn chromium_zamien(
    src: &Path,
    dst: &Path,
    z: &str,
    _na: &str,
    opt: &Opcje,
    tmp: &Path,
) -> Result<Vec<PathBuf>, Blad> {
    if z == "svg" {
        let (w, h) = wymiary_zrzutu(src, opt)?;
        let strona = dolacz(tmp, &format!("svg-{}.html", rdzen(dst)));
        let nazwa_bazowa = nazwa_pliku(src);
        let nazwa = quote_url(&nazwa_bazowa);
        let html = format!(
            "<!doctype html><meta charset=\"utf-8\"><style>html,body{{margin:0;padding:0;background:transparent;overflow:hidden}}img{{display:block;width:{w}px;height:{h}px}}</style><img alt=\"\" src=\"/{nazwa}\">"
        );
        super::narzedzia::zapisz_tekst(&strona, &html)?;
        z_serwerem(
            realpath(&strona),
            vec![realpath(&rodzic(src))],
            |adres, bez| zrzut(dst, adres, bez, w, h),
        )?;
        if poczatek(dst, 8).as_slice() != PNG {
            usun_plik(dst);
            return Err(Blad(dw!("Chromium nie utworzył PNG z tego SVG.", "Chromium did not create a PNG from this SVG.")));
        }
        return Ok(vec![dst.to_path_buf()]);
    }
    let rodzic_src = rodzic(src);
    let drugi = opt.zasoby.clone().unwrap_or_else(|| rodzic_src.clone());
    let mut korzenie: Vec<PathBuf> = Vec::new();
    for x in [&rodzic_src, &drugi] {
        let r = realpath(x);
        if !korzenie.contains(&r) {
            korzenie.push(r);
        }
    }
    z_serwerem(realpath(src), korzenie, |adres, bez| drukuj(dst, adres, bez))?;
    if !dst.exists() || fs::metadata(dst).map_or(0, |m| m.len()) == 0 {
        return Err(Blad(dw!("Chromium nie utworzył PDF.", "Chromium did not create a PDF.")));
    }
    Ok(vec![dst.to_path_buf()])
}

// --------------------------------------------------------------------------- LibreOffice

const LO_TEKST: &[&str] = &["doc", "docx", "odt", "rtf"];
const LO_ARKUSZ: &[&str] = &["xls", "xlsx", "ods", "csv"];
const LO_SLAJDY: &[&str] = &["ppt", "pptx", "odp"];
const LO_WYJ_TEKST: &[&str] = &["pdf", "docx", "odt", "rtf"];
const LO_WYJ_ARKUSZ: &[&str] = &["pdf", "xlsx", "ods", "csv"];
const LO_WYJ_SLAJDY: &[&str] = &["pdf", "pptx", "odp"];

pub(crate) fn lo_dostepny() -> bool {
    soffice().is_some()
}

pub(crate) fn lo_krawedzie() -> Vec<(String, String, f64)> {
    let mut k = Vec::new();
    for (grupa, wyj) in [
        (LO_TEKST, LO_WYJ_TEKST),
        (LO_ARKUSZ, LO_WYJ_ARKUSZ),
        (LO_SLAJDY, LO_WYJ_SLAJDY),
    ] {
        for a in grupa {
            for b in wyj {
                if a != b {
                    k.push(((*a).to_owned(), (*b).to_owned(), 0.9));
                }
            }
        }
    }
    k
}

pub(crate) fn lo_zamien(
    src: &Path,
    dst: &Path,
    z: &str,
    na: &str,
    _opt: &Opcje,
    tmp: &Path,
) -> Result<Vec<PathBuf>, Blad> {
    let wyj = dolacz(tmp, &format!("lo-{}", rdzen(dst)));
    mkdir_p(&wyj)?;
    let profil = dolacz(tmp, "lo-profil");
    let filtr = if na == "csv" {
        "csv:Text - txt - csv (StarCalc):44,34,76,1"
    } else {
        na
    };
    let mut cmd = vec![
        soffice().unwrap_or_else(|| "soffice".to_owned()),
        format!("-env:UserInstallation={}", as_uri(&profil)),
        "--headless".to_owned(),
        "--norestore".to_owned(),
    ];
    if z == "csv" {
        cmd.push("--infilter=CSV:44,34,76,1".to_owned());
    }
    cmd.extend([
        "--convert-to".to_owned(),
        filtr.to_owned(),
        "--outdir".to_owned(),
        wyj.to_string_lossy().into_owned(),
        src.to_string_lossy().into_owned(),
    ]);
    run(&cmd, "LibreOffice", 600, None, &[0], None)?;
    let gotowe = dolacz(&wyj, &format!("{}.{na}", rdzen(src)));
    if !gotowe.exists() {
        return Err(Blad(dw!(
            "LibreOffice nie utworzył {} z {}.", "LibreOffice did not create {} from {}.",
            na.to_uppercase(),
            nazwa_pliku(src)
        )));
    }
    przenies(&gotowe, dst)?;
    Ok(vec![dst.to_path_buf()])
}

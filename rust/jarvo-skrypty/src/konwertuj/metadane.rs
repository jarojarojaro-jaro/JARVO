//! Metadane plików: odczyt przez exiftool albo XML w pakietach Office/ODF, usuwanie i kontrola.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Instant;

use regex::bytes::Regex as BytesRegex;
use regex::Regex;

use jarvo_fundament::wzor_py::wzor_py;
use serde_json::{Map, Value};

use super::formaty::{
    format_info, format_pliku, norm, rdzen, sufiks, wolna_sciezka, AUDIO, FF_BEZ_METADANYCH, WIDEO,
};
use super::narzedzia::{
    abspath, as_posix, dolacz, mkdir_p, program, przenies, py_round2, rodzic, run,
    usun_plik, zamien_plik, zapisz_dane, TempDir, Blad,
};
use jarvo_fundament::system::py_strip;
use super::zip::{parsuj_xml, zbuduj_zip, ArchiwumZip, Element, WpisDoZapisu};

const FOTO_META: &[&str] = &["jpg", "png", "webp", "heic", "avif", "tiff", "gif"];
const PAKIETY: &[&str] = &["docx", "xlsx", "pptx", "odt", "ods", "odp"];
const MAX_XML: u64 = 8 << 20;

static BEZ_KONTROLI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(System|File|Composite|ExifTool|ICC.*)$").unwrap());
static DATA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{4})[:-](\d\d)[:-](\d\d)(?:[ T](\d\d):(\d\d))?").unwrap());
static SPACJE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"\s+")).unwrap());

const WRAZLIWE: &[(&str, &str, &str)] = &[
    (
        "miejsce",
        "miejsce (GPS)",
        r"GPS\w*|\w*Location\w*|\w*Coordinates|\w*ISO6709|City|Country\w*|State|Province-State|Sub-?location",
    ),
    (
        "urzadzenie",
        "telefon albo aparat",
        r"Make|Model|LensMake|LensModel|LensInfo|LensID|Software|HostComputer|CameraModelName|UniqueCameraModel|Android\w+|\w*SerialNumber\w*",
    ),
    (
        "czas",
        "data i godzina",
        r"DateTimeOriginal|CreateDate|CreationDate|CreationTime|ModifyDate|DateTimeDigitized|DateCreated|DateTimeCreated|DigitalCreation\w+|TimeCreated|MetadataDate|DateTime|SubSec\w+|OffsetTime\w*|Track(Create|Modify)Date|Media(Create|Modify)Date|ContentCreateDate|RecordingTime|Date|LastPrinted|PrintDate",
    ),
    (
        "firma",
        "firma, program albo szablon",
        r"Company|Manager|Application|AppVersion|Template|CreatorTool|Generator|HyperlinkBase",
    ),
    (
        "historia",
        "historia zmian (wersje, czas edycji)",
        r"RevisionNumber|TotalEditTime|EditingCycles|EditingDuration",
    ),
    (
        "osoba",
        "autor albo właściciel",
        r"Artist|Author|Creator|InitialCreator|PrintedBy|Creator(Address|City|Country|WorkEmail|WorkTelephone|WorkURL)|By-line|Copyright|CopyrightNotice|Rights|OwnerName|CameraOwnerName|XPAuthor|LastModifiedBy|Credit|Publisher|PersonInImage|Region(Name|PersonDisplayName)|AlbumArtist|Composer|Performer|Band|Writer-Editor|Director|Producer",
    ),
    (
        "opis",
        "opis, tytuł albo komentarz",
        r"ImageDescription|Description|Title|Subject|Keywords|Comment|UserComment|XP(Comment|Keywords|Subject|Title)|Caption-Abstract|Headline|Label|Album|ObjectName|SpecialInstructions|Notes|Lyrics\w*",
    ),
    (
        "identyfikator",
        "identyfikatory zdjęcia",
        r"\w*(UUID|UniqueID|DocumentID|InstanceID|ContentIdentifier|RequestID)\w*",
    ),
    (
        "miniatura",
        "miniatura w środku pliku",
        r"Thumbnail\w*|PreviewImage\w*|OtherImage\w*|MPImage\d*|CoverArt|Picture",
    ),
    ("wlasne", "własne pola dokumentu", r"(?!)"),
];

static WZORY_WRAZLIWE: LazyLock<Vec<(&'static str, &'static str, Regex)>> = LazyLock::new(|| {
    WRAZLIWE
        .iter()
        .filter(|(k, _, _)| *k != "wlasne")
        .map(|(k, o, w)| {
            (
                *k,
                *o,
                Regex::new(&wzor_py(&format!(r"^(?:{w})$"))).expect("wzór wrażliwych metadanych"),
            )
        })
        .collect()
});

const TRESC_Z_NAZWISKAMI: &[(&str, &str, &str)] = &[
    (
        r"^(word/comments\w*\.xml|xl/comments\d*\.xml|xl/threadedComments/.+|ppt/comments/.+|ppt/commentAuthors\.xml)$",
        r"<([A-Za-z0-9_]+:)?(comment|threadedComment|cm|cmAuthor)[ >]",
        "komentarze z nazwiskami autorów",
    ),
    (
        r"^word/document\.xml$",
        r"<w:(ins|del) ",
        "śledzone zmiany z nazwiskami autorów",
    ),
    (
        r"^content\.xml$",
        r"<office:annotation[ >]",
        "komentarze z nazwiskami autorów",
    ),
    (
        r"^content\.xml$",
        r"<text:changed-region[ >]",
        "śledzone zmiany z nazwiskami autorów",
    ),
];

static TRESC_WZORY: LazyLock<Vec<(Regex, BytesRegex, &'static str)>> = LazyLock::new(|| {
    TRESC_Z_NAZWISKAMI
        .iter()
        .map(|&(nazwa, wzor, opis)| {
            (
                Regex::new(&wzor_py(nazwa)).expect("wzór nazwy części"),
                BytesRegex::new(wzor).expect("wzór treści"),
                opis,
            )
        })
        .collect()
});

static WERSJA_ODF: LazyLock<BytesRegex> =
    LazyLock::new(|| BytesRegex::new(r#"office:version="([0-9.]+)""#).unwrap());

fn jest_foto(z: &str) -> bool {
    FOTO_META.contains(&z)
}

fn jest_pakiet(z: &str) -> bool {
    PAKIETY.contains(&z)
}

fn jest_wideo(z: &str) -> bool {
    WIDEO.contains(&z)
}

fn jest_audio(z: &str) -> bool {
    AUDIO.contains(&z)
}

fn zero_data(v: &Value) -> bool {
    let s = jarvo_fundament::json::tekst_pythona(v);
    !s.chars().any(|c| ('1'..='9').contains(&c))
}

fn tekst(v: &Value, n: usize) -> String {
    let surowy = match v {
        Value::Array(a) => a
            .iter()
            .map(jarvo_fundament::json::tekst_pythona)
            .collect::<Vec<_>>()
            .join(", "),
        inne => jarvo_fundament::json::tekst_pythona(inne),
    };
    let t = SPACJE.replace_all(&surowy, " ");
    let t = py_strip(t.as_ref()).to_owned();
    let dlugosc = t.chars().count();
    if dlugosc <= n {
        t
    } else {
        let mut out: String = t.chars().take(n.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn exiftool(argumenty: &[String], timeout: i64) -> Result<super::narzedzia::WynikProcesu, Blad> {
    if argumenty.iter().any(|a| a.contains('\n') || a.contains('\r')) {
        return Err(Blad(dw!("exiftool: nazwa pliku ze znakiem końca linii", "exiftool: a file name with a line break")));
    }
    let mut linie: Vec<&str> = vec!["-charset", "filename=utf8"];
    linie.extend(argumenty.iter().map(String::as_str));
    let wejscie = format!("{}\n", linie.join("\n"));
    run(
        &[
            "exiftool".to_owned(),
            "-@".to_owned(),
            "-".to_owned(),
        ],
        "exiftool",
        timeout,
        None,
        &[0],
        Some(&wejscie),
    )
}

fn exiftool_json(p: &Path) -> Result<Map<String, Value>, Blad> {
    let argumenty = vec![
        "-j".to_owned(),
        "-G1".to_owned(),
        "-a".to_owned(),
        "-s".to_owned(),
        "-n".to_owned(),
        "-m".to_owned(),
        "-api".to_owned(),
        "LargeFileSupport=1".to_owned(),
        abspath(p).to_string_lossy().into_owned(),
    ];
    let r = exiftool(&argumenty, 600)?;
    let tekst = if r.stdout.is_empty() {
        "[]"
    } else {
        r.stdout.as_str()
    };
    let dane: Value = serde_json::from_str(tekst).map_err(|_| Blad(dw!("exiftool: nieczytelny wynik", "exiftool: unreadable result")))?;
    if let Some(arr) = dane.as_array()
        && let Some(pierwszy) = arr.first()
            && let Some(m) = pierwszy.as_object()
        {
            return Ok(m.clone());
        }
    Ok(Map::new())
}

const CZESCI_META: &[&str] = &["docProps/core.xml", "docProps/app.xml", "docProps/custom.xml", "meta.xml"];
const TYPY_META: &[(&str, &str)] = &[
    ("application/vnd.openxmlformats-package.core-properties+xml", "docProps/core.xml"),
    ("application/vnd.openxmlformats-officedocument.extended-properties+xml", "docProps/app.xml"),
    ("application/vnd.openxmlformats-officedocument.custom-properties+xml", "docProps/custom.xml"),
];
const TYPY_CZESCI: &str = "[Content_Types].xml";

/// Która część metadanych (`CZESCI_META`) leży pod nazwą `nazwa`. OOXML wskazuje je typem w `[Content_Types].xml`
/// i może je trzymać gdziekolwiek, np. .NET w `package/services/metadata/core-properties/*.psmdcp`.
fn czesc_metadanych(nazwa: &str, typy: Option<&Element>) -> Option<&'static str> {
    if let Some(stala) = CZESCI_META.iter().find(|c| **c == nazwa) {
        return Some(stala);
    }
    let wpisy = &typy?.dzieci;
    let rozszerzenie = nazwa.rsplit_once('.').map_or("", |(_, r)| r);
    let pasuje = |e: &&Element, znacznik: &str, atrybut: &str, wart: &str| {
        e.nazwa == znacznik
            && e.atrybut(atrybut)
                .is_some_and(|a| a.trim_start_matches('/').eq_ignore_ascii_case(wart))
    };
    let typ = wpisy
        .iter()
        .find(|e| pasuje(e, "Override", "PartName", nazwa))
        .or_else(|| wpisy.iter().find(|e| pasuje(e, "Default", "Extension", rozszerzenie)))?
        .atrybut("ContentType")?;
    TYPY_META.iter().find(|(t, _)| t.eq_ignore_ascii_case(typ)).map(|(_, c)| *c)
}

fn nazwa_xml(loc: &str) -> String {
    match loc {
        "creator" => "Creator".to_owned(),
        "lastModifiedBy" => "LastModifiedBy".to_owned(),
        "created" => "CreateDate".to_owned(),
        "modified" => "ModifyDate".to_owned(),
        "revision" => "RevisionNumber".to_owned(),
        "lastPrinted" => "LastPrinted".to_owned(),
        "TotalTime" => "TotalEditTime".to_owned(),
        "keywords" | "keyword" => "Keywords".to_owned(),
        "creation-date" => "CreationDate".to_owned(),
        "print-date" => "PrintDate".to_owned(),
        "printed-by" => "PrintedBy".to_owned(),
        "initial-creator" => "InitialCreator".to_owned(),
        "editing-cycles" => "EditingCycles".to_owned(),
        "editing-duration" => "EditingDuration".to_owned(),
        "generator" => "Generator".to_owned(),
        "date" => "Date".to_owned(),
        inne => {
            let mut znaki = inne.chars();
            match znaki.next() {
                Some(pierwszy) => {
                    let mut s: String = pierwszy.to_uppercase().collect();
                    s.push_str(znaki.as_str());
                    s
                }
                None => String::new(),
            }
        }
    }
}

fn puste_xml(nazwa: &str) -> Option<&'static str> {
    match nazwa {
        "docProps/core.xml" => Some("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:dcmitype=\"http://purl.org/dc/dcmitype/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"></cp:coreProperties>"),
        "docProps/app.xml" => Some("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\" xmlns:vt=\"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes\"></Properties>"),
        "docProps/custom.xml" => Some("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/custom-properties\" xmlns:vt=\"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes\"></Properties>"),
        _ => None,
    }
}

fn czytaj_xml(z: &ArchiwumZip, nazwa: &str, plik: &Path) -> Result<Option<Element>, Blad> {
    let Some(wpis) = z.znajdz(nazwa) else {
        return Ok(None);
    };
    if wpis.rozmiar > MAX_XML {
        return Err(Blad(dw!(
            "{nazwa} w dokumencie ma {} MB: to nie wygląda na zwykły dokument.", "{nazwa} in the document has {} MB: this does not look like an ordinary document.",
            wpis.rozmiar >> 20
        )));
    }
    let dane = z.odczyt(wpis).map_err(|e| {
        Blad(dw!(
            "Uszkodzony dokument ({}): {e}", "Damaged document ({}): {e}",
            super::formaty::nazwa_pliku(plik)
        ))
    })?;
    let tekst = std::str::from_utf8(&dane)
        .map_err(|_| Blad(dw!("Uszkodzony dokument: nieczytelny {nazwa}.", "Damaged document: unreadable {nazwa}.")))?;
    let element = parsuj_xml(tekst)
        .map_err(|_| Blad(dw!("Uszkodzony dokument: nieczytelny {nazwa}.", "Damaged document: unreadable {nazwa}.")))?;
    Ok(Some(element))
}

fn pakiet_json(p: &Path) -> Result<Map<String, Value>, Blad> {
    let z = ArchiwumZip::otworz(p)
        .map_err(|e| Blad(dw!("Uszkodzony dokument ({}): {e}", "Damaged document ({}): {e}", super::formaty::nazwa_pliku(p))))?;
    let mut tagi: Map<String, Value> = Map::new();
    let typy = czytaj_xml(&z, TYPY_CZESCI, p)?;
    let mut czesci: Vec<(&str, &str)> = z
        .wpisy
        .iter()
        .filter_map(|w| Some((czesc_metadanych(&w.nazwa, typy.as_ref())?, w.nazwa.as_str())))
        .collect();
    czesci.sort_by_key(|(czesc, _)| CZESCI_META.iter().position(|c| c == czesc));
    for (czesc, nazwa) in czesci {
        let Some(mut root) = czytaj_xml(&z, nazwa, p)? else {
            continue;
        };
        if czesc == "meta.xml"
            && let Some(meta) = root.dzieci.iter().find(|x| x.nazwa == "meta") {
                root = meta.clone();
            }
        for el in &root.dzieci {
            let loc = el.nazwa.as_str();
            if loc == "property" || loc == "user-defined" {
                let wart = py_strip(&el.iter_tekst).to_owned();
                if let Some(nazwa_pola) = el.atrybut("name")
                    && !nazwa_pola.is_empty()
                    && !wart.is_empty()
                {
                    tagi.insert(format!("Custom:{nazwa_pola}"), Value::String(wart));
                }
            } else if loc == "template" && el.atrybut("href").is_some_and(|h| !h.is_empty()) {
                if let Some(href) = el.atrybut("href") {
                    tagi.insert("XML:Template".to_owned(), Value::String(href.to_owned()));
                }
            } else if el.dzieci.is_empty() && !py_strip(&el.tekst).is_empty() {
                let wart = py_strip(&el.tekst).to_owned();
                tagi.insert(
                    format!("XML:{}", nazwa_xml(loc)),
                    Value::String(wart),
                );
            }
        }
    }
    if !z.komentarz.is_empty() {
        tagi.insert(
            "ZIP:Comment".to_owned(),
            Value::String(String::from_utf8_lossy(&z.komentarz).into_owned()),
        );
    }
    Ok(tagi)
}

fn uwagi_tresci(p: &Path) -> Vec<String> {
    let Ok(z) = ArchiwumZip::otworz(p) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for wpis in &z.wpisy {
        for (nazwa, wzor, opis) in TRESC_WZORY.iter() {
            if out.iter().any(|x| x.as_str() == *opis) || !nazwa.is_match(wpis.nazwa.as_str()) {
                continue;
            }
            let Ok(dane) = z.odczyt(wpis) else {
                return Vec::new();
            };
            if wzor.is_match(dane.as_slice()) {
                out.push((*opis).to_owned());
            }
        }
    }
    let kolejnosc: Vec<&str> = TRESC_Z_NAZWISKAMI.iter().map(|&(_, _, o)| o).collect();
    out.sort_by_key(|x| {
        kolejnosc
            .iter()
            .position(|k| *k == x.as_str())
            .unwrap_or(usize::MAX)
    });
    out
}

fn odczyt(p: &Path) -> Result<Map<String, Value>, Blad> {
    let z = format_pliku(p)?;
    if jest_pakiet(&z) {
        pakiet_json(p)
    } else {
        exiftool_json(p)
    }
}

fn wpisy(tagi: &Map<String, Value>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for k in tagi.keys() {
        if k == "File:Comment" {
            out.insert(k.clone());
            continue;
        }
        if let Some((grupa, _)) = k.rsplit_once(':')
            && !BEZ_KONTROLI.is_match(grupa)
        {
            out.insert(k.clone());
        }
    }
    out
}

fn po_grupie(grupa: &str, nazwa: &str) -> Option<&'static str> {
    if matches!(
        (grupa, nazwa),
        ("PDF", "Creator") | ("PDF", "Producer") | ("XMP-pdf", "Producer")
    ) {
        Some("firma")
    } else {
        None
    }
}

fn grupa_kategoria(grupa: &str) -> Option<&'static str> {
    if grupa == "Custom" {
        Some("wlasne")
    } else {
        None
    }
}

fn kategorie(tagi: &Map<String, Value>) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for klucz in wpisy(tagi) {
        let Some(v) = tagi.get(&klucz) else { continue };
        if v.is_null() {
            continue;
        }
        let t = tekst(v, 60);
        if py_strip(t.trim_matches(|c| c == ' ' || c == ',')).is_empty() {
            continue;
        }
        let (grupa, nazwa) = klucz
            .rsplit_once(':')
            .map_or(("", klucz.as_str()), |(a, b)| (a, b));
        if let Some(k) = po_grupie(grupa, nazwa).or_else(|| grupa_kategoria(grupa)) {
            dodaj(&mut out, k, &klucz);
            continue;
        }
        for (k, _, wzor) in WZORY_WRAZLIWE.iter() {
            if wzor.is_match(nazwa) {
                if *k != "czas" || !zero_data(v) {
                    dodaj(&mut out, k, &klucz);
                }
                break;
            }
        }
    }
    out
}

fn dodaj(out: &mut Vec<(String, Vec<String>)>, k: &str, klucz: &str) {
    if let Some((_, lista)) = out.iter_mut().find(|(kk, _)| kk.as_str() == k) {
        lista.push(klucz.to_owned());
    } else {
        out.push((k.to_owned(), vec![klucz.to_owned()]));
    }
}

fn wybierz<'a>(opt: Option<&'a Value>, domyslna: &'a Value) -> &'a Value {
    match opt {
        Some(v) if jarvo_fundament::json::prawdziwa(v) => v,
        _ => domyslna,
    }
}

fn wart<'a>(
    k: &str,
    tagi: &'a Map<String, Value>,
    klucze: &[String],
    nazwy: &[&str],
) -> Option<&'a Value> {
    for n in nazwy {
        for x in klucze {
            let Some(val) = tagi.get(x.as_str()) else {
                continue;
            };
            if x.rsplit_once(':').map_or(x.as_str(), |(_, b)| b) == *n
                && !(k == "czas" && zero_data(val))
            {
                return Some(val);
            }
        }
    }
    None
}

fn tekst_opt(opt: Option<&Value>, n: usize) -> String {
    match opt {
        Some(v) if jarvo_fundament::json::prawdziwa(v) => tekst(v, n),
        _ => String::new(),
    }
}

fn pokaz(k: &str, tagi: &Map<String, Value>, klucze: &[String]) -> String {
    let brak = Value::Null;
    let dom = tagi.get(klucze[0].as_str()).unwrap_or(&brak);
    if k == "miejsce" {
        let lat = tagi.get("Composite:GPSLatitude");
        let lon = tagi.get("Composite:GPSLongitude");
        if let (Some(Value::Number(lat)), Some(Value::Number(lon))) = (lat, lon)
            && let (Some(lat), Some(lon)) = (lat.as_f64(), lon.as_f64()) {
                return format!("{lat:.4}, {lon:.4}");
            }
    } else if k == "urzadzenie" {
        let marka = tekst_opt(wart(k, tagi, klucze, &["Make"]), 60);
        let model = tekst_opt(wart(k, tagi, klucze, &["Model"]), 60);
        if !model.is_empty() {
            if !marka.is_empty() && model.to_lowercase().starts_with(&marka.to_lowercase()) {
                return model;
            }
            return py_strip(&format!("{marka} {model}")).to_owned();
        }
    } else if k == "firma" {
        let v = wybierz(
            wart(
                k,
                tagi,
                klucze,
                &[
                    "Company",
                    "Manager",
                    "Application",
                    "Generator",
                    "CreatorTool",
                    "Creator",
                    "Producer",
                    "Template",
                ],
            ),
            dom,
        );
        return tekst(v, 60);
    } else if k == "czas" {
        let v = wybierz(
            wart(
                k,
                tagi,
                klucze,
                &[
                    "DateTimeOriginal",
                    "CreationDate",
                    "DateCreated",
                    "CreateDate",
                    "DateTime",
                    "ModifyDate",
                ],
            ),
            dom,
        );
        let s = jarvo_fundament::json::tekst_pythona(v);
        if let Some(m) = DATA.captures(&s) {
            let mut out = format!("{}-{}-{}", &m[1], &m[2], &m[3]);
            if let Some(h) = m.get(4) {
                out.push(' ');
                out.push_str(h.as_str());
                out.push(':');
                if let Some(mi) = m.get(5) {
                    out.push_str(mi.as_str());
                }
            }
            return out;
        }
    } else if k == "wlasne" {
        let pierwsze: Vec<&str> = klucze
            .iter()
            .take(3)
            .map(|x| x.rsplit_once(':').map_or(x.as_str(), |(_, b)| b))
            .collect();
        let mut out = pierwsze.join(", ");
        if klucze.len() > 3 {
            out.push('…');
        }
        return out;
    } else if k == "identyfikator" || k == "miniatura" {
        return String::new();
    } else if k == "opis" {
        let v = wybierz(
            wart(
                k,
                tagi,
                klucze,
                &[
                    "Description",
                    "ImageDescription",
                    "Title",
                    "Caption-Abstract",
                    "Headline",
                    "Comment",
                    "UserComment",
                ],
            ),
            dom,
        );
        return tekst(v, 60);
    }
    tekst(dom, 60)
}

pub(crate) fn opisz(tagi: &Map<String, Value>) -> Map<String, Value> {
    let kat = kategorie(tagi);
    let mut out = Map::new();
    for (k, o, _) in WRAZLIWE {
        let Some((_, klucze)) = kat.iter().find(|(kk, _)| kk.as_str() == *k) else {
            continue;
        };
        let mut wpis = Map::new();
        wpis.insert("opis".to_owned(), Value::String((*o).to_owned()));
        wpis.insert(
            "wartosc".to_owned(),
            Value::String(pokaz(k, tagi, klucze)),
        );
        wpis.insert("wpisy".to_owned(), Value::from(klucze.len() as i64));
        out.insert((*k).to_owned(), Value::Object(wpis));
    }
    out
}

pub(crate) fn metadane(src: &Path) -> Result<Map<String, Value>, Blad> {
    let src = jarvo_fundament::system::pathlib(src.as_os_str());
    if !src.is_file() {
        return Err(Blad(dw!("Nie ma pliku: {}", "No such file: {}", src.to_string_lossy())));
    }
    let z = format_pliku(&src)?;
    if !jest_pakiet(&z) && program("exiftool").is_none() {
        return Err(Blad(
            dw!("Odczyt metadanych wymaga exiftool (jest w instalacji Jarva).", "Reading metadata needs exiftool (it comes with the Jarvo installation)."),
        ));
    }
    let w = opisz(&odczyt(&src)?);
    let czysty = w.is_empty();
    let mut wynik = Map::new();
    wynik.insert(
        "plik".to_owned(),
        Value::String(as_posix(&src)),
    );
    wynik.insert("format".to_owned(), Value::String(z.clone()));
    wynik.insert("wrazliwe".to_owned(), Value::Object(w));
    wynik.insert("czysty".to_owned(), Value::Bool(czysty));
    if jest_pakiet(&z) {
        let u = uwagi_tresci(&src);
        if !u.is_empty() {
            wynik.insert(
                "uwagi".to_owned(),
                Value::Array(u.into_iter().map(Value::String).collect()),
            );
        }
    }
    Ok(wynik)
}

fn wyczysc(src: &Path, dst: &Path, z: &str) -> Result<(), Blad> {
    if jest_pakiet(z) {
        return wyczysc_pakiet(src, dst);
    }
    if z == "pdf" {
        let tmp = TempDir::nowy("pdf-meta-")
            .map_err(|e| Blad(dw!("nie utworzę katalogu tymczasowego: {e}", "cannot create a temporary folder: {e}")))?;
        let posredni = dolacz(tmp.sciezka(), "bez-info.pdf");
        let argumenty = vec![
            "-m".to_owned(),
            "-q".to_owned(),
            "-q".to_owned(),
            "-all:all=".to_owned(),
            "-o".to_owned(),
            posredni.to_string_lossy().into_owned(),
            abspath(src).to_string_lossy().into_owned(),
        ];
        exiftool(&argumenty, 600)?;
        let cmd = vec![
            "qpdf".to_owned(),
            "--deterministic-id".to_owned(),
            posredni.to_string_lossy().into_owned(),
            abspath(dst).to_string_lossy().into_owned(),
        ];
        run(&cmd, "qpdf", 600, None, &[0, 3], None)?;
        return Ok(());
    }
    if jest_foto(z) {
        let argumenty = vec![
            "-m".to_owned(),
            "-q".to_owned(),
            "-q".to_owned(),
            "-all=".to_owned(),
            "-trailer:all=".to_owned(),
            "-tagsFromFile".to_owned(),
            "@".to_owned(),
            "-ColorSpaceTags".to_owned(),
            "-Orientation".to_owned(),
            "-o".to_owned(),
            abspath(dst).to_string_lossy().into_owned(),
            abspath(src).to_string_lossy().into_owned(),
        ];
        exiftool(&argumenty, 600)?;
        return Ok(());
    }
    let mapy: Vec<&str> = if jest_audio(z) {
        vec!["-map", "0:a"]
    } else {
        vec!["-map", "0:V", "-map", "0:a?", "-map", "0:s?"]
    };
    let mut dalej: Vec<&str> = if matches!(z, "mp4" | "mov" | "m4a") {
        vec!["-movflags", "+faststart"]
    } else {
        Vec::new()
    };
    if matches!(z, "mp4" | "mov") {
        dalej.extend(["-strict", "unofficial"]);
    }
    let mut cmd: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        src.to_string_lossy().into_owned(),
    ];
    cmd.extend(mapy.into_iter().map(str::to_owned));
    cmd.extend(["-c".to_owned(), "copy".to_owned()]);
    cmd.extend(FF_BEZ_METADANYCH.iter().map(|s| (*s).to_owned()));
    cmd.extend(dalej.into_iter().map(str::to_owned));
    cmd.push(dst.to_string_lossy().into_owned());
    run(&cmd, "FFmpeg", 3 * 3600, None, &[0], None)?;
    Ok(())
}

fn wyczysc_pakiet(src: &Path, dst: &Path) -> Result<(), Blad> {
    let z = ArchiwumZip::otworz(src).map_err(|e| {
        Blad(dw!(
            "Uszkodzony dokument ({}): {e}", "Damaged document ({}): {e}",
            super::formaty::nazwa_pliku(src)
        ))
    })?;
    let typy = czytaj_xml(&z, TYPY_CZESCI, src)?;
    let mut wpisy_out: Vec<WpisDoZapisu> = Vec::new();
    for wpis in &z.wpisy {
        let czesc = czesc_metadanych(&wpis.nazwa, typy.as_ref());
        let dane: Vec<u8> = if let Some(puste) = czesc.and_then(puste_xml) {
            puste.as_bytes().to_vec()
        } else if czesc == Some("meta.xml") {
            let pelne = z.odczyt(wpis).map_err(|e| {
                Blad(dw!(
                    "Uszkodzony dokument ({}): {e}", "Damaged document ({}): {e}",
                    super::formaty::nazwa_pliku(src)
                ))
            })?;
            let kawalek = &pelne[..pelne.len().min(4096)];
            let wersja = WERSJA_ODF
                .captures(kawalek)
                .and_then(|m| m.get(1))
                .map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned())
                .unwrap_or_else(|| "1.2".to_owned());
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-meta xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" office:version=\"{wersja}\"><office:meta/></office:document-meta>"
            )
            .into_bytes()
        } else {
            z.odczyt(wpis).map_err(|e| {
                Blad(dw!(
                    "Uszkodzony dokument ({}): {e}", "Damaged document ({}): {e}",
                    super::formaty::nazwa_pliku(src)
                ))
            })?
        };
        wpisy_out.push(WpisDoZapisu {
            nazwa: wpis.nazwa.clone(),
            kompresja: wpis.kompresja,
            external_attr: wpis.external_attr,
            dane,
        });
    }
    let dane = zbuduj_zip(&wpisy_out).map_err(|e| {
        Blad(dw!(
            "Uszkodzony dokument ({}): {e}", "Damaged document ({}): {e}",
            super::formaty::nazwa_pliku(src)
        ))
    })?;
    zapisz_dane(dst, &dane)
}

fn sprawdz(p: &Path) -> Result<Map<String, Value>, Blad> {
    let tagi = odczyt(p)?;
    let zostalo = opisz(&tagi);
    if !zostalo.is_empty() {
        usun_plik(p);
        let opisy: Vec<String> = zostalo
            .values()
            .filter_map(|v| v.get("opis").and_then(Value::as_str))
            .map(str::to_owned)
            .collect();
        return Err(Blad(dw!(
            "Nie udało się usunąć wszystkiego ({}). Pliku nie oddaję.", "Not everything could be removed ({}). No file is returned.",
            opisy.join(", ")
        )));
    }
    Ok(tagi)
}

pub(crate) fn usun_metadane(
    src: &Path,
    dst: Option<&Path>,
    katalog: Option<&Path>,
) -> Result<Map<String, Value>, Blad> {
    let t0 = Instant::now();
    let src = jarvo_fundament::system::pathlib(src.as_os_str());
    if !src.is_file() {
        return Err(Blad(dw!("Nie ma pliku: {}", "No such file: {}", src.to_string_lossy())));
    }
    let z = format_pliku(&src)?;
    let dozwolony = jest_foto(&z)
        || jest_wideo(&z)
        || jest_audio(&z)
        || z == "pdf"
        || jest_pakiet(&z);
    if !dozwolony {
        let stary = match z.as_str() {
            "doc" => Some("DOCX"),
            "xls" => Some("XLSX"),
            "ppt" => Some("PPTX"),
            _ => None,
        };
        let nazwa = format_info(&z).map_or(z.as_str(), |(_, n, _)| n);
        let mut msg = dw!(
            "Metadane usuwam ze zdjęć (JPG, PNG, WebP, HEIC, AVIF, TIFF, GIF), filmów, dźwięku, PDF i dokumentów (DOCX, XLSX, PPTX, ODT, ODS, ODP), nie z {nazwa}.", "Metadata can be removed from photos (JPG, PNG, WebP, HEIC, AVIF, TIFF, GIF), videos, sound, PDF and documents (DOCX, XLSX, PPTX, ODT, ODS, ODP), not from {nazwa}."
        );
        if let Some(stary) = stary {
            msg.push_str(&dw!(
                " Zamień go najpierw na {stary} (--na {}).", " Convert it to {stary} first (--na {}).",
                stary.to_lowercase()
            ));
        }
        return Err(Blad(msg));
    }
    if !jest_pakiet(&z) && program("exiftool").is_none() {
        return Err(Blad(
            dw!("Usuwanie metadanych wymaga exiftool (jest w instalacji Jarva).", "Removing metadata needs exiftool (it comes with the Jarvo installation)."),
        ));
    }
    if (jest_wideo(&z) || jest_audio(&z)) && program("ffmpeg").is_none() {
        return Err(Blad(
            dw!("Film i dźwięk czyści FFmpeg (jest w instalacji Jarva).", "Video and sound are cleaned by FFmpeg (it comes with the Jarvo installation)."),
        ));
    }
    if z == "pdf" {
        if program("qpdf").is_none() {
            return Err(Blad(
                dw!("PDF czyści qpdf (jest w instalacji Jarva).", "PDFs are cleaned by qpdf (it comes with the Jarvo installation)."),
            ));
        }
        let cmd = vec![
            "qpdf".to_owned(),
            "--is-encrypted".to_owned(),
            abspath(&src).to_string_lossy().into_owned(),
        ];
        if let Ok(r) = super::narzedzia::proc(&cmd, Some(120.0), None, None)
            && r.returncode == 0
        {
            return Err(Blad(
                dw!("PDF jest zabezpieczony hasłem albo blokadą edycji: zdejmij zabezpieczenie i spróbuj jeszcze raz.", "The PDF is protected with a password or against editing: remove the protection and try again."),
            ));
        }
    }
    let out = if dst.is_some() || katalog.is_some() {
        super::formaty::cel_sciezka(&src, &z, dst, katalog)?
    } else {
        let nazwa = format!("{}-bez-metadanych.{z}", rdzen(&src));
        wolna_sciezka(&dolacz(&rodzic(&src), &nazwa))
    };
    if super::narzedzia::realpath(&out) == super::narzedzia::realpath(&src) {
        return Err(Blad(
            dw!("Wynik nadpisałby plik źródłowy: podaj inną nazwę (-o).", "The result would overwrite the source file: give another name (-o)."),
        ));
    }
    mkdir_p(&rodzic(&out))?;
    let przed = odczyt(&src)?;
    let tmpdir = TempDir::nowy("metadane-")
        .map_err(|e| Blad(dw!("nie utworzę katalogu tymczasowego: {e}", "cannot create a temporary folder: {e}")))?;
    let tmp = dolacz(tmpdir.sciezka(), &format!("czysty.{z}"));
    wyczysc(&src, &tmp, &z)?;
    let po = sprawdz(&tmp)?;
    przenies(&tmp, &out)?;
    drop(tmpdir);
    let usuniete = opisz(&przed);
    let przed_wpisy = wpisy(&przed);
    let po_wpisy = wpisy(&po);
    let wpisow_usunietych = przed_wpisy.difference(&po_wpisy).count();
    let silnik_ = if jest_foto(&z) {
        "exiftool"
    } else if z == "pdf" {
        "exiftool + qpdf"
    } else if jest_pakiet(&z) {
        "Jarvo (XML w pliku)"
    } else {
        "FFmpeg"
    };
    let przed_rozmiar = fs::metadata(&src).map_or(0, |m| m.len() as i64);
    let po_rozmiar = fs::metadata(&out).map_or(0, |m| m.len() as i64);
    let sek = py_round2(t0.elapsed().as_secs_f64());
    let mut wynik = Map::new();
    wynik.insert(
        "wejscie".to_owned(),
        Value::String(as_posix(&src)),
    );
    wynik.insert("na".to_owned(), Value::String(z.clone()));
    wynik.insert(
        "trasa".to_owned(),
        Value::Array(vec![Value::String(format!("bez metadanych ({silnik_})"))]),
    );
    wynik.insert(
        "pliki".to_owned(),
        Value::Array(vec![Value::String(as_posix(&out))]),
    );
    wynik.insert("usuniete".to_owned(), Value::Object(usuniete.clone()));
    wynik.insert(
        "wpisow_usunietych".to_owned(),
        Value::from(wpisow_usunietych as i64),
    );
    wynik.insert("rozmiar_przed".to_owned(), Value::from(przed_rozmiar));
    wynik.insert("rozmiar_po".to_owned(), Value::from(po_rozmiar));
    wynik.insert("sek".to_owned(), Value::from(sek));
    if usuniete.is_empty() && wpisow_usunietych == 0 {
        wynik.insert(
            "uwaga".to_owned(),
            Value::String(dw!("w pliku nie było metadanych do usunięcia", "the file had no metadata to remove")),
        );
    }
    if jest_pakiet(&z) {
        let u = uwagi_tresci(&out);
        if !u.is_empty() {
            wynik.insert(
                "uwagi".to_owned(),
                Value::Array(
                    u.into_iter()
                        .map(|x| {
                            Value::String(dw!(
                                "zostało w treści: {x} (usuń je w edytorze, jeśli plik idzie do kogoś)", "left in the content: {x} (remove it in an editor if the file goes to someone)"
                            ))
                        })
                        .collect(),
                ),
            );
        }
    }
    Ok(wynik)
}

pub(crate) fn dopilnuj(pliki: &[PathBuf]) -> Result<(), Blad> {
    if program("exiftool").is_none() {
        return Ok(());
    }
    for p in pliki {
        let f = norm(&sufiks(p));
        if !(jest_foto(&f) || jest_wideo(&f) || jest_audio(&f)) {
            continue;
        }
        let tagi = exiftool_json(p)?;
        if kategorie(&tagi).is_empty() {
            continue;
        }
        let tmp = dolacz(&rodzic(p), &format!(".{}-czysty.{f}", rdzen(p)));
        let wynik = (|| -> Result<(), Blad> {
            wyczysc(p, &tmp, &f)?;
            sprawdz(&tmp)?;
            zamien_plik(&tmp, p)?;
            Ok(())
        })();
        usun_plik(&tmp);
        wynik?;
    }
    Ok(())
}


#[cfg(test)]
mod testy {
    use super::*;

    const RDZEN: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:creator>Jan Kowalski</dc:creator></cp:coreProperties>";
    const TYP: &str = "application/vnd.openxmlformats-package.core-properties+xml";

    fn dokument(kat: &Path, typy: &str, czesc: &str) -> PathBuf {
        let wpis = |nazwa: &str, dane: String| WpisDoZapisu {
            nazwa: nazwa.to_owned(),
            kompresja: 8,
            external_attr: 0,
            dane: dane.into_bytes(),
        };
        let typy = format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"xml\" ContentType=\"application/xml\"/>{typy}</Types>"
        );
        let zip = zbuduj_zip(&[
            wpis("[Content_Types].xml", typy),
            wpis("word/document.xml", "<w:document xmlns:w=\"w\"/>".to_owned()),
            wpis(czesc, format!("\u{feff}{RDZEN}")),
        ])
        .unwrap();
        let p = kat.join("umowa.docx");
        fs::write(&p, zip).unwrap();
        p
    }

    #[test]
    fn autor_poza_docprops_tez_schodzi_z_dokumentu() {
        let nietypowa = "package/services/metadata/core-properties/0a1b.psmdcp";
        for (typy, czesc) in [
            (format!("<Default Extension=\"psmdcp\" ContentType=\"{TYP}\"/>"), nietypowa),
            (format!("<Override PartName=\"/{nietypowa}\" ContentType=\"{TYP}\"/>"), nietypowa),
            (String::new(), "docProps/core.xml"),
        ] {
            let k = tempfile::tempdir().unwrap();
            let p = dokument(k.path(), &typy, czesc);
            assert_eq!(
                pakiet_json(&p).unwrap().get("XML:Creator"),
                Some(&Value::String("Jan Kowalski".to_owned())),
                "{czesc}"
            );
            let czysty = k.path().join("czysty.docx");
            usun_metadane(&p, Some(&czysty), None).unwrap();
            let z = ArchiwumZip::otworz(&czysty).unwrap();
            assert_eq!(z.wpisy.len(), 3);
            for w in &z.wpisy {
                assert!(!String::from_utf8(z.odczyt(w).unwrap()).unwrap().contains("Kowalski"), "{}", w.nazwa);
            }
        }
    }
}

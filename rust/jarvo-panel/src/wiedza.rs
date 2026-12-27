//! Trasy wtyczki `jarvo-wiedza` (Mózg): `GET /note`, `/graph`, `/search`, `/pamiec`,
//! `POST /remark` i `PUT /pamiec/{cel}`. Logika w `jarvo_wiedza::panel` (port `panel.py`),
//! indeks w `jarvo_skarbiec::indeks::Indeks` (osobny proces, `rusqlite`), pamięć w plikach Hermesa.
//! CSRF zapisu dokłada globalna warstwa `wymagaj_csrf` w `main.rs` (jak `ochrona.Trasa`).
//! Graf stoi gotowy w pamięci procesu, dopóki nie zmieni się żaden plik skarbca; odpowiedź ma `ETag` ze skrótu
//! treści, a pytanie z tym samym `If-None-Match` dostaje 304 bez ciała.

use crate::aplikacja::{parametr, pary_zapytania};
use crate::pliki::{MSG_MISSING, blad_pola};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Path as AxumPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Map, Value, json};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::skarbiec::{PLIKI_SPECJALNE, Skarbiec};
use jarvo_wiedza::panel;

const MSG_INT: &str = "Input should be a valid integer, unable to parse string as an integer";

#[derive(Debug)]
struct Stan {
    dane: PathBuf,
    skarbiec: Skarbiec,
    graf: Mutex<Option<(Odcisk, Graf)>>,
}

/// Wszystko, z czego powstaje graf: notatki z czasem i rozmiarem, obecność plików specjalnych (cele linków) i spis
/// zasianych błędów. `mozg.zmiana` ze zbieracza zna tylko główne tematy, więc o ważności grafu decyduje to porównanie.
#[derive(Debug, PartialEq)]
struct Odcisk {
    notatki: BTreeMap<String, (f64, i64)>,
    specjalne: [bool; PLIKI_SPECJALNE.len()],
    zasiane: Option<(SystemTime, u64)>,
}

impl Odcisk {
    fn zmierz(sk: &Skarbiec) -> Self {
        Self {
            notatki: sk.pliki_ze_stanem(),
            specjalne: PLIKI_SPECJALNE.map(|n| sk.root.join(n).is_file()),
            zasiane: std::fs::metadata(sk.stan.join(panel::ZASIANE_BLEDY))
                .and_then(|m| Ok((m.modified()?, m.len())))
                .ok(),
        }
    }
}

/// Gotowa odpowiedź `/graph`; kopia dzieli te same bajty.
#[derive(Debug, Clone)]
struct Graf {
    etag: HeaderValue,
    json: Bytes,
    gzip: Bytes,
}

impl Graf {
    fn nowy(graf: &Value) -> Result<Self, Blad> {
        let json = crate::cialo_json(graf);
        let mut enkoder = GzEncoder::new(Vec::new(), Compression::new(6));
        let gzip = enkoder
            .write_all(&json)
            .and_then(|()| enkoder.finish())
            .map_err(|e| Blad::komunikat(Rodzaj::Runtime, e.to_string()))?;
        let etag = HeaderValue::from_str(&format!("\"{}\"", &sha256_hex(&json)[..32]))
            .map_err(|e| Blad::komunikat(Rodzaj::Runtime, e.to_string()))?;
        Ok(Self {
            etag,
            json: json.into(),
            gzip: gzip.into(),
        })
    }

    fn odpowiedz(self, zadanie: &HeaderMap) -> Response {
        let bez_zmian = naglowek(zadanie, header::IF_NONE_MATCH)
            .split(',')
            .any(|e| e.trim().trim_start_matches("W/").as_bytes() == self.etag.as_bytes());
        let mut odp = Response::new(Body::empty());
        if bez_zmian {
            *odp.status_mut() = StatusCode::NOT_MODIFIED;
        } else {
            let naglowki = odp.headers_mut();
            naglowki.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            if naglowek(zadanie, header::ACCEPT_ENCODING)
                .to_ascii_lowercase()
                .contains("gzip")
            {
                naglowki.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
                *odp.body_mut() = Body::from(self.gzip);
            } else {
                *odp.body_mut() = Body::from(self.json);
            }
        }
        let naglowki = odp.headers_mut();
        naglowki.insert(header::ETAG, self.etag);
        naglowki.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        odp
    }
}

fn naglowek(naglowki: &HeaderMap, nazwa: header::HeaderName) -> &str {
    naglowki.get(nazwa).and_then(|v| v.to_str().ok()).unwrap_or("")
}

fn katalog_skarbca(home: &Path) -> PathBuf {
    let jarvo_dir = env_sciezka("JARVO_DATA_DIR").unwrap_or_else(|| home.join("jarvo"));
    env_sciezka("JARVO_KNOWLEDGE_DIR").unwrap_or_else(|| jarvo_dir.join("knowledge"))
}

/// Główne tematy skarbca: zapis notatki podmienia plik, więc nowy i zmieniony temat zmieniają czas katalogu.
pub(crate) fn zmiana_tematow(home: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(katalog_skarbca(home).join("tematy"))
        .and_then(|m| m.modified())
        .ok()
}

pub(crate) fn router(home: PathBuf) -> Router {
    let jarvo_dir = env_sciezka("JARVO_DATA_DIR").unwrap_or_else(|| home.join("jarvo"));
    let state = env_sciezka("JARVO_STATE_DIR").unwrap_or_else(|| jarvo_dir.join("state"));
    let skarbiec = Skarbiec {
        root: rozwiaz(&katalog_skarbca(&home)),
        stan: rozwiaz(&state),
        pomin: Vec::new(),
    };
    let stan = Arc::new(Stan {
        dane: home,
        skarbiec,
        graf: Mutex::new(None),
    });
    Router::new()
        .route("/note", get(note))
        .route("/graph", get(graph))
        .route("/search", get(search))
        .route("/remark", post(remark))
        .route("/pamiec", get(pamiec))
        .route("/pamiec/{cel}", put(zapis_pamiec))
        .with_state(stan)
}

fn env_sciezka(nazwa: &str) -> Option<PathBuf> {
    std::env::var_os(nazwa).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// `Path.resolve()` Pythona: istniejące części przez `realpath`, brakujące składane bez błędu.
fn rozwiaz(p: &Path) -> PathBuf {
    if let Ok(istniejaca) = jarvo_fundament::system::realpath(p.as_os_str()) {
        return istniejaca;
    }
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| p.to_path_buf(), |k| k.join(p))
    }
}

fn odpowiedz_walidacji(bledy: Vec<Value>) -> Response {
    let mut m = Map::new();
    m.insert("detail".to_owned(), Value::Array(bledy));
    crate::odpowiedz_json(422, &Value::Object(m))
}

fn brak_pola(pole: &str) -> Response {
    let mut bledy = Vec::new();
    blad_pola(&mut bledy, "missing", pole, MSG_MISSING, Value::Null);
    odpowiedz_walidacji(bledy)
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

/// `_blad` z `wiedza/plugin/dashboard/plugin_api.py`: ValueError/FileNotFoundError → 400/404 z `detail`,
/// reszta → 500 `błąd skarbca: …`.
fn odpowiedz_blad(blad: Blad) -> Response {
    if matches!(&blad, Blad::Komunikat { tekst, .. } if tekst == SKANER_PL) {
        return crate::blad(503, "skaner_niedostepny", SKANER_PL, SKANER_EN);
    }
    let status = match &blad {
        Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::NotFound => 404,
        Blad::Komunikat {
            rodzaj: Rodzaj::BrakPliku,
            ..
        } => 404,
        Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            ..
        }
        | Blad::Utf8 { .. }
        | Blad::Json { .. } => 400,
        _ => 500,
    };
    let detail = match &blad {
        // Otwarcie pliku w Pythonie idzie przez bibliotekę C: brak pliku to `Errno 2` także na Windows.
        Blad::System {
            sciezka: Some(sciezka), ..
        } if status == 404 => format!(
            "[Errno 2] No such file or directory: {}",
            jarvo_fundament::system::repr_napisu(&sciezka.to_string_lossy())
        ),
        _ if status == 500 => format!("błąd skarbca: {blad}"),
        _ => blad.to_string(),
    };
    crate::odpowiedz_json(status, &json!({"detail": detail}))
}

fn odpowiedz_wyniku(wynik: Result<Result<Value, Blad>, tokio::task::JoinError>) -> Response {
    match wynik {
        Ok(Ok(Value::Object(m))) if m.contains_key("status") && m.contains_key("kod") && m.contains_key("dane") => {
            let status = m.get("status").and_then(Value::as_i64).unwrap_or(500).clamp(100, 599) as u16;
            let kod = m.get("kod").and_then(Value::as_str).unwrap_or("").to_owned();
            let opis = m.get("blad").and_then(Value::as_str).unwrap_or("").to_owned();
            let dane = m.get("dane").and_then(Value::as_object).cloned().unwrap_or_default();
            let mut blad = Map::new();
            blad.insert("kod".to_owned(), Value::String(kod));
            blad.insert("opis".to_owned(), Value::String(opis));
            for (k, v) in dane {
                blad.insert(k, v);
            }
            crate::odpowiedz_json(status, &json!({"blad": Value::Object(blad)}))
        }
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(b)) => odpowiedz_blad(b),
        Err(_) => blad_wewnetrzny(),
    }
}

/// Błąd `skaner`: `odpowiedz_blad` poznaje go po tej treści i dokłada kod oraz wersję angielską.
const SKANER_PL: &str =
    "Kontrola bezpieczeństwa wpisów nie odpowiada, więc nic nie zostało zapisane. Spróbuj jeszcze raz za chwilę.";
const SKANER_EN: &str = "The entry safety check is not responding, so nothing was saved. Try again in a moment.";

fn skaner(operacja: &str, args: Value) -> Result<Value, Blad> {
    if operacja != "first_threat_message" {
        return Ok(Value::Null);
    }
    let tekst = args.get(0).and_then(Value::as_str).unwrap_or("").to_owned();
    let scope = args.get(1).and_then(Value::as_str).unwrap_or("strict").to_owned();
    // skaner, który nie odpowiada, to nie „brak zagrożeń”
    crate::hermes::wywolaj("first_threat_message", json!({"tekst": tekst, "scope": scope}))
        .map_err(|_| Blad::komunikat(Rodzaj::Runtime, SKANER_PL))
}

fn uruchom(stan: &Stan, operacja: &str, args: &Value) -> Result<Value, Blad> {
    let mut ix = Indeks::bez_bazy(stan.skarbiec.clone());
    let skaner_fn = |op: &str, args: Value| skaner(op, args);
    let wynik = panel::panel(&mut ix, Some(&stan.dane), operacja, args, &skaner_fn);
    ix.zamknij();
    wynik
}

async fn note(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let pary = pary_zapytania(request.uri().query());
    let Some(path) = parametr(&pary, "path") else {
        return brak_pola("path");
    };
    let path = path.to_owned();
    let wynik = tokio::task::spawn_blocking(move || uruchom(&stan, "note", &json!({"path": path}))).await;
    odpowiedz_wyniku(wynik)
}

/// Graf z pamięci albo zbudowany od nowa. Blokada trzyma się przez budowę, więc równoczesne pytania budują go raz,
/// a odcisk sprzed budowy sprawia, że zmiana w jej trakcie odbuduje graf przy następnym pytaniu.
fn aktualny_graf(stan: &Stan) -> Result<Graf, Blad> {
    let mut pamiec = stan.graf.lock().unwrap_or_else(|e| e.into_inner());
    let odcisk = Odcisk::zmierz(&stan.skarbiec);
    if let Some((stary, graf)) = &*pamiec
        && *stary == odcisk
    {
        return Ok(graf.clone());
    }
    let graf = Graf::nowy(&uruchom(stan, "graph", &json!({}))?)?;
    *pamiec = Some((odcisk, graf.clone()));
    Ok(graf)
}

async fn graph(State(stan): State<Arc<Stan>>, naglowki: HeaderMap) -> Response {
    match tokio::task::spawn_blocking(move || aktualny_graf(&stan)).await {
        Ok(Ok(graf)) => graf.odpowiedz(&naglowki),
        Ok(Err(b)) => odpowiedz_blad(b),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn search(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let pary = pary_zapytania(request.uri().query());
    let mut bledy = Vec::new();
    let q = match parametr(&pary, "q") {
        Some(v) => v.to_owned(),
        None => {
            blad_pola(&mut bledy, "missing", "q", MSG_MISSING, Value::Null);
            String::new()
        }
    };
    let limit = match parametr(&pary, "limit") {
        None => 12,
        Some(s) => match crate::parsuj_int_pydantic(s) {
            Ok(v) => v,
            Err(blad) => {
                if blad == crate::BladInt::Size {
                    blad_pola(
                        &mut bledy,
                        blad.typ(),
                        "limit",
                        "Unable to parse input string as an integer, exceeded maximum size",
                        Value::String(s.to_owned()),
                    );
                } else {
                    blad_pola(&mut bledy, blad.typ(), "limit", MSG_INT, Value::String(s.to_owned()));
                }
                12
            }
        },
    };
    if !bledy.is_empty() {
        return odpowiedz_walidacji(bledy);
    }
    let folder = parametr(&pary, "folder").unwrap_or("").to_owned();
    let wynik = tokio::task::spawn_blocking(move || {
        uruchom(&stan, "search", &json!({"q": q, "folder": folder, "limit": limit}))
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &json!({"wyniki": v})),
        Ok(Err(b)) => odpowiedz_blad(b),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn czytaj_json(body: Body) -> Result<Value, ()> {
    let bajty = to_bytes(body, 32 * 1024 * 1024).await.map_err(|_| ())?;
    serde_json::from_slice(&bajty).map_err(|_| ())
}

async fn remark(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let body = match czytaj_json(request.into_body()).await {
        Ok(v) => v,
        Err(_) => return blad_wewnetrzny(),
    };
    let Value::Object(mapa) = body else {
        return blad_wewnetrzny();
    };
    let path = mapa.get("path").cloned().unwrap_or(Value::Null);
    let uwaga = mapa.get("uwaga").cloned().unwrap_or(Value::Null);
    let wynik =
        tokio::task::spawn_blocking(move || uruchom(&stan, "add_remark", &json!({"path": path, "uwaga": uwaga}))).await;
    odpowiedz_wyniku(wynik)
}

async fn pamiec(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let pary = pary_zapytania(request.uri().query());
    let profil = parametr(&pary, "profil").unwrap_or("").to_owned();
    let wynik = tokio::task::spawn_blocking(move || uruchom(&stan, "pamiec", &json!({"profil": profil}))).await;
    odpowiedz_wyniku(wynik)
}

async fn zapis_pamiec(State(stan): State<Arc<Stan>>, AxumPath(cel): AxumPath<String>, request: Request) -> Response {
    let pary = pary_zapytania(request.uri().query());
    let profil = parametr(&pary, "profil").unwrap_or("").to_owned();
    let body = czytaj_json(request.into_body()).await;
    let dane = match body {
        Ok(Value::Object(m)) => m,
        _ => {
            let mut blad = Map::new();
            blad.insert("kod".to_owned(), Value::String("zly_wpis".to_owned()));
            blad.insert(
                "opis".to_owned(),
                Value::String("ciało to JSON {\"wpisy\": [...], \"wersja\": \"...\"}".to_owned()),
            );
            return crate::odpowiedz_json(400, &json!({"blad": Value::Object(blad)}));
        }
    };
    let wpisy = dane.get("wpisy").cloned().unwrap_or(Value::Null);
    let wersja = dane.get("wersja").cloned().unwrap_or(Value::Null);
    let wynik = tokio::task::spawn_blocking(move || {
        uruchom(
            &stan,
            "zapisz_pamiec",
            &json!({"cel": cel, "wpisy": wpisy, "wersja": wersja, "profil": profil}),
        )
    })
    .await;
    odpowiedz_wyniku(wynik)
}

#[cfg(test)]
mod testy {
    use super::*;
    use tower::ServiceExt;

    const KATALOG_NOTATKI: &str = "jarvo/knowledge/projekty";

    async fn pytaj(router: &Router, naglowki: &[(&str, &str)]) -> (StatusCode, HeaderMap, Bytes) {
        let mut z = Request::get("/graph");
        for (nazwa, wartosc) in naglowki {
            z = z.header(*nazwa, *wartosc);
        }
        let odp = router.clone().oneshot(z.body(Body::empty()).unwrap()).await.unwrap();
        let (czesci, cialo) = odp.into_parts();
        let cialo = to_bytes(cialo, usize::MAX).await.unwrap();
        (czesci.status, czesci.headers, cialo)
    }

    fn notatka(dom: &Path, nazwa: &str, tytul: &str) {
        let katalog = dom.join(KATALOG_NOTATKI);
        std::fs::create_dir_all(&katalog).unwrap();
        let tresc = format!("---\ntyp: projekt\n---\n# {tytul}\n\nTreść notatki.\n");
        std::fs::write(katalog.join(format!("{nazwa}.md")), tresc).unwrap();
    }

    fn tytuly(cialo: &[u8]) -> Vec<String> {
        let v: Value = serde_json::from_slice(cialo).unwrap();
        let wezly = v["wezly"].as_array().unwrap();
        wezly.iter().map(|w| w["tytul"].as_str().unwrap().to_owned()).collect()
    }

    #[tokio::test]
    async fn graf_bez_zmian_w_skarbcu_to_304_bez_ciala_i_bez_budowy() {
        let dom = tempfile::tempdir().unwrap();
        notatka(dom.path(), "a", "Alfa");
        let r = router(dom.path().to_path_buf());
        let (status, naglowki, cialo) = pytaj(&r, &[]).await;
        assert_eq!(status, 200);
        assert_eq!(tytuly(&cialo), ["Alfa"]);
        let etag = naglowki[header::ETAG].to_str().unwrap().to_owned();

        // budowa grafu zawsze otwiera indeks, więc bez niego widać, że drugie i trzecie pytanie nic nie budują
        let indeks = dom.path().join("jarvo/state/wiedza.db");
        std::fs::remove_file(&indeks).unwrap();
        for znacznik in [etag.clone(), format!("\"inny\", W/{etag}")] {
            let (status, naglowki, cialo) = pytaj(&r, &[("if-none-match", &znacznik)]).await;
            assert_eq!((status.as_u16(), cialo.len()), (304, 0), "{znacznik}");
            assert_eq!(naglowki[header::ETAG], etag);
        }
        let (status, _, drugie) = pytaj(&r, &[("if-none-match", "\"inny\"")]).await;
        assert_eq!((status.as_u16(), drugie), (200, cialo));
        assert!(!indeks.exists());
    }

    #[tokio::test]
    async fn zmiana_nowa_i_usunieta_notatka_daja_nowy_graf() {
        let dom = tempfile::tempdir().unwrap();
        notatka(dom.path(), "a", "Alfa");
        let r = router(dom.path().to_path_buf());
        let mut etag = pytaj(&r, &[]).await.1[header::ETAG].to_str().unwrap().to_owned();
        let kroki: [(&dyn Fn(), &[&str]); 3] = [
            (&|| notatka(dom.path(), "a", "Alfa druga"), &["Alfa druga"]),
            (&|| notatka(dom.path(), "b", "Beta"), &["Alfa druga", "Beta"]),
            (
                &|| std::fs::remove_file(dom.path().join(KATALOG_NOTATKI).join("a.md")).unwrap(),
                &["Beta"],
            ),
        ];
        for (zmien, oczekiwane) in kroki {
            zmien();
            let (status, naglowki, cialo) = pytaj(&r, &[("if-none-match", &etag)]).await;
            assert_eq!(status, 200);
            assert_eq!(tytuly(&cialo), oczekiwane);
            etag = naglowki[header::ETAG].to_str().unwrap().to_owned();
        }
    }

    #[tokio::test]
    async fn graf_spakowany_ma_te_sama_tresc() {
        let dom = tempfile::tempdir().unwrap();
        notatka(dom.path(), "a", "Zażółć");
        let r = router(dom.path().to_path_buf());
        let (_, _, zwykly) = pytaj(&r, &[]).await;
        let (_, naglowki, spakowany) = pytaj(&r, &[("accept-encoding", "gzip, br")]).await;
        assert_eq!(naglowki[header::CONTENT_ENCODING], "gzip");
        let mut rozpakowany = Vec::new();
        io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&spakowany[..]), &mut rozpakowany).unwrap();
        assert_eq!(rozpakowany, zwykly);
    }

    #[test]
    fn skaner_ktory_nie_odpowiada_zatrzymuje_zapis_pamieci() {
        // w testach panel nie ma Hermesa, więc skaner nie odpowiada
        if std::env::var_os("JARVO_HERMES_PYTHON").is_some() {
            return;
        }
        let wynik = skaner("first_threat_message", json!(["Kupić mleko", "strict"]));
        assert!(wynik.is_err(), "brak skanera to nie „brak zagrożeń”: {wynik:?}");
        assert_eq!(skaner("inna", json!([])).unwrap(), Value::Null);
    }

    #[tokio::test]
    async fn niedostepny_skaner_mowi_o_tym_po_polsku_i_po_angielsku() {
        if std::env::var_os("JARVO_HERMES_PYTHON").is_some() {
            return;
        }
        let odpowiedz = odpowiedz_wyniku(Ok(skaner("first_threat_message", json!(["Kupić mleko", "strict"]))));
        assert_eq!(odpowiedz.status(), 503);
        let tresc = to_bytes(odpowiedz.into_body(), 4096).await.unwrap();
        let v: Value = serde_json::from_slice(&tresc).unwrap();
        assert_eq!(v["blad"]["kod"], "skaner_niedostepny", "{v}");
        assert_eq!(v["blad"]["komunikat"], SKANER_PL);
        assert_eq!(v["blad"]["komunikat_en"], SKANER_EN);
    }
}

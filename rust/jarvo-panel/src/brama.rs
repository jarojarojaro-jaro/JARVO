//! Klient bramy Hermesa dla silnika rozmów (`hq/plugin/brama.py`): `/v1/runs` i sesje profilu przez jeden gateway
//! z `multiplex_profiles` (`/p/<profil>/...`; profil domyślny bez prefiksu, `jarvo` pod `/p/jarvo`).
//!
//! - **Klucze.** `API_SERVER_KEY` z profilu Hermesa pozostaje w procesie, nie trafia do dziennika ani odpowiedzi.
//! - **Przebieg.** `POST /v1/runs {input, session_id[, author][, model, provider][, instructions]}` z nagłówkiem
//!   `Idempotency-Key: jarvo-<id przebiegu>` daje 202 `{run_id, status}`. Ciało jest czystą funkcją zapisanych pól
//!   (`cialo`, `cialo_sha`): ponowienie daje to samo ciało i ten sam przebieg.
//! - **Zdarzenia.** `GET /v1/runs/{id}/events`: ramki `data: <json>` bez linii `event:` (nazwa w polu `event`),
//!   `: keepalive` co 10 s. Po zerwaniu strumienia rejestr przechodzi na odpytywanie stanu.
//! - **Błędy** jako `BladBramy`: `niedostepna` (połączenie, czas, 502/503/504; `dotarlo` = żądanie mogło dojść),
//!   `limit` (429, `ponow_za` z `Retry-After`), `klucz` (401/403), `odrzucone` (400/404/413/422), `brak` (404),
//!   `konflikt`/`nieaktywny` (409; `typ` niesie kod bramy).
//! - **Ścieżki.** Id sesji i przebiegu sprawdzane przed złożeniem URL-a; klient bez proxy środowiska (`no_proxy`) i
//!   bez przekierowań, więc klucz nie wyjdzie przez obce proxy.

use std::fmt;
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::system;
use regex::Regex;
use reqwest::Method;
use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

static PROFIL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[a-z0-9-]+\z").expect("PROFIL_RE"));
static SESJA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_.:-]{1,128}\z").expect("SESJA_RE"));
static PRZEBIEG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_-]{1,128}\z").expect("PRZEBIEG_RE"));

pub(crate) const CIALO_MAX: usize = 9_500_000;
const CZAS: Duration = Duration::from_secs(15);
const CZAS_POLACZENIA: Duration = Duration::from_secs(3);
const CZAS_ODCZYTU_ZDARZEN: Duration = Duration::from_secs(30);
const OK_DOMYSLNE: &[u16] = &[200, 201, 202];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BladBramy {
    pub(crate) kod: String,
    pub(crate) komunikat: String,
    pub(crate) status: Option<u16>,
    pub(crate) ponow_za: Option<f64>,
    pub(crate) typ: Option<String>,
    pub(crate) dotarlo: bool,
}

impl BladBramy {
    fn nowy(kod: &str, komunikat: impl Into<String>) -> Self {
        Self {
            kod: kod.to_owned(),
            komunikat: komunikat.into(),
            status: None,
            ponow_za: None,
            typ: None,
            dotarlo: false,
        }
    }

    fn niedostepna(nazwa: &str, dotarlo: bool) -> Self {
        Self {
            kod: "niedostepna".to_owned(),
            komunikat: nazwa.to_owned(),
            status: None,
            ponow_za: None,
            typ: None,
            dotarlo,
        }
    }

    fn z_odpowiedzi(kod: &str, komunikat: String, status: u16, typ: String) -> Self {
        Self {
            kod: kod.to_owned(),
            komunikat,
            status: Some(status),
            ponow_za: None,
            typ: Some(typ),
            dotarlo: false,
        }
    }

    fn ze_statusem(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }
}

impl fmt::Display for BladBramy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.komunikat.is_empty() {
            f.write_str(&self.kod)
        } else {
            f.write_str(&self.komunikat)
        }
    }
}

impl std::error::Error for BladBramy {}

type Klucze = std::collections::HashMap<String, (std::time::Instant, String)>;

/// Wspólny klient HTTP i SSE bramy Hermesa.
#[derive(Clone)]
pub(crate) struct Brama {
    api_base: String,
    home: Arc<std::path::PathBuf>,
    klucze: Arc<std::sync::Mutex<Klucze>>,
    http: Arc<RwLock<Option<reqwest::Client>>>,
}

impl fmt::Debug for Brama {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Brama")
            .field("api_base", &self.api_base)
            .finish_non_exhaustive()
    }
}

struct Odpowiedz {
    status: u16,
    naglowki: HeaderMap,
    cialo: Vec<u8>,
}

enum CialoZadania<'a> {
    Brak,
    Json(&'a Value),
    Bajty(&'a [u8]),
}

/// Ostatnia wartość `nazwa` z pliku `.env`. Pusta ostatnia linia znaczy brak, tak samo jak dla nadzorcy
/// (`nadzorca::api_bramy`): wcześniejsza wartość wskazałaby klucz albo port, którego brama nie używa.
fn wartosc_env(plik: &std::path::Path, nazwa: &str) -> Option<String> {
    std::fs::read_to_string(plik)
        .ok()?
        .lines()
        .rev()
        .find_map(|linia| {
            let (k, v) = linia.split_once('=')?;
            let k = k.trim();
            (k.strip_prefix("export ").unwrap_or(k).trim() == nazwa)
                .then(|| v.trim().trim_matches('"').trim_matches('\'').to_owned())
        })
        .filter(|v| !v.is_empty())
}

/// Profil domyślny ma dwie nazwy (`""` i `default`), a jeden plik z kluczem.
fn nazwa_profilu(agent: &str) -> &str {
    if agent.is_empty() { "default" } else { agent }
}

/// Adres API bramy: `JARVO_HQ_API_BASE`, inaczej port, który instalator wpisał bramie do `<dane>/.env`.
pub(crate) fn adres_api(home: &std::path::Path) -> String {
    if let Some(adres) = std::env::var("JARVO_HQ_API_BASE").ok().filter(|v| !v.is_empty()) {
        return adres;
    }
    let port = wartosc_env(&home.join(".env"), "API_SERVER_PORT")
        .or_else(|| std::env::var("API_SERVER_PORT").ok())
        .unwrap_or_else(|| "8642".to_owned());
    format!("http://127.0.0.1:{port}")
}

impl Brama {
    pub(crate) fn z_profilami(home: std::path::PathBuf) -> Self {
        let api = adres_api(&home);
        let http = reqwest::Client::builder()
            .use_rustls_tls()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CZAS_POLACZENIA)
            .pool_max_idle_per_host(20)
            .build()
            .expect("budowa klienta HTTP bramy");
        Self {
            api_base: api.trim_end_matches('/').to_owned(),
            home: Arc::new(home),
            klucze: Arc::default(),
            http: Arc::new(RwLock::new(Some(http))),
        }
    }

    pub(crate) fn zapomnij_klucze(&self, agent: &str) {
        self.klucze
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(nazwa_profilu(agent));
    }

    /// Błąd odpowiedzi bramy. Po odrzuceniu klucza następne żądanie czyta go z pliku od nowa.
    fn odmowa(&self, agent: &str, odp: &Odpowiedz) -> BladBramy {
        if matches!(odp.status, 401 | 403) {
            self.zapomnij_klucze(agent);
        }
        blad_odpowiedzi(odp)
    }

    /// Pamięta tylko znaleziony klucz: brak sprawdza w pliku za każdym razem, bo instalator mógł go właśnie dopisać.
    fn czytaj_klucz(&self, agent: &str) -> Option<String> {
        let agent = nazwa_profilu(agent);
        let mut klucze = self.klucze.lock().ok()?;
        if let Some((czas, klucz)) = klucze.get(agent)
            && czas.elapsed() < Duration::from_secs(60)
        {
            return Some(klucz.clone());
        }
        let plik = match agent {
            "default" => self.home.join(".env"),
            nazwa if PROFIL_RE.is_match(nazwa) => self.home.join("profiles").join(nazwa).join(".env"),
            _ => return None,
        };
        let Some(klucz) = wartosc_env(&plik, "API_SERVER_KEY") else {
            klucze.remove(agent);
            return None;
        };
        klucze.insert(agent.to_owned(), (std::time::Instant::now(), klucz.clone()));
        Some(klucz)
    }

    fn klient(&self) -> Result<reqwest::Client, BladBramy> {
        let blokada = self
            .http
            .read()
            .map_err(|_| BladBramy::niedostepna("RuntimeError", false))?;
        blokada
            .as_ref()
            .cloned()
            .ok_or_else(|| BladBramy::niedostepna("RuntimeError", false))
    }

    fn cel(&self, agent: &str) -> Result<(String, String), BladBramy> {
        let base = if agent.is_empty() || agent == "default" {
            self.api_base.clone()
        } else if PROFIL_RE.is_match(agent) {
            format!("{}/p/{agent}", self.api_base)
        } else {
            let nazwa = system::repr_napisu(agent);
            return Err(BladBramy::nowy("odrzucone", format!("zła nazwa profilu {nazwa}")));
        };
        let klucz = match self.czytaj_klucz(agent) {
            Some(klucz) if !klucz.is_empty() => klucz,
            _ => {
                return Err(BladBramy::nowy(
                    "klucz",
                    format!("profil {agent} nie ma API_SERVER_KEY w .env"),
                ));
            }
        };
        Ok((base, format!("Bearer {klucz}")))
    }

    async fn zadanie(
        &self,
        metoda: Method,
        agent: &str,
        sciezka: &str,
        cialo: CialoZadania<'_>,
        naglowki_dodatkowe: &[(&str, &str)],
        ok: &[u16],
    ) -> Result<Odpowiedz, BladBramy> {
        let (base, autoryzacja) = self.cel(agent)?;
        let autoryzacja = naglowek_wartosc(&autoryzacja)?;
        let url = format!("{base}{sciezka}");
        let klient = self.klient()?;
        let mut naglowki = HeaderMap::new();
        naglowki.insert(header::AUTHORIZATION, autoryzacja);
        for &(nazwa, wartosc) in naglowki_dodatkowe {
            let nazwa = HeaderName::from_bytes(nazwa.as_bytes())
                .map_err(|_| BladBramy::niedostepna("LocalProtocolError", true))?;
            naglowki.insert(nazwa, naglowek_wartosc(wartosc)?);
        }
        let cialo = match cialo {
            CialoZadania::Brak => None,
            CialoZadania::Bajty(dane) => {
                naglowki.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
                Some(dane.to_vec())
            }
            CialoZadania::Json(wartosc) => {
                let dane =
                    serde_json::to_vec(wartosc).map_err(|e| BladBramy::nowy("odrzucone", format!("błąd JSON: {e}")))?;
                naglowki.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
                Some(dane)
            }
        };
        let mut zadanie = klient.request(metoda, url.as_str()).headers(naglowki).timeout(CZAS);
        if let Some(dane) = cialo {
            zadanie = zadanie.body(dane);
        }
        let odpowiedz = zadanie.send().await.map_err(blad_transportu)?;
        let status = odpowiedz.status().as_u16();
        let naglowki_odp = odpowiedz.headers().clone();
        let cialo_odp = odpowiedz.bytes().await.map_err(blad_transportu)?.to_vec();
        let odp = Odpowiedz {
            status,
            naglowki: naglowki_odp,
            cialo: cialo_odp,
        };
        if !ok.contains(&status) {
            return Err(self.odmowa(agent, &odp));
        }
        Ok(odp)
    }

    /// Bazowy adres bramy (bez końcowego „/”).
    pub(crate) fn api_base(&self) -> &str {
        &self.api_base
    }

    /// Nagłówek `Authorization: Bearer …` profilu; `None` = brak klucza. Wartość nie trafia do dziennika ani wyniku.
    pub(crate) fn autoryzacja(&self, agent: &str) -> Option<String> {
        self.czytaj_klucz(agent)
            .filter(|klucz| !klucz.is_empty())
            .map(|klucz| format!("Bearer {klucz}"))
    }

    pub(crate) async fn zamknij(&self) {
        if let Ok(mut blokada) = self.http.write() {
            drop(blokada.take());
        }
    }

    // ------------------------------------------------------------------------------------------- sesje
    pub(crate) async fn utworz_sesje(&self, agent: &str, sid: &str, tytul: &str) -> Result<String, BladBramy> {
        sprawdz_sesje(sid)?;
        for proba in 0..2 {
            let t = if proba == 0 {
                tytul.to_owned()
            } else {
                let sufiks = losowy_sufiks()?;
                format!("{tytul} · {sufiks}")
            };
            let cialo = json!({"id": sid, "title": t});
            match self
                .zadanie(
                    Method::POST,
                    agent,
                    "/api/sessions",
                    CialoZadania::Json(&cialo),
                    &[],
                    OK_DOMYSLNE,
                )
                .await
            {
                Ok(_) => return Ok(sid.to_owned()),
                Err(e) => {
                    if e.status == Some(409) {
                        return Ok(sid.to_owned());
                    }
                    if e.status == Some(400) && e.typ.as_deref() == Some("invalid_title") && proba == 0 {
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        Ok(sid.to_owned())
    }

    pub(crate) async fn zmien_sesje(&self, agent: &str, sid: &str, pola: &Value) -> Result<Value, BladBramy> {
        sprawdz_sesje(sid)?;
        let ma_tytul = pola.as_object().is_some_and(|m| m.contains_key("title"));
        for proba in 0..2 {
            let mut p = pola.as_object().cloned().unwrap_or_default();
            let tytul = if proba == 1 && ma_tytul {
                p.get("title").cloned()
            } else {
                None
            };
            if let Some(tytul) = tytul {
                let tekst = tekst_pythona(&tytul);
                let sufiks = losowy_sufiks()?;
                p.insert("title".to_owned(), Value::String(format!("{tekst} · {sufiks}")));
            }
            let cialo = Value::Object(p);
            let sciezka = format!("/api/sessions/{sid}");
            match self
                .zadanie(
                    Method::PATCH,
                    agent,
                    &sciezka,
                    CialoZadania::Json(&cialo),
                    &[],
                    OK_DOMYSLNE,
                )
                .await
            {
                Ok(odp) => return json_odpowiedzi(&odp),
                Err(e) => {
                    if e.status == Some(400) && e.typ.as_deref() == Some("invalid_title") && proba == 0 && ma_tytul {
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        Ok(Value::Object(Map::new()))
    }

    /// Kasuje sesję z jej sesjami potomnymi (kompresja, podagenci). Sesja, której już nie ma, to też sukces.
    pub(crate) async fn usun_sesje(&self, agent: &str, sid: &str) -> Result<(), BladBramy> {
        sprawdz_sesje(sid)?;
        let sciezka = format!("/api/sessions/{sid}");
        self.zadanie(Method::DELETE, agent, &sciezka, CialoZadania::Brak, &[], &[200, 404])
            .await
            .map(drop)
    }

    // ------------------------------------------------------------------------------------------- przebiegi
    pub(crate) async fn start(&self, agent: &str, cialo_: &Value, idem: &str) -> Result<Value, BladBramy> {
        let tresc = cialo_json(cialo_);
        if tresc.len() > CIALO_MAX {
            return Err(BladBramy {
                kod: "odrzucone".to_owned(),
                komunikat: "ciało za duże".to_owned(),
                status: Some(413),
                ponow_za: None,
                typ: Some("za_duze".to_owned()),
                dotarlo: false,
            });
        }
        let odp = self
            .zadanie(
                Method::POST,
                agent,
                "/v1/runs",
                CialoZadania::Bajty(tresc.as_slice()),
                &[("idempotency-key", idem)],
                OK_DOMYSLNE,
            )
            .await?;
        json_odpowiedzi(&odp)
    }

    pub(crate) async fn opcje_modeli(&self, agent: &str, odswiez: bool) -> Result<Value, BladBramy> {
        let sciezka = if odswiez {
            "/api/model/options?refresh=1"
        } else {
            "/api/model/options"
        };
        let odp = self
            .zadanie(Method::GET, agent, sciezka, CialoZadania::Brak, &[], &[200])
            .await?;
        json_odpowiedzi(&odp)
    }

    pub(crate) async fn stan(&self, agent: &str, run_id: &str) -> Result<Value, BladBramy> {
        sprawdz_przebieg(run_id)?;
        let sciezka = format!("/v1/runs/{run_id}");
        let odp = self
            .zadanie(Method::GET, agent, &sciezka, CialoZadania::Brak, &[], OK_DOMYSLNE)
            .await?;
        json_odpowiedzi(&odp)
    }

    pub(crate) async fn stop(&self, agent: &str, run_id: &str) -> Result<Value, BladBramy> {
        sprawdz_przebieg(run_id)?;
        let cialo = Value::Object(Map::new());
        let sciezka = format!("/v1/runs/{run_id}/stop");
        let odp = self
            .zadanie(
                Method::POST,
                agent,
                &sciezka,
                CialoZadania::Json(&cialo),
                &[],
                OK_DOMYSLNE,
            )
            .await?;
        json_odpowiedzi(&odp)
    }

    /// Potwierdza turę urwaną restartem bramy (`status: "unknown"` w `stan`): Hermes zamyka ją jako przerwaną, bez
    /// powtarzania, i wznawia rozmowę, którą za nią wstrzymał.
    pub(crate) async fn potwierdz_przerwana(&self, agent: &str, run_id: &str, stan: &Value) -> Result<(), BladBramy> {
        sprawdz_przebieg(run_id)?;
        let cialo = json!({
            "admission_id": stan["admission_id"],
            "execution_generation": stan["execution_generation"],
        });
        let sciezka = format!("/v1/runs/{run_id}/resolve-unknown");
        self.zadanie(
            Method::POST,
            agent,
            &sciezka,
            CialoZadania::Json(&cialo),
            &[],
            OK_DOMYSLNE,
        )
        .await
        .map(drop)
    }

    pub(crate) async fn zgoda(
        &self,
        agent: &str,
        run_id: &str,
        wybor: &str,
        request_id: &str,
    ) -> Result<Value, BladBramy> {
        let stan = self.stan(agent, run_id).await?;
        let mut cialo = Map::new();
        cialo.insert("choice".to_owned(), Value::String(wybor.to_owned()));
        cialo.insert("request_id".to_owned(), Value::String(request_id.to_owned()));
        if let Some(pokolenie) = stan.get("execution_generation").filter(|v| v.is_i64() || v.is_u64()) {
            cialo.insert("execution_generation".to_owned(), Value::clone(pokolenie));
        }
        sprawdz_przebieg(run_id)?;
        let cialo = Value::Object(cialo);
        let sciezka = format!("/v1/runs/{run_id}/approval");
        let odp = self
            .zadanie(
                Method::POST,
                agent,
                &sciezka,
                CialoZadania::Json(&cialo),
                &[],
                OK_DOMYSLNE,
            )
            .await?;
        json_odpowiedzi(&odp)
    }

    pub(crate) async fn dopisz(&self, agent: &str, run_id: &str, tekst: &str) -> Result<Value, BladBramy> {
        sprawdz_przebieg(run_id)?;
        let cialo = json!({"input": tekst});
        let sciezka = format!("/v1/runs/{run_id}/steer");
        let odp = self
            .zadanie(
                Method::POST,
                agent,
                &sciezka,
                CialoZadania::Json(&cialo),
                &[],
                OK_DOMYSLNE,
            )
            .await?;
        json_odpowiedzi(&odp)
    }

    /// Pytanie do wtyczki `jarvo-sesje` w bramie o dopisek po końcu tury (`sesje/plugin/dopiski.py`): `weszla`,
    /// `wycofany` (czekał w buforze i brama już go nie wykona) albo `brak`.
    pub(crate) async fn odbierz_dopisek(&self, znak: &str) -> Result<String, BladBramy> {
        let odp = self
            .zadanie(
                Method::POST,
                "default",
                "/jarvo/dopisek/odbierz",
                CialoZadania::Json(&json!({"znak": znak})),
                &[],
                OK_DOMYSLNE,
            )
            .await?;
        Ok(json_odpowiedzi(&odp)?["los"].as_str().unwrap_or("").to_owned())
    }

    /// Szkic pisanej wiadomości do wtyczki `jarvo-sesje` w bramie (docs/WIEDZA.md §7). Trasa stoi poza prefiksem
    /// profilu, więc profil idzie w ciele. Agent `s:<klucz>` to sesja omp (Operator, Kernel): notatki są z jej bazy, a
    /// szybki model z profilu Jarva.
    pub(crate) async fn szkic(
        &self,
        agent: &str,
        klucz: &str,
        nr: u64,
        tekst: &str,
        watek: Option<&str>,
    ) -> Result<(), BladBramy> {
        let (profil, sesja) = match agent.strip_prefix("s:") {
            Some(sesja) => ("jarvo", Some(sesja)),
            None => (agent, None),
        };
        let cialo = json!({"profil": profil, "klucz": klucz, "nr": nr, "tekst": tekst, "watek": watek, "sesja": sesja});
        self.zadanie(
            Method::POST,
            "default",
            "/jarvo/szkic",
            CialoZadania::Json(&cialo),
            &[],
            &[204],
        )
        .await
        .map(drop)
    }

    pub(crate) fn zdarzenia(
        &self,
        agent: &str,
        run_id: &str,
    ) -> impl Stream<Item = Result<Value, BladBramy>> + Send + Unpin + 'static {
        let brama = self.clone();
        let agent = agent.to_owned();
        let run_id = run_id.to_owned();
        let strumien_zdarzen = async_stream::try_stream! {
            let (base, autoryzacja) = brama.cel(&agent)?;
            sprawdz_przebieg(&run_id)?;
            let autoryzacja = naglowek_wartosc(&autoryzacja)?;
            let klient = brama.klient()?;
            let url = format!("{base}/v1/runs/{run_id}/events");
            let mut naglowki = HeaderMap::new();
            naglowki.insert(header::AUTHORIZATION, autoryzacja);
            naglowki.insert(header::ACCEPT, HeaderValue::from_static("text/event-stream"));
            let zadanie = klient.get(url.as_str()).headers(naglowki);
            let wysylka = tokio::time::timeout(CZAS_ODCZYTU_ZDARZEN, zadanie.send()).await;
            let odpowiedz = match wysylka {
                Ok(wynik) => wynik.map_err(blad_transportu)?,
                Err(_) => Err::<reqwest::Response, BladBramy>(BladBramy::niedostepna(
                    "ReadTimeout",
                    true,
                ))?,
            };
            let status = odpowiedz.status().as_u16();
            if status != 200 {
                let naglowki_odp = odpowiedz.headers().clone();
                let odczyt = tokio::time::timeout(CZAS_ODCZYTU_ZDARZEN, odpowiedz.bytes()).await;
                let cialo = match odczyt {
                    Ok(wynik) => wynik.map_err(blad_transportu)?.to_vec(),
                    Err(_) => Err::<Vec<u8>, BladBramy>(BladBramy::niedostepna(
                        "ReadTimeout",
                        true,
                    ))?,
                };
                let odp = Odpowiedz {
                    status,
                    naglowki: naglowki_odp,
                    cialo,
                };
                Err::<(), BladBramy>(brama.odmowa(&agent, &odp))?;
            } else {
                let mut strumien = Box::pin(odpowiedz.bytes_stream());
                let mut dekoder = DekoderLinii::nowy();
                let mut parser = ParserSse::nowy();
                loop {
                    let nastepny =
                        tokio::time::timeout(CZAS_ODCZYTU_ZDARZEN, strumien.next()).await;
                    let chunk = match nastepny {
                        Ok(Some(wynik)) => Some(wynik.map_err(blad_transportu)?),
                        Ok(None) => None,
                        Err(_) => {
                            Err::<(), BladBramy>(BladBramy::niedostepna("ReadTimeout", true))?;
                            None
                        }
                    };
                    let Some(chunk) = chunk else {
                        break;
                    };
                    for linia in dekoder.dodaj(&chunk) {
                        if let Some(ev) = parser.linia(&linia) {
                            yield ev;
                        }
                    }
                }
                for linia in dekoder.koniec() {
                    if let Some(ev) = parser.linia(&linia) {
                        yield ev;
                    }
                }
                if let Some(ev) = parser.koniec() {
                    yield ev;
                }
            }
        };
        Box::pin(strumien_zdarzen)
    }
}

fn naglowek_wartosc(wartosc: &str) -> Result<HeaderValue, BladBramy> {
    HeaderValue::from_str(wartosc).map_err(|_| BladBramy::niedostepna("LocalProtocolError", true))
}

fn sprawdz_sesje(sid: &str) -> Result<(), BladBramy> {
    if !SESJA_RE.is_match(sid) || sid == "." || sid == ".." {
        return Err(BladBramy::nowy("odrzucone", "zły identyfikator sesji"));
    }
    Ok(())
}

fn sprawdz_przebieg(run_id: &str) -> Result<(), BladBramy> {
    if !PRZEBIEG_RE.is_match(run_id) {
        return Err(BladBramy::nowy("odrzucone", "zły identyfikator przebiegu"));
    }
    Ok(())
}

fn losowy_sufiks() -> Result<String, BladBramy> {
    jarvo_logika_panelu::hq_kontekst::kod()
        .map_err(|e| BladBramy::nowy("odrzucone", format!("brak losowego sufiksu: {e}")))
}

/// Ciało `POST /v1/runs`. `instructions` tylko w zwykłej rozmowie; `model` i `provider` tylko z wyboru `/model`
/// w panelu; `/effort` i `/fast` idą jako `model_options.reasoning_effort` i `model_options.fast`.
pub(crate) fn cialo(
    sesja_id: &str,
    wejscie: &Value,
    autor: Option<&Value>,
    model: Option<&Value>,
    instrukcje: Option<&str>,
) -> Value {
    let mut out = Map::new();
    out.insert("input".to_owned(), Value::clone(wejscie));
    out.insert("session_id".to_owned(), Value::String(sesja_id.to_owned()));
    if let Some(tekst) = instrukcje.filter(|t| !t.is_empty()) {
        out.insert("instructions".to_owned(), Value::String(tekst.to_owned()));
    }
    if let Some(a) = autor.filter(|v| prawdziwa(v)) {
        out.insert("author".to_owned(), Value::clone(a));
    }
    if let Some(m) = model.filter(|v| prawdziwa(v)) {
        if let Some(wartosc) = m.get("model").filter(|v| prawdziwa(v)) {
            out.insert("model".to_owned(), Value::String(tekst_pythona(wartosc)));
            if let Some(dostawca) = m.get("provider").filter(|v| prawdziwa(v)) {
                out.insert("provider".to_owned(), Value::String(tekst_pythona(dostawca)));
            }
        }
        let mut opcje = Map::new();
        if let Some(wysilek) = m.get("wysilek").filter(|v| prawdziwa(v)) {
            opcje.insert("reasoning_effort".to_owned(), Value::String(tekst_pythona(wysilek)));
        }
        if let Some(Value::Bool(fast)) = m.get("fast") {
            opcje.insert("fast".to_owned(), Value::Bool(*fast));
        }
        if !opcje.is_empty() {
            out.insert("model_options".to_owned(), Value::Object(opcje));
        }
    }
    Value::Object(out)
}

pub(crate) fn cialo_json(c: &Value) -> Vec<u8> {
    serde_json::to_vec(c).expect("serializacja ciała JSON")
}

/// Odcisk ciała (kanoniczny JSON, klucze posortowane): ponowienie musi dać ten sam.
pub(crate) fn cialo_sha(c: &Value) -> String {
    let posortowane = posortuj_klucze(c);
    let dane = serde_json::to_vec(&posortowane).expect("serializacja ciała JSON");
    let suma = Sha256::digest(&dane);
    const ZNAKI: &[u8; 16] = b"0123456789abcdef";
    let mut wynik = String::with_capacity(suma.len() * 2);
    for &bajt in suma.iter() {
        wynik.push(char::from(ZNAKI[(bajt >> 4) as usize]));
        wynik.push(char::from(ZNAKI[(bajt & 0x0f) as usize]));
    }
    wynik
}

fn posortuj_klucze(v: &Value) -> Value {
    match v {
        Value::Object(mapa) => {
            let mut klucze: Vec<&String> = mapa.keys().collect();
            klucze.sort();
            let mut wynik = Map::new();
            for klucz in klucze {
                if let Some(wartosc) = mapa.get(klucz.as_str()) {
                    wynik.insert(klucz.clone(), posortuj_klucze(wartosc));
                }
            }
            Value::Object(wynik)
        }
        Value::Array(lista) => Value::Array(lista.iter().map(posortuj_klucze).collect()),
        _ => Value::clone(v),
    }
}

fn skroc_znaki(tekst: &str, ile: usize) -> String {
    tekst.chars().take(ile).collect()
}

fn pierwsza_prawdziwa<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Option<&'a Value> {
    match a {
        Some(v) if prawdziwa(v) => Some(v),
        _ => match b {
            Some(v) if prawdziwa(v) => Some(v),
            _ => None,
        },
    }
}

fn blad_z(odp: &Odpowiedz) -> (String, String) {
    let d: Value = match serde_json::from_slice(&odp.cialo) {
        Ok(v) => v,
        Err(_) => {
            let tekst = String::from_utf8_lossy(&odp.cialo);
            return (skroc_znaki(&tekst, 200), String::new());
        }
    };
    let mapa = match &d {
        Value::Object(m) => m,
        _ => return (skroc_znaki(&tekst_pythona(&d), 300), String::new()),
    };
    let mut e = mapa.get("error");
    if matches!(e, None | Some(Value::Null)) && mapa.contains_key("detail") {
        e = mapa.get("detail");
    }
    match e {
        Some(Value::Object(m)) => {
            let wiadomosc = pierwsza_prawdziwa(m.get("message"), m.get("detail"));
            let komunikat = skroc_znaki(&wiadomosc.map(tekst_pythona).unwrap_or_default(), 300);
            let kod = pierwsza_prawdziwa(m.get("code"), m.get("type"));
            let typ = kod.map(tekst_pythona).unwrap_or_default();
            (komunikat, typ)
        }
        Some(v) => {
            let komunikat = if prawdziwa(v) {
                skroc_znaki(&tekst_pythona(v), 300)
            } else {
                String::new()
            };
            (komunikat, String::new())
        }
        None => (String::new(), String::new()),
    }
}

fn ponow_za(naglowki: &HeaderMap) -> f64 {
    let tekst = match naglowki.get("retry-after").and_then(|v| v.to_str().ok()) {
        Some(t) if !t.is_empty() => t,
        _ => return 1.0,
    };
    match tekst.trim().parse::<f64>() {
        Ok(x) => x.max(0.0),
        Err(_) => 1.0,
    }
}

fn blad_odpowiedzi(odp: &Odpowiedz) -> BladBramy {
    let (komunikat, typ) = blad_z(odp);
    let status = odp.status;
    match status {
        429 => {
            let typ = if typ.is_empty() {
                "rate_limit_exceeded".to_owned()
            } else {
                typ
            };
            BladBramy {
                kod: "limit".to_owned(),
                komunikat,
                status: Some(status),
                ponow_za: Some(ponow_za(&odp.naglowki)),
                typ: Some(typ),
                dotarlo: false,
            }
        }
        401 | 403 => BladBramy::z_odpowiedzi("klucz", komunikat, status, typ),
        // żądanie mogło dojść: pośrednik oddaje te kody także wtedy, gdy brama już przyjęła turę
        502..=504 => BladBramy {
            dotarlo: true,
            ..BladBramy::z_odpowiedzi("niedostepna", komunikat, status, typ)
        },
        409 => {
            let kod = if typ == "run_not_active" || typ == "run_not_accepting_steer" {
                "nieaktywny"
            } else {
                "konflikt"
            };
            BladBramy::z_odpowiedzi(kod, komunikat, status, typ)
        }
        404 => BladBramy::z_odpowiedzi("brak", komunikat, status, typ),
        _ => BladBramy::z_odpowiedzi("odrzucone", komunikat, status, typ),
    }
}

fn blad_transportu(blad: reqwest::Error) -> BladBramy {
    let (nazwa, dotarlo) = if blad.is_timeout() {
        if blad.is_connect() {
            ("ConnectTimeout", false)
        } else {
            ("ReadTimeout", true)
        }
    } else if blad.is_connect() {
        ("ConnectError", false)
    } else if blad.is_decode() {
        ("DecodingError", true)
    } else if blad.is_body() {
        ("ReadError", true)
    } else {
        ("RemoteProtocolError", true)
    };
    BladBramy::niedostepna(nazwa, dotarlo)
}

fn json_odpowiedzi(odp: &Odpowiedz) -> Result<Value, BladBramy> {
    match serde_json::from_slice::<Value>(&odp.cialo) {
        Ok(Value::Object(mapa)) => Ok(Value::Object(mapa)),
        Ok(_) => Ok(Value::Object(Map::new())),
        Err(_) => Err(BladBramy::nowy("odrzucone", "brama nie zwróciła JSON-a").ze_statusem(odp.status)),
    }
}

struct DekoderLinii {
    bajty: Vec<u8>,
    tekst: String,
}

impl DekoderLinii {
    fn nowy() -> Self {
        Self {
            bajty: Vec::new(),
            tekst: String::new(),
        }
    }

    fn dodaj(&mut self, dane: &[u8]) -> Vec<String> {
        self.bajty.extend_from_slice(dane);
        self.dekoduj(false);
        self.linie(false)
    }

    fn koniec(&mut self) -> Vec<String> {
        self.dekoduj(true);
        self.linie(true)
    }

    fn dekoduj(&mut self, koniec: bool) {
        let bajty = std::mem::take(&mut self.bajty);
        let mut i = 0;
        while i < bajty.len() {
            match std::str::from_utf8(&bajty[i..]) {
                Ok(tekst) => {
                    self.tekst.push_str(tekst);
                    break;
                }
                Err(blad) => {
                    let dobrze = blad.valid_up_to();
                    if dobrze > 0 {
                        let tekst = std::str::from_utf8(&bajty[i..i + dobrze]).unwrap_or("");
                        self.tekst.push_str(tekst);
                        i += dobrze;
                    }
                    match blad.error_len() {
                        Some(dlugosc) => {
                            self.tekst.push('\u{FFFD}');
                            i += dlugosc;
                        }
                        None => {
                            if koniec {
                                self.tekst.push('\u{FFFD}');
                            } else {
                                self.bajty.extend_from_slice(&bajty[i..]);
                            }
                            break;
                        }
                    }
                }
            }
        }
    }

    fn linie(&mut self, koniec: bool) -> Vec<String> {
        let mut wynik = Vec::new();
        let mut od = 0usize;
        let mut i = 0usize;
        let bajty = self.tekst.as_bytes();
        while i < bajty.len() {
            match bajty[i] {
                b'\n' => {
                    wynik.push(self.tekst[od..i].to_owned());
                    i += 1;
                    od = i;
                }
                b'\r' => {
                    if i + 1 < bajty.len() {
                        wynik.push(self.tekst[od..i].to_owned());
                        i += if bajty[i + 1] == b'\n' { 2 } else { 1 };
                        od = i;
                    } else if koniec {
                        wynik.push(self.tekst[od..i].to_owned());
                        i += 1;
                        od = i;
                    } else {
                        break;
                    }
                }
                _ => i += 1,
            }
        }
        if od > 0 {
            self.tekst.replace_range(..od, "");
        }
        if koniec && !self.tekst.is_empty() {
            wynik.push(std::mem::take(&mut self.tekst));
        }
        wynik
    }
}

struct ParserSse {
    dane: Vec<String>,
}

impl ParserSse {
    fn nowy() -> Self {
        Self { dane: Vec::new() }
    }

    fn linia(&mut self, linia: &str) -> Option<Value> {
        if linia.is_empty() {
            return self.zbierz();
        }
        if linia.starts_with(':') {
            return None;
        }
        let (pole, wartosc) = match linia.split_once(':') {
            Some((p, w)) => (p, w),
            None => (linia, ""),
        };
        if pole == "data" {
            let wartosc = wartosc.strip_prefix(' ').unwrap_or(wartosc);
            self.dane.push(wartosc.to_owned());
        }
        None
    }

    fn zbierz(&mut self) -> Option<Value> {
        if self.dane.is_empty() {
            return None;
        }
        let surowe = self.dane.join("\n");
        self.dane.clear();
        match serde_json::from_str::<Value>(&surowe) {
            Ok(ev) if ev.is_object() => Some(ev),
            _ => None,
        }
    }

    fn koniec(&mut self) -> Option<Value> {
        self.zbierz()
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    /// Brama, która na każde żądanie odpowiada `status`, i jej klient.
    async fn brama_z_odpowiedzia(status: u16) -> (tempfile::TempDir, Brama) {
        let trasy = axum::Router::new()
            .fallback(move || async move { (axum::http::StatusCode::from_u16(status).unwrap(), "{}") });
        let nasluch = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = nasluch.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(nasluch, trasy).await });
        let dom = tempfile::tempdir().unwrap();
        zapisz_env(dom.path(), &format!("API_SERVER_KEY=stary\nAPI_SERVER_PORT={port}\n"));
        let brama = Brama::z_profilami(dom.path().to_path_buf());
        (dom, brama)
    }

    fn zapisz_env(kat: &std::path::Path, tresc: &str) {
        std::fs::create_dir_all(kat).unwrap();
        std::fs::write(kat.join(".env"), tresc).unwrap();
    }

    /// Neon 322.5: po 502, 503 i 504 tura może już trwać w bramie, więc Stop musi ją odszukać; odmowa bramy tury nie zaczyna.
    #[tokio::test]
    async fn blad_posrednika_znaczy_ze_tura_mogla_ruszyc() {
        for (status, kod, dotarlo) in [
            (502, "niedostepna", true),
            (503, "niedostepna", true),
            (504, "niedostepna", true),
            (429, "limit", false),
            (401, "klucz", false),
            (409, "konflikt", false),
            (422, "odrzucone", false),
        ] {
            let (_dom, brama) = brama_z_odpowiedzia(status).await;
            let blad = brama
                .start("default", &json!({"input": "x"}), "jarvo-p_1")
                .await
                .unwrap_err();
            assert_eq!(
                (blad.kod.as_str(), blad.status, blad.dotarlo),
                (kod, Some(status), dotarlo)
            );
        }
    }

    /// Neon 322.6: brak klucza nie zostaje w pamięci, a odrzucony klucz jest od razu czytany z pliku na nowo.
    #[tokio::test]
    async fn nowy_klucz_dziala_bez_czekania() {
        let (dom, brama) = brama_z_odpowiedzia(401).await;
        let klucz = |agent: &str| brama.autoryzacja(agent);
        assert_eq!(klucz("nowy"), None);
        zapisz_env(&dom.path().join("profiles/nowy"), "API_SERVER_KEY=pierwszy\n");
        assert_eq!(klucz("nowy").as_deref(), Some("Bearer pierwszy"));

        assert_eq!(klucz("").as_deref(), Some("Bearer stary"));
        zapisz_env(dom.path(), "API_SERVER_KEY=drugi\n");
        assert_eq!(
            klucz("default").as_deref(),
            Some("Bearer stary"),
            "klucz zostaje w pamięci"
        );
        assert_eq!(brama.stan("default", "run_1").await.unwrap_err().kod, "klucz");
        assert_eq!(klucz("").as_deref(), Some("Bearer drugi"));

        zapisz_env(dom.path(), "API_SERVER_KEY=trzeci\n");
        let odmowa = brama.zdarzenia("", "run_1").next().await.unwrap();
        assert_eq!(odmowa.unwrap_err().kod, "klucz");
        assert_eq!(klucz("default").as_deref(), Some("Bearer trzeci"));

        zapisz_env(dom.path(), "API_SERVER_KEY=czwarty\n");
        brama.zapomnij_klucze("");
        assert_eq!(klucz("default").as_deref(), Some("Bearer czwarty"));
    }

    /// Neon 322.10: pusta późniejsza linia kasuje wcześniejszą wartość, więc panel nie łączy się ze starym portem.
    #[test]
    fn w_env_liczy_sie_ostatnia_linia() {
        let dom = tempfile::tempdir().unwrap();
        let plik = dom.path().join(".env");
        for (tresc, wartosc) in [
            ("API_SERVER_PORT=9000\n", Some("9000")),
            ("API_SERVER_PORT=1\nexport API_SERVER_PORT='9000'\n", Some("9000")),
            ("API_SERVER_PORT=\nAPI_SERVER_PORT=9000\n", Some("9000")),
            ("API_SERVER_PORT=9000\nAPI_SERVER_PORT=\n", None),
            ("API_SERVER_PORT=9000\nAPI_SERVER_PORT=\"\"\n", None),
        ] {
            std::fs::write(&plik, tresc).unwrap();
            assert_eq!(wartosc_env(&plik, "API_SERVER_PORT").as_deref(), wartosc, "{tresc}");
        }
    }
}

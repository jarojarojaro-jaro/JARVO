//! Warunki startu tury Hermesa i kontekst (`hq/plugin/silnik.py`, `hq/plugin/przebiegi.py`):
//! dostawca i lokalny model przed wysyłką, automatyczny tryb lekki, blok kontekstu z `os_rozmowy`/`czytnik`,
//! rozmiar rozmowy, metryki lokalnego serwera i postęp ciszy. Bez Pythona; model lokalny przez `lokalne`,
//! dostawca przez styk Hermesa w `komendy`.

use super::*;
use std::ffi::OsStr;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_panelu::hq_scalanie;
use jarvo_logika_panelu::hq_sciezki;

const LOG_OGON: usize = 200_000;
pub(super) const PROG_STRESZCZANIA: f64 = 0.8;
const METRYKI_ODSTEP_S: f64 = 2.0;

fn streszczanie_w_logu(sciezka: &Path, sesje: &[String]) -> bool {
    let sesje: Vec<&str> = sesje.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    if sesje.is_empty() {
        return false;
    }
    let Ok(mut plik) = std::fs::File::open(sciezka) else {
        return false;
    };
    let rozmiar = plik.metadata().map(|m| m.len()).unwrap_or(0);
    let offset = rozmiar.saturating_sub(LOG_OGON as u64);
    if std::io::Seek::seek(&mut plik, std::io::SeekFrom::Start(offset)).is_err() {
        return false;
    }
    let mut dane = Vec::new();
    if std::io::Read::read_to_end(&mut plik, &mut dane).is_err() {
        return false;
    }
    let tekst = String::from_utf8_lossy(&dane);
    for w in tekst.lines().rev() {
        let z_sesja = sesje.iter().any(|s| {
            let z_spacja = format!("{w} ");
            z_spacja.contains(&format!("session={s} ")) || w.contains(&format!("\"session_id\":\"{s}\""))
        });
        if !z_sesja {
            continue;
        }
        if w.contains("context compression started:") {
            return true;
        }
        if w.contains("context compression done:") || w.contains("compression_attempt") || w.contains("Turn ended:") {
            return false;
        }
    }
    false
}

fn zaokr1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

fn nie_jarvo_tryb() -> Map<String, Value> {
    mapa_z_pol(vec![
        ("tryb", Value::String("pelny".to_owned())),
        ("wybor", Value::String("auto".to_owned())),
        ("zrodlo", Value::String("auto".to_owned())),
        ("powod_kod", Value::String("nie_jarvo".to_owned())),
        ("powod", Value::String("Pełny Jarvo".to_owned())),
        ("powod_en", Value::String("Full Jarvo".to_owned())),
        ("ostrzezenie", Value::String(String::new())),
        ("ostrzezenie_en", Value::String(String::new())),
        ("parametry_mld", Value::Null),
        ("aktywne_mld", Value::Null),
        ("okno", Value::Null),
        ("szacunek", Value::Bool(false)),
        ("nieznany_rozmiar", Value::Bool(false)),
        ("lokalny", Value::Bool(false)),
    ])
}

fn zbuduj_re_sciezek(home: &Path) -> Regex {
    let wzor = hq_sciezki::wzorzec(OsStr::new(hq_kontekst::WZOR_SCIEZKI), Some(home.as_os_str()));
    let tekst = wzor.to_string_lossy();
    Regex::new(&tekst).unwrap_or_else(|_| Regex::new(hq_kontekst::WZOR_SCIEZKI).expect("wzór ścieżek"))
}

async fn pozycje_kontekstu_async(home: PathBuf, db: Arc<Rozmowy<BazaSqlite>>, wid: String) -> Result<Vec<Value>, Blad> {
    match tokio::task::spawn_blocking(move || crate::os_rozmowy::pozycje_kontekstu(&home, db.as_ref(), &wid)).await {
        Ok(wynik) => wynik,
        Err(_) => Err(Blad::komunikat(Rodzaj::Runtime, "pozycje kontekstu")),
    }
}

struct BlokKontekstu<'a> {
    db: &'a Arc<Rozmowy<BazaSqlite>>,
    wid: &'a str,
    watek: &'a Map<String, Value>,
    p: &'a Map<String, Value>,
    payload: &'a Map<String, Value>,
    czl: &'a Map<String, Value>,
    teraz: f64,
    rola: &'a str,
    agent: &'a str,
}

impl Rejestr {
    pub(super) fn model_z_profilu(&self, agent: &str) -> (String, String) {
        crate::komendy::profil_model(self.wewn.home.as_path(), agent)
    }

    pub(super) fn dostawca_profilu(&self, agent: &str) -> String {
        self.model_z_profilu(agent).0
    }

    pub(crate) async fn sprawdz_dostawce(&self, agent: &str, slug: &str) -> Option<Map<String, Value>> {
        crate::komendy::sprawdz_dostawce_hermesa(agent, slug, &self.wewn.lokalne).await
    }

    pub(super) async fn model_lokalny(&self, chciany: &str) -> Option<Map<String, Value>> {
        self.wewn.lokalne.model_lokalny(chciany).await
    }

    pub(super) fn samonapraw_lokalny(&self, powod: &str) {
        let _ = self.wewn.lokalne.samonapraw_w_tle(powod);
    }

    pub(super) fn przerwij_lokalny(&self, p: &Map<String, Value>) {
        let dost = self.dostawca_przebiegu(p);
        let dost = dost.strip_prefix("custom:").unwrap_or(dost.as_str());
        if dost == "local-ai" {
            self.wewn.lokalne.przerwij_czytanie_w_tle();
        }
    }

    pub(super) fn lokalny_kontekst(&self, p: &Map<String, Value>) -> (String, String) {
        let model = self.model_przebiegu(p);
        let d = self.wewn.lokalne.ustawienie();
        let adres = if d.get("wlaczony").is_some_and(prawdziwa) {
            d.get("adres")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default()
        } else {
            String::new()
        };
        (model, adres)
    }

    pub(crate) async fn tryb_watku(&self, wid: &str, agent: &str) -> Map<String, Value> {
        if agent != "jarvo" || self.db().is_err() {
            return nie_jarvo_tryb();
        }
        let model = self.wybor_czlonka(wid, agent);
        self.wybierz_tryb(wid, agent, model.as_ref()).await
    }

    /// Jak `tryb_watku`, ale z modelem wybranym na starcie rozmowy, której nie ma jeszcze w bazie.
    pub(crate) async fn tryb_watku_z_modelem(
        &self,
        wid: &str,
        agent: &str,
        model: &Map<String, Value>,
    ) -> Map<String, Value> {
        if agent != "jarvo" || self.db().is_err() {
            return nie_jarvo_tryb();
        }
        self.wybierz_tryb(wid, agent, Some(model)).await
    }

    async fn wybierz_tryb(&self, wid: &str, agent: &str, model: Option<&Map<String, Value>>) -> Map<String, Value> {
        let wybor = self.tryb_czlonka(wid, agent);
        let mut dost = model
            .and_then(|m| m.get("provider"))
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let mut nazwa_m = model
            .and_then(|m| m.get("model"))
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let mial_provider = model.and_then(|m| m.get("provider")).is_some_and(prawdziwa);
        let bez_custom = |s: &str| s.strip_prefix("custom:").unwrap_or(s).to_owned();
        dost = bez_custom(&dost);
        if dost.is_empty() || nazwa_m.is_empty() {
            let (p_dost, p_mod) = self.model_z_profilu(agent);
            if dost.is_empty() {
                dost = bez_custom(&p_dost);
            }
            if nazwa_m.is_empty() {
                nazwa_m = p_mod;
            }
        }
        if !dost.is_empty()
            && dost != "local-ai"
            && !mial_provider
            && let Some(st_d) = self.sprawdz_dostawce(agent, &dost).await
            && matches!(st_d.get("dziala"), Some(Value::Bool(false)))
            && let Some(zast) = self.model_lokalny("").await
            && zast.get("provider").map(hq_rozmowy::tekst_z_value).as_deref() == Some("local-ai")
        {
            if let Some(nowy) = zast.get("model").map(hq_rozmowy::tekst_z_value)
                && !nowy.is_empty()
            {
                nazwa_m = nowy;
            }
            dost = "local-ai".to_owned();
        }
        let wynik = self.wewn.lokalne.tryb_dla(&nazwa_m, &dost, &wybor).await;
        wynik.as_object().cloned().unwrap_or_default()
    }

    pub(super) async fn zapewnij_lekki(&self) {
        if self.wewn.lokalne.zapewnij_lekki().await {
            self.wewn.brama.zapomnij_klucze(PROFIL_LEKKI);
        }
    }

    pub(super) async fn rozmiar_rozmowy(
        &self,
        agent: &str,
        rodowod: Vec<String>,
        wybrany: Option<Map<String, Value>>,
    ) -> Option<Map<String, Value>> {
        let home = self.wewn.home.clone();
        let agent_own = agent.to_owned();
        let rodowod_own = rodowod.clone();
        let wybrany_own = wybrany.clone();
        let wynik = tokio::task::spawn_blocking(move || {
            let znaki = crate::komendy::znaki_rozmowy(&home, &agent_own, &rodowod_own);
            let prawdziwy = rodowod_own
                .last()
                .map(|sesja| crate::komendy::prompt_z_logu(&home, &agent_own, sesja))
                .unwrap_or(0);
            let okno = crate::komendy::okno_modelu(&home, &agent_own, wybrany_own.as_ref())
                .get("okno")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let sciezka_logu = home.join("profiles").join(&agent_own).join("logs").join("agent.log");
            let streszcza = streszczanie_w_logu(&sciezka_logu, &rodowod_own);
            let kontekst = if prawdziwy != 0 { prawdziwy } else { (znaki + 3) / 4 };
            mapa_z_pol(vec![
                ("kontekst", Value::Number(kontekst.into())),
                ("okno", Value::Number(okno.into())),
                ("streszcza", Value::Bool(streszcza)),
            ])
        })
        .await;
        wynik.ok()
    }

    /// `None`: nie ma już czego wysyłać. Błąd: nie dało się zapisać treści, więc nie wolno wysyłać dalej.
    pub(super) async fn przygotuj_start(&self, pid: &str) -> Result<Option<Map<String, Value>>, BladSqlite> {
        let w_wysylce = || self.przebieg(pid).filter(|p| jako_tekst(p.get("stan")) == "wysylanie");
        let Some(mut p) = w_wysylce() else {
            return Ok(None);
        };
        if !p.get("cialo_sha").is_some_and(prawdziwa) {
            if !self.preflight_wysylki(pid).await? {
                return Ok(None);
            }
            let Some(np) = w_wysylce() else {
                return Ok(None);
            };
            p = np;
        }
        let payload = payload_map(&p);
        let ma_tekst = payload.get("tekst").is_some_and(prawdziwa);
        if !ma_tekst && !p.get("cialo_sha").is_some_and(prawdziwa) {
            let db = self.db()?;
            let wid = jako_tekst(p.get("watek_id"));
            let agent = jako_tekst(p.get("agent"));
            let rola = {
                let r = jako_tekst(p.get("rola"));
                if r.is_empty() { "rozmowa".to_owned() } else { r }
            };
            let czl = z_k(|k| db.zapewnij_czlonka(k, &wid, &agent, &rola)).unwrap_or_default();
            let teraz = zegar();
            let watek_ctx = db.watek(db.polaczenie(), &wid).ok().flatten().unwrap_or_default();
            let blok = self
                .zbuduj_blok_kontekstu(BlokKontekstu {
                    db: &db,
                    wid: &wid,
                    watek: &watek_ctx,
                    p: &p,
                    payload: &payload,
                    czl: &czl,
                    teraz,
                    rola: &rola,
                    agent: &agent,
                })
                .await;
            let prosba = payload
                .get("prosba")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default();
            let obrazy: Vec<Value> = payload
                .get("obrazy")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let wprost = !obrazy.is_empty() && self.obraz_wprost();
            let zlecenie = jako_tekst(p.get("zrodlo")) == "przekaz";
            let kod = hq_kontekst::kod().unwrap_or_default();
            let tekst = tekst_przebiegu_wew(&blok, &prosba, &kod, zlecenie);
            let mut payload2 = payload.clone();
            payload2.insert("tekst".to_owned(), Value::String(tekst.clone()));
            payload2.insert("wprost".to_owned(), Value::Bool(wprost));
            payload2.insert("kontekst_at".to_owned(), liczba(teraz));
            let sha = hq_kontekst::payload_sha(&tekst, if wprost { obrazy.len() as i64 } else { 0 });
            let zapisany = z_k(|k| {
                db.zmien_przebieg(
                    k,
                    pid,
                    mapa_z_pol(vec![
                        ("payload", Value::Object(payload2)),
                        ("payload_sha", Value::String(sha)),
                    ]),
                )
            })?;
            let Some(np) = zapisany else {
                return Ok(None);
            };
            p = np;
        }
        let payload = payload_map(&p);
        let tekst_ok = payload.get("tekst").is_some_and(prawdziwa);
        let prosba_ok = payload.get("prosba").is_some_and(|v| !v.is_null());
        if !tekst_ok && !prosba_ok {
            let blad = BladPrzebiegu::nowy(
                "brak_tresci",
                "Treść tej wiadomości już nie jest przechowywana.",
                "The text of this message is no longer stored.",
            );
            let mut st = self.stan_lock();
            let _ = self.koniec_wew(&mut st, Some(&p), "blad", Some(blad), None);
            return Ok(None);
        }
        Ok(Some(p))
    }

    /// Agent dostał kontekst razem z wiadomością. Wcześniej nie wolno tego zapisać: po nieudanej wysyłce następna
    /// wiadomość pominęłaby wpisy, których agent nigdy nie widział.
    pub(super) fn zapisz_widziane(&self, p: &Map<String, Value>) {
        let payload = payload_map(p);
        let Some(at) = jako_f64(payload.get("kontekst_at")) else {
            return;
        };
        let Ok(db) = self.db() else {
            return;
        };
        let wid = jako_tekst(p.get("watek_id"));
        if payload.get("tryb").and_then(Value::as_str) == Some("lekki") {
            self.ustaw_lekki_widzial(&db, &wid, at);
            return;
        }
        let agent = jako_tekst(p.get("agent"));
        let rola = Some(jako_tekst(p.get("rola"))).filter(|r| !r.is_empty());
        let rola = rola.unwrap_or_else(|| "rozmowa".to_owned());
        if let Err(e) = z_k(|k| db.zmien_czlonka(k, &wid, &agent, &rola, Some(at), None, 0)) {
            self.loguj(&format!("jarvo-hq: rozmowa {wid}: zapis widzianych wpisów ({})", e.0));
        }
    }

    fn ustaw_lekki_widzial(&self, db: &Arc<Rozmowy<BazaSqlite>>, wid: &str, ts: f64) {
        let klucz = format!("{LEKKI_WIDZIAL_META}{wid}");
        let stary = db
            .meta(db.polaczenie(), &klucz, None)
            .ok()
            .flatten()
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
        if ts > stary {
            let _ = z_k(|k| db.ustaw_meta(k, &klucz, &format!("{ts}")));
        }
    }

    fn lekki_widzial(&self, db: &Arc<Rozmowy<BazaSqlite>>, wid: &str) -> f64 {
        let klucz = format!("{LEKKI_WIDZIAL_META}{wid}");
        db.meta(db.polaczenie(), &klucz, None)
            .ok()
            .flatten()
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0)
    }

    /// `false`: przebieg jest już rozstrzygnięty albo usunięty.
    async fn preflight_wysylki(&self, pid: &str) -> Result<bool, BladSqlite> {
        let Some(p) = self.przebieg(pid) else {
            return Ok(false);
        };
        let wid = jako_tekst(p.get("watek_id"));
        let agent = jako_tekst(p.get("agent"));
        let rola = {
            let r = jako_tekst(p.get("rola"));
            if r.is_empty() { "rozmowa".to_owned() } else { r }
        };
        let db = self.db()?;
        let mut p = p;
        let mut payload = payload_map(&p);
        if rola == "rozmowa" {
            let model = self.wybor_czlonka(&wid, &agent).map(Value::Object);
            let stary = payload.get("model").filter(|v| !v.is_null()).cloned();
            if stary != model || jako_prawda(payload.get("zmiana_modelu")) {
                payload.remove("zmiana_modelu");
                payload.insert("model".to_owned(), model.unwrap_or(Value::Null));
                if let Ok(Some(np)) =
                    z_k(|k| db.zmien_przebieg(k, pid, mapa_z_pol(vec![("payload", Value::Object(payload.clone()))])))
                {
                    p = np;
                }
            }
        }
        let mut model: Map<String, Value> = payload_map(&p)
            .get("model")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let dost_wybrany = model
            .get("provider")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let mut dost = dost_wybrany.clone();
        if dost.is_empty() {
            dost = self.dostawca_profilu(&agent).trim().to_lowercase();
        }
        if !dost.is_empty()
            && let Some(st_d) = self.sprawdz_dostawce(&agent, &dost).await
            && matches!(st_d.get("dziala"), Some(Value::Bool(false)))
        {
            let mut zast: Option<Map<String, Value>> = None;
            if dost_wybrany.is_empty() && !czy_lokalny(&dost) {
                zast = self.model_lokalny("").await;
            }
            if let Some(z) = zast {
                let prov = z
                    .get("provider")
                    .filter(|v| prawdziwa(v))
                    .map(hq_rozmowy::tekst_z_value)
                    .unwrap_or_default();
                let modl = z
                    .get("model")
                    .filter(|v| prawdziwa(v))
                    .map(hq_rozmowy::tekst_z_value)
                    .unwrap_or_default();
                if !prov.is_empty() && !modl.is_empty() {
                    model.insert("provider".to_owned(), Value::String(prov));
                    model.insert("model".to_owned(), Value::String(modl));
                    let mut pay = payload_map(&p);
                    pay.insert("model".to_owned(), Value::Object(model.clone()));
                    pay.insert(
                        "zmiana_modelu".to_owned(),
                        Value::String("dostawca_niedostepny".to_owned()),
                    );
                    if let Ok(Some(np)) =
                        z_k(|k| db.zmien_przebieg(k, pid, mapa_z_pol(vec![("payload", Value::Object(pay))])))
                    {
                        p = np;
                    }
                    payload = payload_map(&p);
                } else {
                    self.koniec_preflight_brak_dostawcy(&p, &st_d, &dost);
                    return Ok(false);
                }
            } else {
                self.koniec_preflight_brak_dostawcy(&p, &st_d, &dost);
                return Ok(false);
            }
        }
        let wybrany_m = model
            .get("model")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default();
        let prov_norm = model
            .get("provider")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let prov_norm = prov_norm.strip_prefix("custom:").unwrap_or(&prov_norm).to_owned();
        if prov_norm == "local-ai"
            && !wybrany_m.is_empty()
            && let Some(zast) = self.model_lokalny(&wybrany_m).await
        {
            let nowy = zast
                .get("model")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default();
            if !nowy.is_empty() && nowy != wybrany_m {
                model.insert("provider".to_owned(), Value::String("local-ai".to_owned()));
                model.insert("model".to_owned(), Value::String(nowy));
                let mut pay = payload_map(&p);
                pay.insert("model".to_owned(), Value::Object(model.clone()));
                pay.insert(
                    "zmiana_modelu".to_owned(),
                    Value::String("lokalny_niedostepny".to_owned()),
                );
                if let Ok(Some(np)) =
                    z_k(|k| db.zmien_przebieg(k, pid, mapa_z_pol(vec![("payload", Value::Object(pay))])))
                {
                    p = np;
                }
                payload = payload_map(&p);
                if rola == "rozmowa" {
                    let _ = z_k(|k| db.ustaw_model_czlonka(k, &wid, &agent, Some(&model)));
                }
            }
        }
        let watek = db.watek(db.polaczenie(), &wid).ok().flatten().unwrap_or_default();
        let koord = watek
            .get("koordynator")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_else(|| "jarvo".to_owned());
        let moze_lekki = agent == "jarvo"
            && rola == "rozmowa"
            && koord == "jarvo"
            && jako_tekst(p.get("zaplecze")) != "omp"
            && jako_tekst(p.get("zrodlo")) != "nadzor"
            && !czy_budzenie(&p);
        let mut tryb = "pelny".to_owned();
        let mut dec: Map<String, Value> = Map::new();
        if moze_lekki {
            dec = self.wybierz_tryb(&wid, &agent, Some(&model)).await;
            if dec.get("tryb").and_then(Value::as_str) == Some("lekki") {
                tryb = "lekki".to_owned();
            }
        }
        if payload.get("tryb").and_then(Value::as_str) != Some(tryb.as_str()) {
            payload.insert("tryb".to_owned(), Value::String(tryb.clone()));
            // treść z nieudanej wysyłki ma kontekst dla drugiego trybu: składamy ją od nowa
            if payload.remove("kontekst_at").is_some() {
                payload.remove("tekst");
            }
            if tryb == "lekki"
                && let Some(pow) = dec.get("powod").filter(|v| prawdziwa(v))
            {
                payload.insert("tryb_powod".to_owned(), Value::String(hq_rozmowy::tekst_z_value(pow)));
            }
            if z_k(|k| db.zmien_przebieg(k, pid, mapa_z_pol(vec![("payload", Value::Object(payload))])))?.is_none() {
                return Ok(false);
            }
        }
        if moze_lekki {
            let klucz_ost = format!("{TRYB_OSTATNI_META}{wid}");
            let poprz = db
                .meta(db.polaczenie(), &klucz_ost, None)
                .ok()
                .flatten()
                .unwrap_or_default();
            let linia_pl = dec
                .get("powod")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if tryb == "lekki" {
                        "Tryb lekki".to_owned()
                    } else {
                        "Pełny Jarvo".to_owned()
                    }
                });
            let linia_en = dec
                .get("powod_en")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if tryb == "lekki" {
                        "Light mode".to_owned()
                    } else {
                        "Full Jarvo".to_owned()
                    }
                });
            if !poprz.is_empty() && poprz != tryb {
                let dane = mapa_z_pol(vec![
                    ("typ", Value::String("tryb_zmiana".to_owned())),
                    ("tryb", Value::String(tryb.clone())),
                    ("powod", Value::String(linia_pl.clone())),
                    ("powod_en", Value::String(linia_en)),
                ]);
                if let Ok(w) = z_k(|k| {
                    db.dodaj_wpis(
                        k,
                        &wid,
                        "system",
                        &linia_pl,
                        "",
                        &[],
                        "jarvo",
                        &[],
                        &[],
                        &dane,
                        None,
                        None,
                    )
                }) {
                    let mut dd = Map::new();
                    dd.insert("watek_id".to_owned(), Value::String(wid.clone()));
                    dd.insert("wpis".to_owned(), Value::Object(w));
                    self.wewn.hub.nadaj("watek.wpis", Value::Object(dd), Some(wid.as_str()));
                }
            }
            if poprz != tryb {
                let _ = z_k(|k| db.ustaw_meta(k, &klucz_ost, &tryb));
            }
        }
        if tryb == "lekki" {
            self.zapewnij_lekki().await;
        }
        Ok(true)
    }

    fn koniec_preflight_brak_dostawcy(&self, p: &Map<String, Value>, st_d: &Map<String, Value>, dost: &str) {
        let sposob = st_d
            .get("sposob")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_else(|| "oauth".to_owned());
        let blad = if czy_lokalny(dost) {
            let (model, adres) = self.lokalny_kontekst(p);
            blad_serwera_lokalnego("", dost, &model, &adres)
        } else {
            blad_braku_logowania(dost, &sposob, "", false)
        };
        let _ = self.koniec(Some(p), "blad", Some(blad), None);
    }

    async fn zbuduj_blok_kontekstu(&self, dane: BlokKontekstu<'_>) -> String {
        let BlokKontekstu {
            db,
            wid,
            watek,
            p,
            payload,
            czl,
            teraz,
            rola,
            agent,
        } = dane;
        let pid = jako_tekst(p.get("id"));
        let lekki = payload.get("tryb").and_then(Value::as_str) == Some("lekki");
        let rozmowca = jako_prawda(watek.get("rozmowca"));
        let nazwy: Map<String, Value> = self
            .nazwy_agentow()
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        let kod = hq_kontekst::kod().unwrap_or_default();
        let re_sciezki = zbuduj_re_sciezek(self.wewn.home.as_path());
        let wpis_id = p.get("wpis_id").filter(|v| prawdziwa(v)).and_then(Value::as_str);
        let mut blok = String::new();
        if lekki {
            match pozycje_kontekstu_async(self.wewn.home.clone(), db.clone(), wid.to_owned()).await {
                Ok(pozycje) => {
                    let od_ts = self.lekki_widzial(db, wid);
                    let pozycje_v = Value::Array(pozycje);
                    let nazwy_v = Value::Object(nazwy);
                    let mut ot = ObiektyJson {
                        re_sciezki: Some(re_sciezki.clone()),
                    };
                    match hq_kontekst::rozmowa_do_tej_pory(
                        &mut ot,
                        &pozycje_v,
                        &kod,
                        "lekki",
                        od_ts,
                        wpis_id,
                        Some(&nazwy_v),
                        teraz,
                        None,
                    ) {
                        Ok(b) => blok = b,
                        Err(_) => self.loguj(&format!("jarvo-hq: przebieg {pid}: ciągłość trybu lekkiego pominięta")),
                    }
                }
                Err(_) => self.loguj(&format!("jarvo-hq: przebieg {pid}: ciągłość trybu lekkiego pominięta")),
            }
        } else if !rozmowca {
            match pozycje_kontekstu_async(self.wewn.home.clone(), db.clone(), wid.to_owned()).await {
                Ok(pozycje) => {
                    let koord_w = watek
                        .get("koordynator")
                        .filter(|v| prawdziwa(v))
                        .map(hq_rozmowy::tekst_z_value);
                    let koordynator = if koord_w.as_deref() == Some(agent)
                        && rola == "rozmowa"
                        && !jako_prawda(payload.get("czat"))
                    {
                        let mut w_toku: Vec<String> = db
                            .przebiegi_watku(db.polaczenie(), wid, true)
                            .unwrap_or_default()
                            .iter()
                            .filter(|q| {
                                jako_tekst(q.get("agent")) != agent
                                    && hq_rozmowy::STANY_W_LIMICIE.contains(&jako_tekst(q.get("stan")).as_str())
                            })
                            .map(|q| jako_tekst(q.get("agent")))
                            .collect();
                        w_toku.sort();
                        w_toku.dedup();
                        let ostatnia = hq_scalanie::ostatnia_praca(&pozycje, agent)
                            .ok()
                            .flatten()
                            .unwrap_or(Value::Null);
                        Some(Value::Object(mapa_z_pol(vec![
                            ("ostatnia", ostatnia),
                            ("w_toku", Value::Array(w_toku.into_iter().map(Value::String).collect())),
                        ])))
                    } else {
                        None
                    };
                    let widzial = jako_f64(czl.get("widzial_at")).unwrap_or(0.0);
                    let tytul = watek
                        .get("tytul")
                        .filter(|v| prawdziwa(v))
                        .map(hq_rozmowy::tekst_z_value)
                        .unwrap_or_default();
                    let pozycje_v = Value::Array(pozycje.clone());
                    let nazwy_v = Value::Object(nazwy);
                    let mut ot = ObiektyJson {
                        re_sciezki: Some(re_sciezki.clone()),
                    };
                    match hq_kontekst::blok(
                        &mut ot,
                        &pozycje_v,
                        agent,
                        &tytul,
                        &kod,
                        rola,
                        widzial,
                        wpis_id,
                        Some(&nazwy_v),
                        teraz,
                        None,
                        koordynator.as_ref(),
                    ) {
                        Ok(b) => blok = b,
                        Err(_) => self.loguj(&format!("jarvo-hq: przebieg {pid}: blok kontekstu pominięty")),
                    }
                    if agent == "jarvo" && rola == "rozmowa" {
                        let mut ot2 = ObiektyJson {
                            re_sciezki: Some(re_sciezki.clone()),
                        };
                        if let Ok(b) = hq_kontekst::rozmowa_do_tej_pory(
                            &mut ot2,
                            &pozycje_v,
                            &kod,
                            "pelny",
                            widzial,
                            wpis_id,
                            Some(&nazwy_v),
                            teraz,
                            None,
                        ) && !b.is_empty()
                        {
                            blok = if blok.is_empty() { b } else { format!("{blok}\n\n{b}") };
                        }
                    }
                }
                Err(_) => self.loguj(&format!("jarvo-hq: przebieg {pid}: blok kontekstu pominięty")),
            }
        } else if agent == "jarvo" && rola == "rozmowa" {
            match pozycje_kontekstu_async(self.wewn.home.clone(), db.clone(), wid.to_owned()).await {
                Ok(pozycje) => {
                    let widzial = jako_f64(czl.get("widzial_at")).unwrap_or(0.0);
                    let pozycje_v = Value::Array(pozycje);
                    let nazwy_v = Value::Object(nazwy);
                    let mut ot = ObiektyJson {
                        re_sciezki: Some(re_sciezki),
                    };
                    match hq_kontekst::rozmowa_do_tej_pory(
                        &mut ot,
                        &pozycje_v,
                        &kod,
                        "pelny",
                        widzial,
                        wpis_id,
                        Some(&nazwy_v),
                        teraz,
                        None,
                    ) {
                        Ok(b) => blok = b,
                        Err(_) => self.loguj(&format!(
                            "jarvo-hq: przebieg {pid}: ciągłość po trybie lekkim pominięta"
                        )),
                    }
                }
                Err(_) => self.loguj(&format!(
                    "jarvo-hq: przebieg {pid}: ciągłość po trybie lekkim pominięta"
                )),
            }
        }
        blok
    }

    pub(super) async fn zapamietaj_baze_metryk(&self, pid: &str, model: &str) {
        let Some(m) = self.wewn.lokalne.metryki_generowania(model).await else {
            return;
        };
        let Some(p_akt) = self.przebieg(pid) else {
            return;
        };
        if hq_rozmowy_koncowy(&p_akt) {
            return;
        }
        let Some(tokeny) = m.get("tokeny").filter(|v| !v.is_null()).and_then(Value::as_f64) else {
            return;
        };
        let sekundy = m.get("sekundy").and_then(Value::as_f64);
        let teraz = zegar();
        let baza = (teraz, tokeny, sekundy);
        let mut st = self.stan_lock();
        let dz = st.dziennik(pid);
        if dz.metryki_baza.is_none() {
            dz.metryki_baza = Some(baza);
            dz.metryki_ost = Some(baza);
        }
    }

    pub(super) async fn sprawdz_postep_ciszy(&self, p: &Map<String, Value>, teraz: f64) {
        let pid = jako_tekst(p.get("id"));
        let stan = jako_tekst(p.get("stan"));
        if !matches!(stan.as_str(), "przyjety" | "pracuje")
            || (stan == "przyjety" && !jako_tekst(p.get("powod")).is_empty())
        {
            return;
        }
        let (otwarte, ost, tempo_at, postep, kroki_puste, tekst_pusty, mysl_none, sprawdzone) = {
            let st = self.stan_lock();
            let Some(dz) = st.dzienniki.get(&pid) else {
                return;
            };
            (
                dz.otwarte.values().any(|q| !q.is_empty()),
                dz.ostatnie_at
                    .or_else(|| jako_f64(p.get("przyjety_at")))
                    .or_else(|| jako_f64(p.get("wyslany_at")))
                    .or_else(|| jako_f64(p.get("utworzony_at"))),
                dz.tempo_at,
                dz.postep.clone(),
                dz.kroki.is_empty(),
                dz.tekst.is_empty(),
                dz.mysl.is_none(),
                dz.metryki_sprawdzone_at,
            )
        };
        if otwarte {
            return;
        }
        let Some(ost) = ost else {
            return;
        };
        if teraz - ost < CISZA_POSTEP_S {
            return;
        }
        if let Some(t) = tempo_at {
            if teraz - t < CISZA_POSTEP_S {
                return;
            }
            let mut nowy = Map::new();
            nowy.insert("lokalny".to_owned(), Value::Bool(true));
            if postep.as_ref() != Some(&nowy) {
                let mut st = self.stan_lock();
                if let Some(dz) = st.dzienniki.get_mut(&pid) {
                    dz.postep = Some(nowy.clone());
                }
                let p_akt = self.przebieg(&pid).unwrap_or_else(|| (*p).clone());
                let dane = mapa_z_pol(vec![("ostatnie_at", liczba(ost)), ("postep", Value::Object(nowy))]);
                self.nadaj_wew(&mut st, &p_akt, "przebieg.postep", dane);
            }
            return;
        }
        let dost = self.dostawca_przebiegu(p);
        if !czy_lokalny(&dost) {
            if kroki_puste && tekst_pusty && mysl_none {
                self.czyta_rozmowe(p, ost).await;
            }
            return;
        }
        if teraz - sprawdzone < METRYKI_ODSTEP_S {
            return;
        }
        {
            let mut st = self.stan_lock();
            if let Some(dz) = st.dzienniki.get_mut(&pid) {
                dz.metryki_sprawdzone_at = teraz;
            }
        }
        let model = self.model_przebiegu(p);
        let m = self.wewn.lokalne.metryki_generowania(&model).await;
        let Some(p_akt) = self.przebieg(&pid) else {
            return;
        };
        if hq_rozmowy_koncowy(&p_akt) {
            return;
        }
        let (otwarte2, ost_teraz, postep2, baza, ost_m) = {
            let st = self.stan_lock();
            let Some(dz) = st.dzienniki.get(&pid) else {
                return;
            };
            (
                dz.otwarte.values().any(|q| !q.is_empty()),
                dz.ostatnie_at
                    .or_else(|| jako_f64(p_akt.get("przyjety_at")))
                    .or_else(|| jako_f64(p_akt.get("wyslany_at")))
                    .or_else(|| jako_f64(p_akt.get("utworzony_at"))),
                dz.postep.clone(),
                dz.metryki_baza,
                dz.metryki_ost,
            )
        };
        if otwarte2 {
            return;
        }
        let Some(ost_teraz) = ost_teraz else {
            return;
        };
        if zegar() - ost_teraz < CISZA_POSTEP_S {
            return;
        }
        let mut wygenerowane: i64 = 0;
        let mut tps: f64 = 0.0;
        let mut nowa_baza = baza;
        let mut nowy_ost = ost_m;
        if let Some(m) = m.as_ref() {
            let tok = m.get("tokeny").and_then(Value::as_f64);
            let sec = m.get("sekundy").and_then(Value::as_f64);
            if let Some(tok) = tok {
                if let Some(b) = baza {
                    if tok < b.1 {
                        nowa_baza = Some((teraz, tok, sec));
                        nowy_ost = Some((teraz, tok, sec));
                    } else {
                        wygenerowane = (tok - b.1).round_ties_even() as i64;
                        let prev = ost_m.unwrap_or(b);
                        let dtok = tok - prev.1;
                        let dt = teraz - prev.0;
                        let dsec = match (sec, prev.2) {
                            (Some(a), Some(b)) => a - b,
                            _ => 0.0,
                        };
                        if dtok > 0.0 && dsec > 0.05 {
                            tps = zaokr1(dtok / dsec);
                        } else if dtok > 0.0 && dt > 0.2 {
                            tps = zaokr1(dtok / dt);
                        } else if wygenerowane > 0 {
                            let b_sec = match (sec, b.2) {
                                (Some(a), Some(c)) => a - c,
                                _ => 0.0,
                            };
                            let b_dt = teraz - b.0;
                            if b_sec > 0.05 {
                                tps = zaokr1(wygenerowane as f64 / b_sec);
                            } else if b_dt > 0.2 {
                                tps = zaokr1(wygenerowane as f64 / b_dt);
                            } else if let Some(tempo) = m.get("tempo").and_then(Value::as_f64).filter(|v| *v > 0.0) {
                                tps = zaokr1(tempo);
                            }
                        }
                        if dtok > 0.0 {
                            nowy_ost = Some((teraz, tok, sec));
                        }
                    }
                } else {
                    nowa_baza = Some((teraz, tok, sec));
                    nowy_ost = Some((teraz, tok, sec));
                }
            } else if let Some(tempo) = m.get("tempo").and_then(Value::as_f64).filter(|v| *v > 0.0) {
                tps = zaokr1(tempo);
            }
        }
        let mut nowy = Map::new();
        nowy.insert("lokalny".to_owned(), Value::Bool(true));
        nowy.insert(
            "cisza_s".to_owned(),
            Value::Number(((teraz - ost_teraz).max(0.0) as i64).into()),
        );
        if wygenerowane > 0 {
            nowy.insert("tokeny".to_owned(), Value::Number(wygenerowane.into()));
        }
        if tps > 0.0 {
            nowy.insert("tps".to_owned(), liczba(tps));
        }
        let zmien = match postep2.as_ref() {
            None => true,
            Some(stary) => {
                stary.get("tokeny").cloned() != nowy.get("tokeny").cloned()
                    || stary.get("tps").cloned() != nowy.get("tps").cloned()
            }
        };
        let mut st = self.stan_lock();
        if let Some(dz) = st.dzienniki.get_mut(&pid) {
            dz.metryki_baza = nowa_baza;
            dz.metryki_ost = nowy_ost;
            if zmien {
                dz.postep = Some(nowy.clone());
            }
        }
        if zmien {
            let dane = mapa_z_pol(vec![
                ("ostatnie_at", liczba(ost_teraz)),
                ("postep", Value::Object(nowy)),
            ]);
            self.nadaj_wew(&mut st, &p_akt, "przebieg.postep", dane);
        }
    }

    async fn czyta_rozmowe(&self, p: &Map<String, Value>, ost: f64) {
        let pid = jako_tekst(p.get("id"));
        let (kontekst_bylo, liczyc) = {
            let mut st = self.stan_lock();
            let dz = st.dziennik(&pid);
            if dz.kontekst.is_some() {
                (dz.kontekst, false)
            } else {
                dz.kontekst = Some(0);
                (None, true)
            }
        };
        let mut kontekst = kontekst_bylo.unwrap_or(0);
        if liczyc {
            let profil = self.profil_bramy(p);
            let rodowod = self.rodowod(p);
            let wybrany = payload_get(p, "model").and_then(Value::as_object).cloned();
            if let Some(r) = self.rozmiar_rozmowy(&profil, rodowod, wybrany).await {
                kontekst = r.get("kontekst").and_then(Value::as_i64).unwrap_or(0);
            }
            let (kroki_puste, tekst_pusty, mysl_none) = {
                let mut st = self.stan_lock();
                let Some(dz) = st.dzienniki.get_mut(&pid) else {
                    return;
                };
                dz.kontekst = Some(kontekst);
                (dz.kroki.is_empty(), dz.tekst.is_empty(), dz.mysl.is_none())
            };
            if !(kroki_puste && tekst_pusty && mysl_none) {
                return;
            }
        }
        let mut nowy = Map::new();
        nowy.insert("czyta".to_owned(), Value::Bool(true));
        if kontekst > 0 {
            nowy.insert("kontekst".to_owned(), Value::Number(kontekst.into()));
        }
        let zmien = {
            let st = self.stan_lock();
            st.dzienniki
                .get(&pid)
                .and_then(|d| d.postep.as_ref())
                .map(|m| m != &nowy)
                .unwrap_or(true)
        };
        if zmien {
            let mut st = self.stan_lock();
            if let Some(dz) = st.dzienniki.get_mut(&pid) {
                dz.postep = Some(nowy.clone());
            }
            let p_akt = self.przebieg(&pid).unwrap_or_else(|| (*p).clone());
            let dane = mapa_z_pol(vec![("ostatnie_at", liczba(ost)), ("postep", Value::Object(nowy))]);
            self.nadaj_wew(&mut st, &p_akt, "przebieg.postep", dane);
        }
    }
}

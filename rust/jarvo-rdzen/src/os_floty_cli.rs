//! `jarvo flota os`: oś zadań floty z `<dane>/jarvo/state/os-floty.db` (docs/HQ.md „Oś floty”), tylko do odczytu,
//! i `jarvo flota stop`: odwołanie zadania przez właściciela.
//!
//! Rdzeń nie zna Pythona: wtyczka HQ (`hq/plugin/os_floty.py`), zapis odwołania, bieżąca wersja, środowisko, Hermes
//! i zatrzymanie procesów wchodzą przez interfejsy zwrotne; wiązanie `jarvo-py` podłącza prawdziwe moduły Pythona.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::blad::{Blad, Rodzaj};
use crate::system;

/// Etykiety stanów zlecenia na osi (kolejność jak w słowniku Pythona).
pub const STANY: [(&str, &str); 5] = [
    ("w_toku", "w toku"),
    ("pytanie", "pytanie"),
    ("gotowe", "gotowe"),
    ("przerwane", "przerwane"),
    ("blad", "błąd"),
];

const UZYCIE_FLOTA: &str = "Użycie: jarvo flota os [--dzien RRRR-MM-DD] [--agent a] [--szukaj tekst] [--pelne <id>] \
                            [--json]\n        jarvo flota stop <numer zadania> <powód>";

static NIC: Value = Value::Null;

/// Zegar i czas lokalny (`time.strftime`, `time.localtime`, `time.monotonic`).
pub trait Zegar<E> {
    fn strftime(&mut self, format: &str, ts: Option<f64>) -> Result<String, E>;
    fn monotonic(&mut self) -> Result<f64, E>;
}

/// Wyjście poleceń (`print` na `sys.stdout` i `sys.stderr`).
pub trait Wyjscie<E> {
    fn stdout(&mut self, tekst: &str) -> Result<(), E>;
    fn stderr(&mut self, tekst: &str) -> Result<(), E>;
}

/// `u.jarvo_dane / "state" / "os-floty.db"`.
pub fn plik_bazy(jarvo_dane: &Path) -> PathBuf {
    system::pathlib(jarvo_dane.join("state").join("os-floty.db").as_os_str())
}

/// `_REPO / "hq" / "plugin" / "os_floty.py"`.
pub fn sciezka_wtyczki(repo: &Path) -> PathBuf {
    system::pathlib(repo.join("hq").join("plugin").join("os_floty.py").as_os_str())
}

fn pole<'a>(v: &'a Value, klucz: &str) -> &'a Value {
    v.get(klucz).unwrap_or(&NIC)
}

fn tekst(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_string(),
        Value::Number(n) => n.to_string(),
        _ => v.to_string(),
    }
}

fn liczba(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn lista(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn czas(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|x| *x != 0.0)
}

fn polacz(v: &[Value]) -> String {
    v.iter().map(tekst).collect::<Vec<_>>().join(", ")
}

fn etykieta(stan: &Value) -> String {
    let klucz = tekst(stan);
    STANY
        .iter()
        .find(|(k, _)| *k == klucz)
        .map_or_else(|| klucz.clone(), |(_, w)| (*w).to_string())
}

fn czas_str<E: From<Blad>>(ts: Option<f64>, format: &str, brak: &str, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    match ts {
        Some(t) => zegar.strftime(format, Some(t)),
        None => Ok(brak.to_string()),
    }
}

/// `_godz(ts)`: `%H:%M` czasu lokalnego albo pusty napis dla wartości fałszywej.
fn godz<E: From<Blad>>(ts: Option<f64>, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    czas_str(ts, "%H:%M", "", zegar)
}

/// `_data(ts)`: `%Y-%m-%d %H:%M:%S` czasu lokalnego albo `-` dla wartości fałszywej.
fn data<E: From<Blad>>(ts: Option<f64>, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    czas_str(ts, "%Y-%m-%d %H:%M:%S", "-", zegar)
}

/// `_trafien(n)`: `1 trafienie`, `2 trafienia` (bez 12–14), reszta `trafień`.
fn trafien(n: i64) -> String {
    let m10 = n.rem_euclid(10);
    let m100 = n.rem_euclid(100);
    let forma = if n == 1 {
        "trafienie"
    } else if matches!(m10, 2..=4) && !matches!(m100, 12..=14) {
        "trafienia"
    } else {
        "trafień"
    };
    format!("{n} {forma}")
}

/// `json.dumps(v, ensure_ascii=False[, indent=indent])` dla wartości JSON; `None` = bez wcięć.
fn json_dumps(v: &Value, indent: Option<usize>) -> String {
    crate::mozg_sesji::json_dumps_pythona(v, false, false, indent)
}

/// `round(x, 1)` z Pythona: poprawnie zaokrąglona liczba dziesiętna z formatowania float (także dokładna połowa).
fn zaokraglij_jedna(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.1}").parse::<f64>().unwrap_or(x)
}

/// Jedna linia skrótu: czas, stan, agent ← zlecił (kanał), tytuł, zasoby, id do --pelne.
pub fn linia<E: From<Blad>>(z: &Value, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    let czas = format!(
        "{}-{}",
        czas_str(czas(z.get("start_at")), "%H:%M", "", zegar)?,
        czas_str(czas(z.get("koniec_at")), "%H:%M", "", zegar)?
    );
    let zasoby = match z.get("zasoby").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        Some(a) => format!(" [{}]", polacz(a)),
        None => String::new(),
    };
    Ok(format!(
        "{:<11} {:<9} {} ← {} ({})  {}{}  #{}",
        czas,
        etykieta(pole(z, "stan")),
        tekst(pole(z, "agent")),
        tekst(pole(z, "zlecil")),
        tekst(pole(z, "kanal")),
        tekst(pole(z, "tytul")),
        zasoby,
        tekst(pole(z, "id"))
    ))
}

/// Skrót dnia: nagłówek z liczbą zadań i dniami, potem otwarte i skończone.
pub fn tekst_dnia<E: From<Blad>>(d: &Value, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    let zadania = lista(pole(d, "zadania"));
    let otwarte: Vec<&Value> = zadania
        .iter()
        .filter(|z| matches!(pole(z, "stan").as_str(), Some("w_toku" | "pytanie")))
        .collect();
    let reszta: Vec<&Value> = zadania
        .iter()
        .filter(|z| !matches!(pole(z, "stan").as_str(), Some("w_toku" | "pytanie")))
        .collect();
    let mut naglowek = format!("Oś floty {}: {} zadań", tekst(pole(d, "dzien")), zadania.len());
    if let Some(dni) = d.get("dni").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        let pierwsze: Vec<String> = dni.iter().take(7).map(tekst).collect();
        naglowek.push_str(&format!(" (dni z wpisami: {}", pierwsze.join(", ")));
        if dni.len() > 7 {
            naglowek.push_str(", …");
        }
        naglowek.push(')');
    }
    let mut w = vec![naglowek];
    if !otwarte.is_empty() {
        w.push(String::new());
        w.push("Teraz (w toku i pytania):".to_string());
        for z in otwarte {
            w.push(linia(z, zegar)?);
        }
    }
    if !reszta.is_empty() {
        w.push(String::new());
        w.push("Skończone tego dnia (od najnowszego):".to_string());
        for z in reszta {
            w.push(linia(z, zegar)?);
        }
    }
    if zadania.is_empty() {
        w.push("(brak wpisów; oś zbiera panel, gdy działa: jarvo up)".to_string());
    }
    w.push(String::new());
    w.push("Pełny wpis: jarvo flota os --pelne <id>".to_string());
    Ok(w.join("\n"))
}

/// Trafienia szukania od najnowszego: dzień przed linią, pod nią fragment promptu albo wyniku.
pub fn tekst_szukania<E: From<Blad>>(d: &Value, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    let q = pole(d, "q");
    let liczba_trafien = liczba(pole(d, "trafien"));
    let zadania = lista(pole(d, "zadania"));
    let mut naglowek = format!("Oś floty, szukanie „{}”: {}", tekst(q), trafien(liczba_trafien));
    if liczba_trafien > zadania.len() as i64 {
        naglowek.push_str(&format!(" (pokazane {} najnowszych)", zadania.len()));
    }
    let mut w = vec![naglowek];
    for z in zadania {
        let start = czas(z.get("start_at")).or_else(|| czas(z.get("koniec_at")));
        let dzien = match start {
            Some(t) => zegar.strftime("%Y-%m-%d", Some(t))?,
            None => "?".to_string(),
        };
        w.push(format!("{:<10} {}", dzien, linia(z, zegar)?));
        if let Some(trafienie) = z.get("trafienie").and_then(Value::as_object).filter(|m| !m.is_empty()) {
            let pole_v = trafienie.get("pole").unwrap_or(&NIC);
            let tekst_v = trafienie.get("tekst").unwrap_or(&NIC);
            w.push(format!("           {}: {}", tekst(pole_v), tekst(tekst_v)));
        }
    }
    if !zadania.is_empty() {
        w.push(String::new());
        w.push("Pełny wpis: jarvo flota os --pelne <id>".to_string());
    }
    Ok(w.join("\n"))
}

/// Pełny wpis: tytuł, metadane, zasoby, powiązania, prompt i wynik.
pub fn tekst_wpisu<E: From<Blad>>(z: &Value, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    let mut w = vec![format!("{}  {}", tekst(pole(z, "id")), tekst(pole(z, "tytul")))];
    w.push(format!(
        "rodzaj {} · agent {} · zlecił {} · kanał {} · stan {}",
        tekst(pole(z, "rodzaj")),
        tekst(pole(z, "agent")),
        tekst(pole(z, "zlecil")),
        tekst(pole(z, "kanal")),
        etykieta(pole(z, "stan"))
    ));
    let start = czas_str(czas(z.get("start_at")), "%Y-%m-%d %H:%M:%S", "-", zegar)?;
    let koniec = czas_str(czas(z.get("koniec_at")), "%Y-%m-%d %H:%M:%S", "-", zegar)?;
    let mut trzecia = format!("start {start} · koniec {koniec}");
    if let Some(wywolania) = z.get("wywolania").filter(|v| !v.is_null()) {
        trzecia.push_str(&format!(" · wywołania {}", tekst(wywolania)));
    }
    w.push(trzecia);
    if let Some(zasoby) = z.get("zasoby").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        w.push(format!("zasoby: {}", polacz(zasoby)));
    }
    let rodzic = z.get("rodzic").and_then(Value::as_str).filter(|s| !s.is_empty());
    let watek = z.get("watek_id").and_then(Value::as_str).filter(|s| !s.is_empty());
    if rodzic.is_some() || watek.is_some() {
        let mut czesci = Vec::new();
        if let Some(r) = rodzic {
            czesci.push(format!("rodzic {r}"));
        }
        if let Some(w) = watek {
            czesci.push(format!("wątek {w}"));
        }
        w.push(czesci.join(" · "));
    }
    w.push(String::new());
    w.push("Prompt:".to_string());
    w.push(
        z.get("prompt")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("(brak)")
            .to_string(),
    );
    w.push(String::new());
    w.push("Wynik:".to_string());
    w.push(
        ["wynik_pelny", "wynik"]
            .iter()
            .find_map(|k| z.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty()))
            .unwrap_or("(brak)")
            .to_string(),
    );
    Ok(w.join("\n"))
}

/// Argumenty `polecenie_stop`: pola obiektu `a` czytane w kolejności Pythona.
#[derive(Debug)]
pub struct ArgumentyStop {
    pub zadanie: String,
    pub powod: Vec<String>,
    pub json: bool,
}

/// Zależności `polecenie_stop`: walidacja numeru karty i wywołanie `odwolaj` (możliwe do podmiany).
pub trait ZaleznosciStop<E> {
    fn karta_ok(&mut self, karta: &str) -> Result<bool, E>;
    fn odwolaj(&mut self, karta: &str, powod: &str) -> Result<Value, E>;
}

/// `jarvo flota stop [--json] <zadanie> <powód>`: sprawdza argumenty, woła `odwolaj` i wypisuje wynik.
pub fn polecenie_stop<E: From<Blad>, Z: ZaleznosciStop<E>>(
    argumenty: &ArgumentyStop,
    zaleznosci: &mut Z,
    wyjscie: &mut dyn Wyjscie<E>,
) -> Result<i64, E> {
    let karta = system::py_strip(&argumenty.zadanie).to_string();
    let powod = system::py_strip(&argumenty.powod.join(" ")).to_string();
    if !zaleznosci.karta_ok(&karta)? || powod.is_empty() {
        wyjscie.stderr("Użycie: jarvo flota stop <numer zadania t_…> <powód słowami właściciela>")?;
        return Ok(2);
    }
    let w = zaleznosci.odwolaj(&karta, &powod)?;
    let kod = pole(&w, "kod")
        .as_i64()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "wynik odwołania bez kodu"))?;
    if argumenty.json {
        wyjscie.stdout(&json_dumps(&w, None))?;
        return Ok(kod);
    }
    let lista_tekst = tekst(pole(&w, "lista"));
    let zatrzymane = pole(&w, "zatrzymane").as_array().map_or(0, Vec::len);
    let zywe = lista(pole(&w, "zywe"));
    let zywe_tekst = if zywe.is_empty() {
        "brak".to_string()
    } else {
        polacz(zywe)
    };
    let czas_s = pole(&w, "czas_s").as_f64().unwrap_or(0.0);
    wyjscie.stdout(&format!(
        "Zadanie {karta} odwołane przez właściciela: {lista_tekst}; zatrzymane przebiegi: {zatrzymane}, żywe procesy zadania: {zywe_tekst} ({czas_s:.1} s)."
    ))?;
    Ok(kod)
}

/// Zależności `odwolaj`: zapis odwołania, bieżąca wersja, środowisko, Hermes i zatrzymanie procesów.
pub trait ZaleznosciOdwolania<E> {
    type Env;
    fn zapisz_odwolanie(&mut self, karta: &str, powod: &str) -> Result<(), E>;
    fn checkout(&mut self) -> Result<Option<String>, E>;
    fn srodowisko(&mut self) -> Result<Self::Env, E>;
    fn uruchom_hermes(&mut self, checkout: &str, argumenty: &[String], env: &Self::Env) -> Result<i32, E>;
    fn zatrzymaj_karte(&mut self, karta: &str) -> Result<(Vec<String>, Vec<String>), E>;
}

/// Wspólne dla terminala i panelu: zapis odwołania, komentarz i archiwum w Hermesie, zatrzymanie procesów zadania.
pub fn odwolaj<E: From<Blad>, Z: ZaleznosciOdwolania<E>>(
    karta: &str,
    powod: &str,
    zaleznosci: &mut Z,
    zegar: &mut dyn Zegar<E>,
) -> Result<Value, E> {
    let t0 = zegar.monotonic()?;
    zaleznosci.zapisz_odwolanie(karta, powod)?;
    let checkout = zaleznosci.checkout()?;
    let ma_checkout = checkout.is_some();
    let mut lista = "brak Hermesa".to_string();
    let mut kody: Vec<i32> = Vec::new();
    if let Some(checkout) = checkout {
        let env = zaleznosci.srodowisko()?;
        let teraz = zegar.strftime("%d.%m %H:%M", None)?;
        let komentarz = format!(
            "Odwołane przez właściciela ({teraz}): {powod}. Zadania nie wznawiamy ani nie zakładamy od nowa bez jego nowego polecenia."
        );
        let pierwsza = ["kanban", "comment", "--author", "wlasciciel", karta, &komentarz].map(String::from);
        let druga = ["kanban", "archive", karta].map(String::from);
        kody.push(zaleznosci.uruchom_hermes(&checkout, &pierwsza, &env)?);
        kody.push(zaleznosci.uruchom_hermes(&checkout, &druga, &env)?);
        let ostatni = kody.last().copied().unwrap_or(-1);
        lista = if ostatni == 0 {
            "zarchiwizowane na liście zadań".to_string()
        } else {
            format!("lista zadań: kod {ostatni} (sprawdź numer zadania)")
        };
    }
    let (zatrzymane, zywe) = zaleznosci.zatrzymaj_karte(karta)?;
    let lista_ok = ma_checkout.then_some(kody.last() == Some(&0));
    let czas_s = zaokraglij_jedna(zegar.monotonic()? - t0);
    let kod = i64::from(!zywe.is_empty() || lista_ok == Some(false));
    Ok(serde_json::json!({
        "zadanie": karta,
        "lista": lista,
        "lista_ok": lista_ok,
        "zatrzymane": zatrzymane,
        "zywe": zywe,
        "czas_s": czas_s,
        "kod": kod
    }))
}

/// Podpolecenie `jarvo flota`: `os`, `stop` albo nic (zdanie użycia).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrybFloty {
    Stop,
    Os,
    Inny,
}

/// Argumenty `polecenie_flota`: pola obiektu `a` czytane w kolejności Pythona.
#[derive(Debug)]
pub struct ArgumentyFlota {
    pub tryb: TrybFloty,
    pub pelne: Option<String>,
    pub szukaj: Option<String>,
    pub dzien: Option<String>,
    pub agent: Option<String>,
    pub json: bool,
}

/// Zależności `polecenie_flota`: `polecenie_stop`, wtyczka `hq/plugin/os_floty.py` i ścieżka bazy.
pub trait ZaleznosciFlota<E> {
    fn polecenie_stop(&mut self) -> Result<i64, E>;
    fn os_floty(&mut self) -> Result<(), E>;
    fn plik_bazy(&mut self) -> Result<PathBuf, E>;
    fn wpis(&mut self, plik: &Path, id: &str) -> Result<Option<Value>, E>;
    fn slowa_frazy(&mut self, fraza: &str) -> Result<bool, E>;
    fn szukaj(&mut self, plik: &Path, q: &str, agent: Option<&str>) -> Result<Value, E>;
    fn dzien_ok(&mut self, dzien: &str) -> Result<bool, E>;
    fn lista(&mut self, plik: &Path, dzien: Option<&str>, agent: Option<&str>) -> Result<Value, E>;
}

/// `jarvo flota os` i `jarvo flota stop` (pierwszy stopień polecenia `flota`).
pub fn polecenie_flota<E: From<Blad>, Z: ZaleznosciFlota<E>>(
    argumenty: &ArgumentyFlota,
    zaleznosci: &mut Z,
    wyjscie: &mut dyn Wyjscie<E>,
    zegar: &mut dyn Zegar<E>,
) -> Result<i64, E> {
    match argumenty.tryb {
        TrybFloty::Stop => return zaleznosci.polecenie_stop(),
        TrybFloty::Inny => {
            wyjscie.stdout(UZYCIE_FLOTA)?;
            return Ok(2);
        }
        TrybFloty::Os => {}
    }
    zaleznosci.os_floty()?;
    let plik = zaleznosci.plik_bazy()?;
    if let Some(pelne) = &argumenty.pelne {
        let Some(z) = zaleznosci.wpis(&plik, pelne)? else {
            wyjscie.stderr(&format!("Nie ma zadania {pelne} na osi floty."))?;
            return Ok(1);
        };
        if argumenty.json {
            wyjscie.stdout(&json_dumps(&serde_json::json!({"zadanie": z}), Some(1)))?;
        } else {
            wyjscie.stdout(&tekst_wpisu(&z, zegar)?)?;
        }
        return Ok(0);
    }
    if let Some(szukaj) = &argumenty.szukaj {
        if !zaleznosci.slowa_frazy(szukaj)? {
            wyjscie.stderr("Podaj tekst do szukania.")?;
            return Ok(2);
        }
        let d = zaleznosci.szukaj(&plik, szukaj, argumenty.agent.as_deref())?;
        if argumenty.json {
            wyjscie.stdout(&json_dumps(&d, Some(1)))?;
        } else {
            wyjscie.stdout(&tekst_szukania(&d, zegar)?)?;
        }
        return Ok(0);
    }
    if let Some(dzien) = &argumenty.dzien
        && !zaleznosci.dzien_ok(dzien)?
    {
        wyjscie.stderr("Dzień podaj jako RRRR-MM-DD.")?;
        return Ok(2);
    }
    let d = zaleznosci.lista(&plik, argumenty.dzien.as_deref(), argumenty.agent.as_deref())?;
    if argumenty.json {
        wyjscie.stdout(&json_dumps(&d, Some(1)))?;
    } else {
        wyjscie.stdout(&tekst_dnia(&d, zegar)?)?;
    }
    Ok(0)
}

#[cfg(test)]
mod testy {
    use super::*;

    struct ZegarTest(std::vec::IntoIter<f64>);

    impl Zegar<Blad> for ZegarTest {
        fn strftime(&mut self, format: &str, ts: Option<f64>) -> Result<String, Blad> {
            let wynik = match format {
                "%H:%M" => match ts {
                    Some(1000.0) => "10:00",
                    Some(1060.0) => "10:01",
                    _ => "",
                },
                "%Y-%m-%d %H:%M:%S" => "2026-11-28 10:00:00",
                "%Y-%m-%d" => "2026-11-26",
                "%d.%m %H:%M" => "28.11 10:00",
                inny => panic!("format {inny}"),
            };
            Ok(wynik.to_string())
        }

        fn monotonic(&mut self) -> Result<f64, Blad> {
            Ok(self.0.next().unwrap_or(0.0))
        }
    }

    #[derive(Default)]
    struct WyjscieTest {
        out: Vec<String>,
        err: Vec<String>,
    }

    impl Wyjscie<Blad> for WyjscieTest {
        fn stdout(&mut self, tekst: &str) -> Result<(), Blad> {
            self.out.push(tekst.to_string());
            Ok(())
        }

        fn stderr(&mut self, tekst: &str) -> Result<(), Blad> {
            self.err.push(tekst.to_string());
            Ok(())
        }
    }

    struct ZaleznosciStopTest {
        karta_ok: bool,
        wynik: Value,
        blad: bool,
        wywolania: usize,
    }

    impl ZaleznosciStop<Blad> for ZaleznosciStopTest {
        fn karta_ok(&mut self, karta: &str) -> Result<bool, Blad> {
            Ok(self.karta_ok && karta.starts_with("t_"))
        }

        fn odwolaj(&mut self, _karta: &str, _powod: &str) -> Result<Value, Blad> {
            self.wywolania += 1;
            if self.blad {
                Err(Blad::komunikat(Rodzaj::ZlaWartosc, "przerwano"))
            } else {
                Ok(self.wynik.clone())
            }
        }
    }

    struct ZaleznosciOdwolaniaTest {
        checkout: Option<String>,
        kody: Vec<i32>,
        zywe: Vec<String>,
        blad: bool,
        zatrzymano: bool,
        srodowisko: usize,
        uruchomienia: usize,
    }

    fn odwolania(checkout: Option<&str>, kody: &[i32], zywe: &[&str]) -> ZaleznosciOdwolaniaTest {
        ZaleznosciOdwolaniaTest {
            checkout: checkout.map(str::to_string),
            kody: kody.to_vec(),
            zywe: zywe.iter().map(|s| (*s).to_string()).collect(),
            blad: false,
            zatrzymano: false,
            srodowisko: 0,
            uruchomienia: 0,
        }
    }

    impl ZaleznosciOdwolania<Blad> for ZaleznosciOdwolaniaTest {
        type Env = ();

        fn zapisz_odwolanie(&mut self, _karta: &str, _powod: &str) -> Result<(), Blad> {
            Ok(())
        }

        fn checkout(&mut self) -> Result<Option<String>, Blad> {
            Ok(self.checkout.clone())
        }

        fn srodowisko(&mut self) -> Result<(), Blad> {
            self.srodowisko += 1;
            Ok(())
        }

        fn uruchom_hermes(&mut self, _checkout: &str, _argumenty: &[String], _env: &()) -> Result<i32, Blad> {
            if self.blad {
                return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "przerwano"));
            }
            let kod = self.kody.get(self.uruchomienia).copied().unwrap_or(-1);
            self.uruchomienia += 1;
            Ok(kod)
        }

        fn zatrzymaj_karte(&mut self, _karta: &str) -> Result<(Vec<String>, Vec<String>), Blad> {
            self.zatrzymano = true;
            Ok((Vec::new(), self.zywe.clone()))
        }
    }

    #[test]
    fn teksty_granice() {
        let mut z = ZegarTest(vec![].into_iter());
        let puste = serde_json::json!({"dzien": "2026-11-28", "dni": [], "zadania": []});
        let s = tekst_dnia(&puste, &mut z).unwrap();
        assert!(s.contains("0 zadań") && s.contains("(brak wpisów; oś zbiera panel, gdy działa: jarvo up)"));
        let dni = serde_json::json!({"dzien": "2026-11-28", "dni": ["1","2","3","4","5","6","7","8"], "zadania": []});
        let s = tekst_dnia(&dni, &mut z).unwrap();
        assert!(s.starts_with("Oś floty 2026-11-28: 0 zadań (dni z wpisami: 1, 2, 3, 4, 5, 6, 7, …)"));
        let szukane = serde_json::json!({"q": "x", "trafien": 5, "zadania": [{
            "id": "t:1", "stan": "inny", "agent": "a", "zlecil": "b", "kanal": "panel", "tytul": "T",
            "start_at": 0, "koniec_at": 1000.0, "zasoby": [], "trafienie": null
        }]});
        let s = tekst_szukania(&szukane, &mut z).unwrap();
        assert!(s.starts_with("Oś floty, szukanie „x”: 5 trafień (pokazane 1 najnowszych)"));
        let wpis = serde_json::json!({"id": "x:1", "tytul": "Pusty", "rodzaj": "panel", "agent": "a",
            "zlecil": "b", "kanal": "panel", "stan": "nieznany", "wywolania": 0, "prompt": "", "wynik": ""});
        let w = tekst_wpisu(&wpis, &mut z).unwrap();
        assert!(w.contains("stan nieznany") && w.ends_with("Prompt:\n(brak)\n\nWynik:\n(brak)"));
    }

    #[test]
    fn polecenie_stop_bledy() {
        let mut z = ZaleznosciStopTest {
            karta_ok: true,
            wynik: serde_json::json!({}),
            blad: false,
            wywolania: 0,
        };
        let mut w = WyjscieTest::default();
        let mut a = ArgumentyStop {
            zadanie: "t_5b554892".to_string(),
            powod: vec![],
            json: false,
        };
        assert_eq!(polecenie_stop(&a, &mut z, &mut w).unwrap(), 2);
        assert_eq!(z.wywolania, 0);
        assert!(w.err[0].starts_with("Użycie: jarvo flota stop"));
        a.powod = vec!["powód".to_string()];
        assert!(polecenie_stop(&a, &mut z, &mut w).is_err());
        z.blad = true;
        assert!(polecenie_stop(&a, &mut z, &mut w).is_err());
    }

    #[test]
    fn czas_round_i_komunikat_jak_w_pythonie() {
        for (roznica, oczekiwane) in [
            (0.15, 0.1),
            (1.15, 1.1),
            (0.25, 0.2),
            (0.35, 0.3),
            (0.45, 0.5),
            (0.85, 0.8),
            (1.45, 1.4),
        ] {
            let mut z = odwolania(None, &[], &[]);
            let mut zegar = ZegarTest(vec![0.0, roznica].into_iter());
            let wynik = odwolaj("t_1", "powód", &mut z, &mut zegar).unwrap();
            assert_eq!(wynik["czas_s"].as_f64(), Some(oczekiwane), "różnica {roznica}");
        }
        let mut z = ZaleznosciStopTest {
            karta_ok: true,
            wynik: serde_json::json!({
                "lista": "zarchiwizowane na liście zadań",
                "zatrzymane": [],
                "zywe": [],
                "czas_s": 0.15,
                "kod": 0
            }),
            blad: false,
            wywolania: 0,
        };
        let mut w = WyjscieTest::default();
        let a = ArgumentyStop {
            zadanie: "t_1".to_string(),
            powod: vec!["powód".to_string()],
            json: false,
        };
        assert_eq!(polecenie_stop(&a, &mut z, &mut w).unwrap(), 0);
        assert!(w.out[0].contains("(0.1 s)"));
    }

    #[test]
    fn odwolaj_granice_i_przerwanie() {
        let mut z = odwolania(None, &[], &[]);
        let mut zegar = ZegarTest(vec![5.0, 5.0].into_iter());
        let wynik = odwolaj("t_1", "powód", &mut z, &mut zegar).unwrap();
        assert_eq!(wynik["lista"], "brak Hermesa");
        assert_eq!(wynik["lista_ok"], Value::Null);
        assert_eq!(wynik["kod"], serde_json::json!(0));
        assert_eq!(z.srodowisko, 0);

        let mut z = odwolania(Some("/hermes"), &[2, 2], &["a.scope"]);
        let mut zegar = ZegarTest(vec![10.0, 10.04].into_iter());
        let wynik = odwolaj("t_1", "powód", &mut z, &mut zegar).unwrap();
        assert_eq!(wynik["lista"], "lista zadań: kod 2 (sprawdź numer zadania)");
        assert_eq!(wynik["lista_ok"], serde_json::json!(false));
        assert_eq!(wynik["kod"], serde_json::json!(1));
        assert_eq!(wynik["czas_s"], serde_json::json!(0.0));
        assert_eq!((z.uruchomienia, z.zatrzymano), (2, true));

        let mut z = odwolania(Some("/hermes"), &[0, 0], &[]);
        z.blad = true;
        let mut zegar = ZegarTest(vec![1.0, 2.0].into_iter());
        assert!(odwolaj("t_1", "powód", &mut z, &mut zegar).is_err());
        assert!(!z.zatrzymano);
    }
}

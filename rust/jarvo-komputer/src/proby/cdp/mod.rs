//! Testowy styk sterownika CDP i wejścia natywnego (feature `proby`, tryb `proba-cdp`).
//! Prawdziwy Chromium, prawdziwy Sterownik i prawdziwe Wejscie; Python tylko przekazuje dane i odbiera wyniki.

mod most;
mod przegladarka;
mod sciezki;
mod sluchacz;
mod sterownik;
mod wejscie;

use std::collections::HashMap;
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use most::{BladProby, Most};

pub(crate) struct Probe {
    pub(crate) most: Arc<Most>,
    pub(crate) root: PathBuf,
    pub(crate) next: AtomicU64,
    pub(crate) przegladarki: Mutex<HashMap<u64, Arc<przegladarka::PrzegladarkaProby>>>,
    pub(crate) sterowniki: Mutex<HashMap<u64, Arc<sterownik::SterownikProby>>>,
    pub(crate) wejscia: Mutex<HashMap<u64, Arc<wejscie::WejscieProby>>>,
}

impl Probe {
    pub(crate) fn next_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn obsluz(&self, op: &str, msg: &Value) -> Result<Value, BladProby> {
        match op {
            "przegladarka_nowy" => przegladarka::nowy(self, msg),
            "przegladarka_start" => przegladarka::start(self, msg),
            "przegladarka_wyslij" => przegladarka::wyslij(self, msg),
            "przegladarka_dziala" => przegladarka::dziala(self, msg),
            "przegladarka_poll" => przegladarka::poll(self, msg),
            "przegladarka_pid" => przegladarka::pid(self, msg),
            "przegladarka_argumenty" => przegladarka::argumenty(self, msg),
            "przegladarka_zamknij" => przegladarka::zamknij(self, msg),

            "sterownik_nowy" => sterownik::nowy(self, msg),
            "sterownik_start" => sterownik::start(self, msg),
            "sterownik_ustaw_sciezke" => sterownik::ustaw_sciezke(self, msg),
            "sterownik_wywolaj" => sterownik::wywolaj(self, msg),
            "sterownik_obsluz_mcp" => sterownik::obsluz_mcp(self, msg),
            "sterownik_okno_info" => sterownik::okno_info(self, msg),
            "sterownik_okna_info" => sterownik::okna_info(self, msg),
            "sterownik_statystyki" => sterownik::statystyki(self, msg),
            "sterownik_pid" => sterownik::pid(self, msg),
            "sterownik_po_celu" => sterownik::po_celu(self, msg),
            "sterownik_podglad_stan" => sterownik::podglad_stan(self, msg),
            "sterownik_wzorce_fetch" => sterownik::wzorce_fetch(self, msg),
            "sterownik_podglad" => sterownik::podglad(self, msg),
            "sterownik_wejscie_wlasciciela" => sterownik::wejscie_wlasciciela(self, msg),
            "sterownik_zatrzymaj_podglad" => sterownik::zatrzymaj_podglad(self, msg),
            "sterownik_podglad_wlaczony" => sterownik::podglad_wlaczony(self, msg),
            "sterownik_zaparkuj" => sterownik::zaparkuj(self, msg),
            "sterownik_wlasciciel_przy_oknie" => sterownik::wlasciciel_przy_oknie(self, msg),
            "sterownik_opis_elementu" => sterownik::opis_elementu(self, msg),
            "sterownik_opis_w_punkcie" => sterownik::opis_w_punkcie(self, msg),
            "sterownik_opis_wezla" => sterownik::opis_wezla(self, msg),
            "sterownik_fokus" => sterownik::fokus(self, msg),
            "sterownik_jest_wzorzec" => sterownik::jest_wzorzec(self, msg),
            "sterownik_aktywne_okno" => sterownik::aktywne_okno(self, msg),
            "sterownik_nalezy" => sterownik::nalezy(self, msg),
            "sterownik_okno_dla" => sterownik::okno_dla(self, msg),
            "sterownik_zwolnij_okna" => sterownik::zwolnij_okna(self, msg),
            "sterownik_haslo_z_sejfu" => sterownik::haslo_z_sejfu(self, msg),
            "sterownik_zapisz_haslo" => sterownik::zapisz_haslo(self, msg),
            "sterownik_domena_hasla" => sterownik::domena_hasla(self, msg),
            "sterownik_gmail_gotowy" => sterownik::gmail_gotowy(self, msg),
            "sterownik_poczta_3ds" => sterownik::poczta_3ds(self, msg),
            "sterownik_karta_w_sejfie" => sterownik::karta_w_sejfie(self, msg),
            "sterownik_karta_floty" => sterownik::karta_floty(self, msg),
            "sterownik_bez_hasla" => sterownik::bez_hasla(self, msg),
            "sterownik_bez_hasla_w_strukturze" => sterownik::bez_hasla_w_strukturze(self, msg),
            "sterownik_bez_hasla_w_odpowiedzi" => sterownik::bez_hasla_w_odpowiedzi(self, msg),
            "sterownik_bez_karty" => sterownik::bez_karty(self, msg),
            "sterownik_cel_z_migawki" => sterownik::cel_z_migawki(self, msg),
            "sterownik_sprawdz_fokus_w" => sterownik::sprawdz_fokus_w(self, msg),
            "sterownik_fokus_po_kliknieciu" => sterownik::fokus_po_kliknieciu(self, msg),
            "sterownik_opoznienie_testowe" => sterownik::opoznienie_testowe(self, msg),
            "sterownik_marki_chromium" => sterownik::marki_chromium(self, msg),

            "wejscie_nowy" => wejscie::nowy(self, msg),
            "wejscie_ustaw_sterownik" => wejscie::ustaw_sterownik(self, msg),
            "wejscie_ustaw_kanban" => wejscie::ustaw_kanban(self, msg),
            "wejscie_sesja_nowa" => wejscie::sesja_nowa(self, msg),
            "sesja_dane" => wejscie::sesja_dane(self, msg),
            "sesja_klucz" => wejscie::sesja_klucz(self, msg),
            "sesja_zamknij" => wejscie::sesja_zamknij(self, msg),
            "wejscie_dziennik" => wejscie::dziennik(self, msg),
            "wejscie_polecenie" => wejscie::polecenie(self, msg),
            "wejscie_platnosci" => wejscie::platnosci(self, msg),
            "wejscie_zapisz_platnosc" => wejscie::zapisz_platnosc(self, msg),
            "wejscie_karta_bez_klikania" => wejscie::karta_bez_klikania(self, msg),
            "wejscie_zamknij" => wejscie::zamknij(self, msg),

            "marki_chromium" => {
                let pelna = msg.get("pelna").and_then(Value::as_str).unwrap_or("");
                let marka = msg.get("marka").and_then(Value::as_str);
                let (krotkie, pelne) = crate::sterownik::marki_chromium(pelna, marka);
                Ok(serde_json::json!([krotkie, pelne]))
            }
            "bez_numeru_karty" => {
                let tekst = msg.get("tekst").and_then(Value::as_str).unwrap_or("");
                Ok(Value::String(crate::sterownik::bez_numeru_karty(tekst)))
            }
            _ => Err(BladProby::nowy(
                "RuntimeError",
                format!("nieznana operacja próby: {op}"),
            )),
        }
    }

    fn zamknij(&self) {
        let wejscia: Vec<_> = self
            .wejscia
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        for w in wejscia {
            let sesje: Vec<_> = w
                .sesje
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .cloned()
                .collect();
            for s in sesje {
                s.stop.store(true, Ordering::SeqCst);
                s.klient.zamknij();
            }
            w.wej.zamknij_sesje();
        }
        let sterowniki: Vec<_> = self
            .sterowniki
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        for s in sterowniki {
            s.st.zatrzymaj_podglad();
        }
        let przegladarki: Vec<_> = self
            .przegladarki
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        for b in przegladarki {
            let _ = b.p.zamknij(2.0);
        }
    }
}

fn katalog_proby() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let p = std::env::temp_dir().join(format!(
        "jarvo-proba-cdp-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&p);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700));
    }
    p
}

pub(crate) fn main() -> i32 {
    let most = Most::new();
    let probe = Arc::new(Probe {
        most: Arc::clone(&most),
        root: katalog_proby(),
        next: AtomicU64::new(0),
        przegladarki: Mutex::new(HashMap::new()),
        sterowniki: Mutex::new(HashMap::new()),
        wejscia: Mutex::new(HashMap::new()),
    });
    let stdin = std::io::stdin();
    let mut reader = std::io::BufReader::new(stdin.lock());
    let mut linia = String::new();
    loop {
        linia.clear();
        match reader.read_line(&mut linia) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let tekst = linia.trim();
        if tekst.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(tekst) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let typ = msg.get("typ").and_then(Value::as_str).unwrap_or("");
        if typ == "odpowiedz" || typ == "blad" {
            if msg.get("id").and_then(Value::as_str).is_some() {
                most.przyjmij_odpowiedz(&msg);
            }
            continue;
        }
        if typ != "zadanie" {
            continue;
        }
        let op = msg
            .get("op")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if op == "koniec" {
            most.odpowiedz_zadanie(&msg, Ok(Value::Null));
            break;
        }
        let probe2 = Arc::clone(&probe);
        let most2 = Arc::clone(&most);
        let msg2 = msg.clone();
        let op2 = op.clone();
        let _ = std::thread::Builder::new()
            .name(format!("proba-{op}"))
            .spawn(move || {
                let wynik = probe2.obsluz(&op2, &msg2);
                most2.odpowiedz_zadanie(&msg2, wynik);
            });
    }
    probe.zamknij();
    0
}

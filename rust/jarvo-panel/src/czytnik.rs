//! Czytnik sesji Hermesa do osi rozmów panelu (`hq/plugin/czytnik.py`): wiersze jednej sesji ze `state.db`
//! profilu, tylko do odczytu, bez Pythona.
//!
//! Projekcja Hermesa 1.0.8 jest w `projekcja::projektuj`: wiersze widoku DISPLAY ze `state.db` (widoczne, bez
//! `model_only`, grupowanie po
//! `display_order` przy pełnym indeksie albo deduplikacja po tożsamości w starych sesjach), streszczenia
//! kompresji, nieudane tury i kontekst tury w wierszu użytkownika. Wyjście tekstowe jest redagowane
//! `crate::utajnij`.

mod projekcja;
mod przyrost;

use crate::lokalne::PROFIL_LEKKI;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{float_json, parsuj, prawdziwa, repr_float, tekst_pythona, typ_pythona};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::sqlite;
use jarvo_fundament::system;
use jarvo_logika_panelu::hq_agenci;
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_pamiec::PamiecBajtow;
pub(crate) use jarvo_logika_panelu::hq_scalanie::bez_dopisku;
use jarvo_logika_panelu::hq_scalanie::{SesjaLinii, Wiersze, ZNAK_DOPISKU};
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, OptionalExtension, params_from_iter};
use serde_json::{Map, Number, Value};

const PREFIKS_JSON: &str = "\0json:";
const KONTEKST_TURY: &str = "\n<memory-context>";
const PRZEDROSTKI_STRESZCZENIA: [&str; 2] = ["[CONTEXT COMPACTION — ", "[CONTEXT SUMMARY]:"];
const GRANICA_SCALENIA: &str = "[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]";
const NIEUDANA_TURA: [&str; 4] = [
    concat!(
        "Your request was not processed. ",
        "Send it again if you still want me to carry it out.",
    ),
    concat!(
        "This turn did not complete. Some actions may already have run; ",
        "verify their effects before resending.",
    ),
    concat!(
        "An automated delivery was interrupted and was not run again. ",
        "Some actions may already have run; verify their effects.",
    ),
    concat!(
        "Hermes restarted before it finished your last message, so that request was stopped ",
        "and will not be run again. It may have partly run: check what it did before you send it again. ",
        "The conversation is not paused, so your next message runs normally.",
    ),
];
const BRAK_SESJI: &str = "brak_sesji";
const STEER_OTWARCIE: &str = "[OUT-OF-BAND USER MESSAGE";
const STEER_ZAMKNIECIE: &str = "[/OUT-OF-BAND USER MESSAGE]";
const WIDOCZNE: &str = " AND (active = 1 OR compacted = 1)";
const BEZ_MODEL_ONLY: &str = concat!(
    " AND COALESCE(json_extract(CASE WHEN json_valid(display_metadata) THEN display_metadata ",
    "ELSE json_object() END, '$.model_only'), 0) = 0"
);
const SCHEMAT_WYMAGANY: [(&str, &[&str]); 3] = [
    (
        "messages",
        &[
            "id",
            "session_id",
            "role",
            "content",
            "tool_calls",
            "tool_call_id",
            "tool_name",
            "timestamp",
            "active",
            "compacted",
            "_compressed_summary",
            "display_kind",
            "display_metadata",
            "display_order",
        ],
    ),
    (
        "sessions",
        &[
            "id",
            "source",
            "title",
            "parent_session_id",
            "started_at",
            "last_activity_at",
            "end_reason",
        ],
    ),
    (
        "session_turn_leases",
        &["conversation_id", "holder", "acquired_at", "expires_at"],
    ),
];

/// Tożsamość pliku i `PRAGMA data_version`.
type WersjaBazy = ((u64, u64), i64);
type Polaczenia = HashMap<PathBuf, ((u64, u64), Connection)>;
/// Plik bazy i sesje rodowodu, wersja bazy, wiersze.
type OdczytLinii = ((PathBuf, Vec<String>), WersjaBazy, Arc<Vec<SesjaCzytnika>>);

/// Ile odczytów linii zostaje w pamięci; najdawniej użyte wypadają.
const PAMIEC_ODCZYTOW: usize = 16;

static WERSJE: LazyLock<Mutex<Polaczenia>> = LazyLock::new(Mutex::default);
static PAMIEC_CZYTNIKA: LazyLock<Mutex<Vec<OdczytLinii>>> = LazyLock::new(Mutex::default);

/// `_Wersje.wersja`: `data_version` liczy zapisy innych połączeń tylko względem tego samego połączenia, więc na plik
/// jest jedno stałe; ta sama liczba = te same wiersze, także po zmianie wiersza w miejscu.
fn wersja_bazy(sciezka: &Path) -> Option<WersjaBazy> {
    let ident = system::identyfikator_pliku(sciezka, &std::fs::metadata(sciezka).ok()?).ok()?;
    let mut wersje = WERSJE.lock().unwrap_or_else(|e| e.into_inner());
    if wersje.get(sciezka).is_none_or(|(stara, _)| *stara != ident) {
        wersje.remove(sciezka);
        wersje.insert(sciezka.to_owned(), (ident, otworz_baze(sciezka).ok()?));
    }
    let (_, conn) = wersje.get(sciezka)?;
    match conn.query_row("PRAGMA data_version", [], |r| r.get(0)) {
        Ok(numer) => Some((ident, numer)),
        Err(_) => {
            wersje.remove(sciezka);
            None
        }
    }
}

/// Sesja rodowodu członka: `stan` ok albo brak_sesji, wiersze i ich skróty liczone raz przy odczycie. Kopia dzieli
/// wiersze, więc odświeżenie rozmowy bez nowych zapisów niczego nie kopiuje.
#[derive(Debug, Clone)]
pub(crate) struct SesjaCzytnika {
    sesja_id: String,
    stan: &'static str,
    pub(crate) wiersze: Arc<Wiersze>,
    skroty: Arc<Vec<usize>>,
}

impl SesjaCzytnika {
    fn nowa(sesja_id: &str, wiersze: Option<Vec<Value>>) -> Self {
        let mut sesja = SesjaCzytnika {
            sesja_id: sesja_id.to_owned(),
            stan: if wiersze.is_some() { "ok" } else { BRAK_SESJI },
            wiersze: Arc::default(),
            skroty: Arc::default(),
        };
        sesja.dopisz(wiersze.unwrap_or_default());
        sesja
    }

    fn dopisz(&mut self, nowe: Vec<Value>) {
        if nowe.is_empty() {
            return;
        }
        Arc::make_mut(&mut self.skroty).extend(nowe.iter().map(|w| {
            let mut h = DefaultHasher::new();
            haszuj_wartosc(w, &mut h);
            h.finish() as usize
        }));
        Arc::make_mut(&mut self.wiersze).dopisz(&nowe);
    }

    pub(crate) fn do_osi<K>(&self, klucz: impl Fn(u64) -> K) -> SesjaLinii<K> {
        let id_wierszy = (!self.wiersze.is_empty()).then(|| {
            let mut h = DefaultHasher::new();
            self.skroty.hash(&mut h);
            klucz(h.finish())
        });
        SesjaLinii {
            sesja_id: Value::String(self.sesja_id.clone()),
            stan: Value::String(self.stan.to_owned()),
            wiersze: self.wiersze.clone(),
            id_wierszy,
            wiersze_id: self.skroty.clone(),
        }
    }
}

fn haszuj_wartosc(v: &Value, h: &mut DefaultHasher) {
    match v {
        Value::Null => 0u8.hash(h),
        Value::Bool(b) => {
            1u8.hash(h);
            b.hash(h);
        }
        Value::Number(n) => {
            2u8.hash(h);
            if let Some(i) = n.as_i64() {
                3u8.hash(h);
                i.hash(h);
            } else if let Some(u) = n.as_u64() {
                4u8.hash(h);
                u.hash(h);
            } else if let Some(f) = n.as_f64() {
                5u8.hash(h);
                f.to_bits().hash(h);
            } else {
                6u8.hash(h);
                n.to_string().hash(h);
            }
        }
        Value::String(s) => {
            7u8.hash(h);
            s.hash(h);
        }
        Value::Array(a) => {
            8u8.hash(h);
            a.len().hash(h);
            for x in a {
                haszuj_wartosc(x, h);
            }
        }
        Value::Object(o) => {
            9u8.hash(h);
            o.len().hash(h);
            for (k, x) in o {
                k.hash(h);
                haszuj_wartosc(x, h);
            }
        }
    }
}

/// `Czytnik.linia`: każda sesja rodowodu członka.
pub(crate) fn linia(home: &Path, agent: &str, sesje: &[String]) -> Result<Arc<Vec<SesjaCzytnika>>, Blad> {
    if sesje.is_empty() {
        return Ok(Arc::default());
    }
    let sciezka = state_db_dla_agenta(home, agent)?;
    if !sciezka.exists() {
        return Ok(Arc::new(
            sesje.iter().map(|sid| SesjaCzytnika::nowa(sid, None)).collect(),
        ));
    }
    let klucz = (sciezka.clone(), sesje.to_vec());
    let wersja = wersja_bazy(&sciezka);
    if let Some(wersja) = &wersja {
        let mut pamiec = PAMIEC_CZYTNIKA.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = pamiec.iter().position(|(k, w, _)| *k == klucz && w == wersja) {
            let wpis = pamiec.remove(i);
            let wiersze = wpis.2.clone();
            pamiec.push(wpis);
            drop(pamiec);
            przyrost::odswiez(&sciezka, sesje);
            return Ok(wiersze);
        }
    }
    let conn = otworz_baze(&sciezka)?;
    let brak = sprawdz_schemat_conn(&conn)?;
    if !brak.is_empty() {
        return Err(Blad::komunikat(
            Rodzaj::Runtime,
            format!("{agent}: brak kolumn {}", brak.join(", ")),
        ));
    }
    let mut out = Vec::with_capacity(sesje.len());
    for sid in sesje {
        // zły wiersz spoza widoku psuje tylko pamięć przyrostu, a rozmowa ma się dalej czytać
        out.push(przyrost::czytaj(&conn, &sciezka, sid).or_else(|_| przyrost::bez_pamieci(&conn, sid))?);
    }
    let out = Arc::new(out);
    if let Some(wersja) = wersja {
        let mut pamiec = PAMIEC_CZYTNIKA.lock().unwrap_or_else(|e| e.into_inner());
        pamiec.retain(|(k, _, _)| *k != klucz);
        if pamiec.len() >= PAMIEC_ODCZYTOW {
            pamiec.remove(0);
        }
        pamiec.push((klucz, wersja, out.clone()));
    }
    Ok(out)
}

/// Czy proces z `pid=<n>` w dzierżawie tury jeszcze jest. Zabita brama jej nie oddaje i dzierżawa stoi do końca swoich
/// 5 minut; Hermes przejmuje taką od razu. Zakończony proces, którego rodzic nie odebrał (zombie), też już nie pracuje.
/// Dzierżawa bez numeru procesu i każda wątpliwość = żyje.
pub(crate) fn dzierzawca_zyje(trzyma: &str) -> bool {
    let pid = trzyma
        .split(':')
        .find_map(|c| c.strip_prefix("pid=")?.parse::<i32>().ok());
    let Some(pid) = pid.filter(|p| *p > 0) else {
        return true;
    };
    #[cfg(unix)]
    {
        // SAFETY: sygnał 0 tylko sprawdza, czy proces istnieje.
        if unsafe { libc::kill(pid, 0) } != 0 {
            return std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH);
        }
        // kill(pid, 0) widzi też zombie. Nazwa procesu w nawiasach może sama zawierać „)”.
        #[cfg(target_os = "linux")]
        if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            && let Some((_, stan)) = stat.rsplit_once(')')
        {
            return !stan.starts_with(" Z ");
        }
        #[cfg(target_os = "macos")]
        {
            // SAFETY: proc_bsdinfo zawiera wyłącznie liczby i tablice liczb.
            let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
            let rozmiar = std::mem::size_of_val(&info) as i32;
            // XNU szuka również zombie tylko przy niezerowym trzecim argumencie.
            // SAFETY: PROC_PIDTBSDINFO zapisuje proc_bsdinfo do bufora podanego rozmiaru.
            let n = unsafe {
                libc::proc_pidinfo(
                    pid,
                    libc::PROC_PIDTBSDINFO,
                    1,
                    std::ptr::from_mut(&mut info).cast(),
                    rozmiar,
                )
            };
            if n == rozmiar && info.pbi_pid == pid as u32 {
                return info.pbi_status != libc::SZOMB;
            }
        }
        true
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: OpenProcess z prawem zapytania; uchwyt zamykany niżej.
        let uchwyt = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32) };
        if uchwyt.is_null() {
            // tylko ten błąd znaczy, że procesu nie ma; odmowa dostępu to brama z wyższymi uprawnieniami
            return std::io::Error::last_os_error().raw_os_error() != Some(ERROR_INVALID_PARAMETER as i32);
        }
        let mut kod = 0;
        // SAFETY: uchwyt otwarty powyżej, wskaźnik na lokalną zmienną.
        let znany = unsafe { GetExitCodeProcess(uchwyt, &mut kod) } != 0;
        // SAFETY: uchwyt otwarty powyżej, zamykany raz.
        unsafe { CloseHandle(uchwyt) };
        !znany || kod == STILL_ACTIVE as u32
    }
}

#[cfg(all(test, windows))]
mod testy_dzierzawy {
    use super::dzierzawca_zyje;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Security::{
        ACL, ACL_REVISION, DACL_SECURITY_INFORMATION, InitializeAcl, InitializeSecurityDescriptor, SECURITY_DESCRIPTOR,
        SetKernelObjectSecurity, SetSecurityDescriptorDacl,
    };

    /// Brama uruchomiona jako administrator odmawia panelowi dostępu, a dalej prowadzi turę.
    #[test]
    fn proces_bez_dostepu_zyje_a_zakonczony_nie() {
        let ping = || {
            std::process::Command::new("ping")
                .args(["-n", "60", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        };
        let trzyma = |pid: u32| format!("pid={pid}:turn=x");
        let (mut cudza, mut nasza) = (ping(), ping());
        // SAFETY: pusta lista dostępu i jej opis leżą na stosie do końca bloku; uchwyt procesu trzyma `cudza`.
        let odmowa = unsafe {
            let mut lista: ACL = std::mem::zeroed();
            let mut opis: SECURITY_DESCRIPTOR = std::mem::zeroed();
            let opis = (&raw mut opis).cast();
            InitializeAcl(&mut lista, size_of::<ACL>() as u32, ACL_REVISION) != 0
                && InitializeSecurityDescriptor(opis, 1) != 0
                && SetSecurityDescriptorDacl(opis, 1, &lista, 0) != 0
                && SetKernelObjectSecurity(cudza.as_raw_handle(), DACL_SECURITY_INFORMATION, opis) != 0
        };
        let zywe = [&cudza, &nasza].map(|p| dzierzawca_zyje(&trzyma(p.id())));
        for p in [&mut cudza, &mut nasza] {
            p.kill().unwrap();
            p.wait().unwrap();
        }
        assert!(odmowa);
        assert_eq!(zywe, [true, true]);
        assert!(!dzierzawca_zyje(&trzyma(nasza.id())));
        assert!(!dzierzawca_zyje(&trzyma(0x7fff_fffc)));
    }
}

/// Numer przebiegu w treści dopisku. Tylko po nim panel i brama (`sesje/plugin/dopiski.py`) poznają, czy ta wiadomość
/// weszła do tury: ten sam tekst właściciel może napisać dwa razy, a wiersz dopisku ma w Hermesie różne rodzaje.
pub(crate) fn znak_dopisku(pid: &str) -> String {
    format!("{ZNAK_DOPISKU}, nr {pid}.")
}

/// Dopisek z numerem i przypomnieniem o zleceniu w toku: bez niego model odpowiada na dopisek i kończy turę, a zlecenie
/// zostaje. Całą linię panel wycina z rozmowy.
pub(crate) fn z_przypomnieniem(pid: &str, tekst: &str, zlecenie: &str) -> String {
    let znak = znak_dopisku(pid);
    let zlecenie = zlecenie.split_whitespace().collect::<Vec<_>>().join(" ");
    if zlecenie.is_empty() {
        return format!("{tekst}\n\n{znak}]");
    }
    let krotko: String = zlecenie.chars().take(300).collect();
    format!(
        "{tekst}\n\n{znak} Odpowiedz właścicielowi krótko i w tej samej turze pracuj dalej nad wcześniejszym \
         zleceniem: „{krotko}”. Turę kończysz, gdy jest zrobione albo gdy właściciel je odwołał lub zmienił.]"
    )
}

/// Tekst dopisku z wiersza `steer` (bez znacznika Hermesa); wynik przechodzi przez `crate::utajnij`.
pub(crate) fn tekst_steera(tresc: &str) -> String {
    crate::utajnij(&tekst_steera_surowy(tresc))
}

/// Czy wiersz `steer` niesie dopisek `tekst` całymi liniami, po kolei.
pub(crate) fn dopisek_w_steerze(tresc: &str, tekst: &str) -> bool {
    let szukane: Vec<&str> = system::py_strip(tekst).split('\n').collect();
    if szukane.len() == 1 && szukane[0].is_empty() {
        return false;
    }
    let surowy = tekst_steera_surowy(tresc);
    let linie: Vec<&str> = surowy.split('\n').collect();
    if linie.len() < szukane.len() {
        return false;
    }
    linie.windows(szukane.len()).any(|okno| okno == szukane.as_slice())
}

/// Najwięcej wierszy przy pierwszym czytaniu tekstów agenta.
const WIERSZY_TEKSTOW: i64 = 20_000;

/// (ostatni wiersz, [(chwila, tekst)]): co agent napisał we wszystkich swoich sesjach, także w rutynach, od wiersza `po`.
pub(crate) fn teksty_agenta(
    home: &Path,
    agent: &str,
    po: Option<i64>,
    od: f64,
) -> Result<(i64, Vec<(f64, String)>), Blad> {
    let sciezka = state_db_dla_agenta(home, agent)?;
    if !sciezka.exists() {
        return Ok((0, Vec::new()));
    }
    teksty_od(&otworz_baze(&sciezka)?, po, od)
}

fn teksty_od(conn: &Connection, po: Option<i64>, od: f64) -> Result<(i64, Vec<(f64, String)>), Blad> {
    let ostatni: i64 = conn.query_row("SELECT COALESCE(MAX(id), 0) FROM messages", [], |w| w.get(0))?;
    // numeracja mogła zacząć się od nowa po naprawie bazy
    let po = po.filter(|p| *p <= ostatni).unwrap_or(ostatni - WIERSZY_TEKSTOW);
    let mut stmt = conn.prepare(
        "SELECT timestamp, content FROM messages WHERE id > ? AND id <= ? AND role = 'assistant' AND timestamp >= ?",
    )?;
    let wiersze = stmt
        .query_map(rusqlite::params![po, ostatni, od], |w| {
            Ok((w.get::<_, f64>(0)?, wartosc_z_ref(w.get_ref(1)?)))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut teksty = Vec::with_capacity(wiersze.len());
    for (kiedy, tresc) in wiersze {
        let tekst = tekst_tresci(&dekoduj_tresc(&tresc?));
        if !tekst.trim().is_empty() {
            teksty.push((kiedy, tekst));
        }
    }
    Ok((ostatni, teksty))
}

/// `Czytnik.odpowiedz_tury` dla osi floty: ostatni tekst asystenta w turze zaczętej wierszem `po_id`.
pub(crate) fn odpowiedz_tury(home: &Path, agent: &str, sesje: &[String], po_id: i64) -> Result<String, Blad> {
    let sciezka = match state_db_dla_agenta(home, agent) {
        Ok(sciezka) => sciezka,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            ..
        }) => return Ok(String::new()),
        Err(blad) => return Err(blad),
    };
    if !sciezka.exists() || sesje.is_empty() || po_id <= 0 {
        return Ok(String::new());
    }
    let Ok(conn) = otworz_baze(&sciezka) else {
        return Ok(String::new());
    };
    let Ok(tekst) = tekst_tury(&conn, sesje, po_id, 400, true) else {
        return Ok(String::new());
    };
    Ok(crate::utajnij(&tekst))
}

fn tekst_steera_surowy(tresc: &str) -> String {
    let t = system::py_strip(tresc);
    if t.starts_with(STEER_OTWARCIE) && t.ends_with(STEER_ZAMKNIECIE) {
        let reszta = t.split_once('\n').map_or("", |(_, reszta)| reszta);
        let bez = if reszta.len() >= STEER_ZAMKNIECIE.len() {
            &reszta[..reszta.len() - STEER_ZAMKNIECIE.len()]
        } else {
            ""
        };
        return bez_dopisku(bez.trim_matches('\n'));
    }
    bez_dopisku(t)
}

pub(crate) fn znani_agenci(home: &Path) -> Result<HashSet<String>, Blad> {
    let fleet_json = home
        .join("plugins")
        .join("jarvo-hq")
        .join("dashboard")
        .join("fleet.json");
    let env_dir = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(home, env_dir.as_deref());
    let agenci_json = jarvo_dir.join("state").join("agenci.json");
    let mut agenci = hq_agenci::Agenci::nowy(fleet_json, agenci_json);
    let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
    Ok(z_lekkim(agenci.nazwy(tryb)?))
}

/// Nazwy agentów floty razem z lekkim profilem Jarva.
pub(crate) fn z_lekkim(lista: Vec<Value>) -> HashSet<String> {
    let mut znani: HashSet<String> = lista
        .into_iter()
        .filter_map(|v| match v {
            Value::String(s) => Some(s),
            _ => None,
        })
        .collect();
    if znani.contains("jarvo") {
        znani.insert(PROFIL_LEKKI.to_owned());
    }
    znani
}

/// `state.db` profilu po rozwiązaniu dowiązań; `None`: zła nazwa albo plik poza katalogiem profili.
pub(crate) fn plik_state_db(home: &Path, agent: &str) -> Option<PathBuf> {
    if !hq_agenci::profil_pasuje(agent) {
        return None;
    }
    let root = home.join("profiles");
    let root_r = rozwiaz_sciezke(&root);
    let katalog = rozwiaz_sciezke(&root.join(agent));
    let sciezka = rozwiaz_sciezke(&katalog.join("state.db"));
    (katalog.starts_with(&root_r) && sciezka != root_r && sciezka.starts_with(&root_r)).then_some(sciezka)
}

fn state_db_dla_agenta(home: &Path, agent: &str) -> Result<PathBuf, Blad> {
    let znani = znani_agenci(home)?;
    if !hq_agenci::profil_pasuje(agent) || !znani.contains(agent) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznany profil {}", system::repr_napisu(agent)),
        ));
    }
    plik_state_db(home, agent).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("profil {} poza katalogiem profili", system::repr_napisu(agent)),
        )
    })
}

/// `Path.resolve()` bez wymagania istnienia końcowego pliku (dowiązania w istniejącym prefiksie są rozwiązywane).
pub(crate) fn rozwiaz_sciezke(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(p),
            Err(_) => p.to_path_buf(),
        }
    };
    let mut wynik = PathBuf::new();
    if rozwiaz_sciezke_wew(&abs, &mut wynik, 0).is_none() {
        return std::fs::canonicalize(&abs).unwrap_or(abs);
    }
    if wynik.as_os_str().is_empty() { abs } else { wynik }
}

fn rozwiaz_sciezke_wew(p: &Path, wynik: &mut PathBuf, glebokosc: usize) -> Option<()> {
    if glebokosc > 40 {
        return None;
    }
    for comp in p.components() {
        match comp {
            Component::Prefix(pre) => wynik.push(pre.as_os_str()),
            Component::RootDir => {
                if !wynik.has_root() {
                    wynik.push(comp.as_os_str());
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                wynik.pop();
            }
            Component::Normal(czesc) => {
                let kandydat = wynik.join(czesc);
                match std::fs::symlink_metadata(&kandydat) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        let cel = std::fs::read_link(&kandydat).ok()?;
                        if cel.is_absolute() {
                            wynik.clear();
                        }
                        rozwiaz_sciezke_wew(&cel, wynik, glebokosc + 1)?;
                    }
                    _ => *wynik = kandydat,
                }
            }
        }
    }
    Some(())
}

fn otworz_baze(sciezka: &Path) -> Result<Connection, Blad> {
    let conn = sqlite::otworz_ro(sciezka, Duration::from_secs(5))?;
    conn.execute_batch("PRAGMA query_only = 1")?;
    Ok(conn)
}

pub(crate) fn stan_schematu(home: &Path, agenci: &[Value]) -> &'static str {
    for agent in agenci.iter().filter_map(|a| a.get("name")?.as_str()) {
        let Ok(plik) = state_db_dla_agenta(home, agent) else {
            return "nieznany";
        };
        if !plik.exists() {
            continue;
        }
        match otworz_baze(&plik).and_then(|conn| sprawdz_schemat_conn(&conn)) {
            Ok(braki) if braki.is_empty() => (),
            Ok(_) => return "zmieniony",
            Err(_) => return "nieznany",
        }
    }
    "ok"
}

fn sprawdz_schemat_conn(conn: &Connection) -> Result<Vec<String>, Blad> {
    let mut brak = Vec::new();
    for (tabela, kolumny) in SCHEMAT_WYMAGANY {
        let sa = kolumny_tabeli(conn, tabela)?;
        for kolumna in kolumny {
            if !sa.contains(*kolumna) {
                brak.push(format!("{tabela}.{kolumna}"));
            }
        }
    }
    Ok(brak)
}

fn kolumny_tabeli(conn: &Connection, tabela: &str) -> Result<HashSet<String>, Blad> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({tabela})"))?;
    let mut rows = stmt.query([])?;
    let mut kolumny = HashSet::new();
    while let Some(row) = rows.next()? {
        let nazwa: String = row.get(1)?;
        kolumny.insert(nazwa);
    }
    Ok(kolumny)
}

/// (najwyższe id, ile wierszy po kompresji) dla sesji: z indeksów, a w bazie bez nich z wierszy.
pub(crate) fn stan_sesji(conn: &Connection, sesje: &[String]) -> rusqlite::Result<(i64, i64)> {
    if sesje.is_empty() {
        return Ok((0, 0));
    }
    let miejsca = vec!["?"; sesje.len()].join(", ");
    let max_id = conn.query_row(
        &format!("SELECT COALESCE(MAX(id), 0) FROM messages WHERE session_id IN ({miejsca})"),
        rusqlite::params_from_iter(sesje),
        |r| r.get(0),
    )?;
    let z_indeksu = format!(
        "SELECT COUNT(*) FROM messages INDEXED BY idx_messages_display_page \
         WHERE session_id IN ({miejsca}) AND (active = 1 OR compacted = 1) AND active = 0"
    );
    let z_wierszy = format!("SELECT COALESCE(SUM(compacted = 1), 0) FROM messages WHERE session_id IN ({miejsca})");
    let mut stmt = conn.prepare(&z_indeksu).or_else(|_| conn.prepare(&z_wierszy))?;
    Ok((max_id, stmt.query_row(rusqlite::params_from_iter(sesje), |r| r.get(0))?))
}

fn ma_pelny_indeks(conn: &Connection, sesja_id: &str, kolumny: &HashSet<String>) -> Result<bool, Blad> {
    if !kolumny.contains("display_order") || !kolumny.contains("display_identity") {
        return Ok(false);
    }
    let sql = format!(
        "SELECT 1 FROM messages WHERE session_id = ?{} AND (display_order IS NULL OR display_identity IS NULL) LIMIT 1",
        WIDOCZNE
    );
    let jest = conn
        .query_row(&sql, rusqlite::params![sesja_id], |_| Ok(1i64))
        .optional()?;
    Ok(jest.is_none())
}

fn wiersze_widoku(conn: &Connection, sesja_id: &str) -> Result<Vec<Map<String, Value>>, Blad> {
    let kolumny = kolumny_tabeli(conn, "messages")?;
    let indeks = ma_pelny_indeks(conn, sesja_id, &kolumny)?;
    if indeks {
        let sql = format!(
            r#"WITH page AS (SELECT display_order FROM messages WHERE session_id = ?{}{}
                              GROUP BY display_order)
                SELECT (
                    SELECT candidate.id FROM messages AS candidate
                    WHERE candidate.session_id = ? AND candidate.display_order = page.display_order
                      AND (candidate.active = 1 OR candidate.compacted = 1){}
                    ORDER BY candidate.active DESC, candidate.id DESC LIMIT 1) AS wybrany
                FROM page ORDER BY page.display_order ASC"#,
            WIDOCZNE, BEZ_MODEL_ONLY, BEZ_MODEL_ONLY
        );
        return wiersze_po_id(conn, &sql, &[&sesja_id, &sesja_id]);
    }
    let sql = format!(
        "SELECT id FROM messages WHERE session_id = ?{} ORDER BY id ASC",
        WIDOCZNE
    );
    let wiersze = wiersze_po_id(conn, &sql, &[&sesja_id])?;
    let mut wybrane: Vec<Map<String, Value>> = Vec::new();
    let mut indeksy: HashMap<KluczTozsamosci, usize> = HashMap::new();
    for r in wiersze {
        if let Some(meta_map) = meta_z_wiersza(&r)
            && meta_map.get("model_only").is_some_and(prawdziwa)
        {
            continue;
        }
        let klucz = klucz_tozsamosci(&r);
        match indeksy.get(&klucz) {
            Some(&idx) => {
                if aktywnosc_id(&r) > aktywnosc_id(&wybrane[idx]) {
                    wybrane[idx] = r;
                }
            }
            None => {
                indeksy.insert(klucz, wybrane.len());
                wybrane.push(r);
            }
        }
    }
    Ok(wybrane)
}

/// Całe wiersze po numerach z `sql`: SQLite sortuje same numery, a nie treści (te trafiały do pliku tymczasowego).
fn wiersze_po_id(
    conn: &Connection,
    sql: &str,
    parametry: &[&dyn rusqlite::ToSql],
) -> Result<Vec<Map<String, Value>>, Blad> {
    let mut stmt = conn.prepare(sql)?;
    let numery = stmt
        .query_map(parametry, |w| w.get::<_, Option<i64>>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut stmt = conn.prepare("SELECT * FROM messages WHERE id = ?")?;
    let kolumny: Vec<String> = stmt.column_names().map(str::to_owned).collect();
    let mut wynik = Vec::with_capacity(numery.len());
    for numer in numery.into_iter().flatten() {
        let mut rows = stmt.query([numer])?;
        if let Some(row) = rows.next()? {
            wynik.push(mapa_wiersza(row, &kolumny)?);
        }
    }
    Ok(wynik)
}

fn mapa_wiersza(row: &rusqlite::Row<'_>, kolumny: &[String]) -> Result<Map<String, Value>, Blad> {
    let mut mapa = Map::with_capacity(kolumny.len());
    for (i, kolumna) in kolumny.iter().enumerate() {
        mapa.insert(kolumna.clone(), wartosc_z_ref(row.get_ref(i)?)?);
    }
    Ok(mapa)
}

fn pobierz_wiersze(conn: &Connection, sql: &str, parametry: Vec<SqlValue>) -> Result<Vec<Map<String, Value>>, Blad> {
    let mut stmt = conn.prepare(sql)?;
    let kolumny: Vec<String> = stmt.column_names().map(str::to_owned).collect();
    let mut rows = stmt.query(params_from_iter(parametry))?;
    let mut wynik = Vec::new();
    while let Some(row) = rows.next()? {
        wynik.push(mapa_wiersza(row, &kolumny)?);
    }
    Ok(wynik)
}

pub(crate) fn wartosc_z_ref(v: ValueRef<'_>) -> Result<Value, Blad> {
    match v {
        ValueRef::Null => Ok(Value::Null),
        ValueRef::Integer(i) => Ok(Value::from(i)),
        ValueRef::Real(f) => Ok(liczba_z_f64(f)),
        ValueRef::Text(b) => match std::str::from_utf8(b) {
            Ok(s) => Ok(Value::String(s.to_owned())),
            Err(_) => Err(Blad::komunikat(Rodzaj::Sqlite, "Could not decode to UTF-8".to_owned())),
        },
        ValueRef::Blob(b) => Ok(Value::String(repr_bajtow(b))),
    }
}

fn repr_bajtow(b: &[u8]) -> String {
    let cudzyslow = if b.contains(&b'\'') && !b.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut wynik = String::from("b");
    wynik.push(cudzyslow);
    for &z in b {
        match z {
            b'\\' => wynik.push_str("\\\\"),
            b'\n' => wynik.push_str("\\n"),
            b'\r' => wynik.push_str("\\r"),
            b'\t' => wynik.push_str("\\t"),
            z if z == cudzyslow as u8 => {
                wynik.push('\\');
                wynik.push(z as char);
            }
            0x20..=0x7e => wynik.push(z as char),
            z => wynik.push_str(&format!("\\x{z:02x}")),
        }
    }
    wynik.push(cudzyslow);
    wynik
}

fn liczba_z_f64(f: f64) -> Value {
    if f.is_finite() {
        Number::from_f64(f).map_or(Value::Null, Value::Number)
    } else {
        Value::String(repr_float_py(f))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum KluczWartosc {
    Null,
    Int(i64),
    Real(u64),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct KluczTozsamosci([KluczWartosc; 6]);

fn klucz_wartosci(v: &Value) -> KluczWartosc {
    match v {
        Value::Null => KluczWartosc::Null,
        Value::Bool(b) => KluczWartosc::Int(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return KluczWartosc::Int(i);
            }
            if let Some(u) = n.as_u64() {
                return match i64::try_from(u) {
                    Ok(i) => KluczWartosc::Int(i),
                    Err(_) => KluczWartosc::Real((u as f64).to_bits()),
                };
            }
            match n.as_f64() {
                Some(f) => klucz_f64(f),
                None => KluczWartosc::Text(n.to_string()),
            }
        }
        Value::String(s) => KluczWartosc::Text(s.clone()),
        inne => KluczWartosc::Text(tekst_pythona(inne)),
    }
}

fn klucz_f64(f: f64) -> KluczWartosc {
    if f.is_nan() {
        return KluczWartosc::Real(f.to_bits());
    }
    if f == 0.0 {
        return KluczWartosc::Int(0);
    }
    if f.is_finite() && f.fract() == 0.0 && (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&f) {
        return KluczWartosc::Int(f as i64);
    }
    KluczWartosc::Real(f.to_bits())
}

fn klucz_tozsamosci(r: &Map<String, Value>) -> KluczTozsamosci {
    let pole = |nazwa: &str| r.get(nazwa).map_or(KluczWartosc::Null, klucz_wartosci);
    KluczTozsamosci([
        pole("role"),
        pole("content"),
        pole("timestamp"),
        pole("tool_call_id"),
        pole("tool_calls"),
        pole("tool_name"),
    ])
}

fn wartosc_i64(v: &Value) -> i64 {
    match v {
        Value::Bool(b) => i64::from(*b),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .unwrap_or(0),
        Value::String(s) => parsuj::<i64>(s).unwrap_or(0),
        _ => 0,
    }
}

fn aktywnosc_id(r: &Map<String, Value>) -> (i64, i64) {
    let active = r.get("active").map_or(0, wartosc_i64);
    let id = r.get("id").map_or(0, wartosc_i64);
    (active, id)
}

pub(crate) fn meta(raw: &Value) -> Option<Map<String, Value>> {
    let mut m = raw.clone();
    for _ in 0..2 {
        if let Value::String(s) = &m {
            let nowe = json_py(s).unwrap_or(Value::Null);
            m = nowe;
        }
    }
    match m {
        Value::Object(mapa) => Some(mapa),
        _ => None,
    }
}

fn meta_z_wiersza(r: &Map<String, Value>) -> Option<Map<String, Value>> {
    r.get("display_metadata").and_then(meta)
}

fn json_py(tekst: &str) -> Option<Value> {
    serde_json::from_str::<Value>(tekst).ok()
}

fn json_z_wartosci(raw: &Value, domyslna: Value) -> Value {
    match raw {
        Value::String(s) => json_py(s).unwrap_or(domyslna),
        _ => domyslna,
    }
}

fn dekoduj_tresc(raw: &Value) -> Value {
    if let Value::String(s) = raw
        && let Some(reszta) = s.strip_prefix(PREFIKS_JSON)
    {
        return json_py(reszta).unwrap_or_else(|| raw.clone());
    }
    raw.clone()
}

/// Tekst kolumny `content`: treści z wielu części Hermes zapisuje jako JSON za `PREFIKS_JSON`.
pub(crate) fn tresc_tekstu(raw: &str) -> String {
    match raw.strip_prefix(PREFIKS_JSON).and_then(json_py) {
        Some(tresc) => tekst_tresci(&tresc),
        None => raw.to_owned(),
    }
}

pub(crate) fn tresc_wiersza(raw: &Value) -> String {
    match raw {
        Value::String(s) => tresc_tekstu(s),
        inne => tekst_tresci(inne),
    }
}

/// Wiadomość użytkownika bez kontekstu tury, który Hermes dopisuje na końcu.
pub(crate) fn bez_kontekstu_tury(tekst: &str) -> &str {
    tekst.split_once(KONTEKST_TURY).map_or(tekst, |(przed, _)| przed)
}

fn tekst_tresci(content: &Value) -> String {
    match content {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut out: Vec<&str> = Vec::new();
            for p in items {
                match p {
                    Value::String(s) => out.push(s.as_str()),
                    Value::Object(mapa) => {
                        let obraz = matches!(
                            mapa.get("type"),
                            Some(Value::String(s))
                                if s == "image_url" || s == "input_image" || s == "image"
                        );
                        if obraz {
                            out.push("[screenshot]");
                        } else if let Some(Value::String(s)) = mapa.get("text") {
                            out.push(s.as_str());
                        }
                    }
                    _ => {}
                }
            }
            out.join("\n")
        }
        inne => tekst_pythona(inne),
    }
}

fn tekst_czesci(content: &Value) -> String {
    match content {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut out: Vec<&str> = Vec::new();
            for p in items {
                match p {
                    Value::String(s) if !s.is_empty() => out.push(s.as_str()),
                    Value::Object(mapa) => {
                        if let Some(Value::String(s)) = mapa.get("text")
                            && !s.is_empty()
                        {
                            out.push(s.as_str());
                        }
                    }
                    _ => {}
                }
            }
            out.join("\n")
        }
        inne => tekst_pythona(inne),
    }
}

fn czy_streszczenie(content: &Value) -> bool {
    let tekst = tekst_czesci(content);
    let mut t = tekst.trim_start_matches(system::py_isspace);
    if let Some((_, po)) = t.split_once(GRANICA_SCALENIA) {
        t = po.trim_start_matches(system::py_isspace);
    }
    PRZEDROSTKI_STRESZCZENIA.iter().any(|poczatek| t.starts_with(poczatek))
}

/// Wiersz ze streszczeniem kompresji: jego treść to `display_content` z projekcji.
fn jest_podsumowaniem(m: &Map<String, Value>) -> bool {
    m.get("_compressed_summary").is_some_and(prawdziwa) || m.get("content").is_some_and(czy_streszczenie)
}

/// Rodzaj wiersza rozmowy; zlecenie panelu (`submission_id` od `run_`) to zwykła wiadomość użytkownika.
pub(crate) fn rodzaj_wiersza(
    uzytkownik: bool,
    display_kind: &Value,
    meta: Option<&Map<String, Value>>,
) -> Option<String> {
    let rodzaj = prawdziwa(display_kind).then(|| tekst_pythona(display_kind))?;
    let zlecenie_panelu = uzytkownik
        && rodzaj == "internal_notification"
        && meta
            .and_then(|m| m.get("submission_id"))
            .is_some_and(|v| prawdziwa(v) && tekst_pythona(v).starts_with("run_"));
    (!zlecenie_panelu).then_some(rodzaj)
}

fn jak_hermes(mut m: Map<String, Value>) -> Map<String, Value> {
    m.remove("display_identity");
    m.remove("display_order");
    if m.remove("_compressed_summary").as_ref().is_some_and(prawdziwa) {
        m.insert("_compressed_summary".to_owned(), Value::Bool(true));
    }
    match m.get("content") {
        Some(Value::String(s)) if !s.starts_with(PREFIKS_JSON) => {}
        tresc => {
            let tresc = dekoduj_tresc(tresc.unwrap_or(&Value::Null));
            m.insert("content".to_owned(), tresc);
        }
    }
    if let Some(raw) = m.get_mut("tool_calls")
        && prawdziwa(raw)
    {
        *raw = json_z_wartosci(raw, Value::Array(Vec::new()));
    }
    if let Some(v) = m.get_mut("display_metadata")
        && !v.is_null()
    {
        *v = meta(v).map_or(Value::Null, Value::Object);
    }
    m
}

fn int_python(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(i);
            }
            if let Some(u) = n.as_u64()
                && let Ok(i) = i64::try_from(u)
            {
                return Ok(i);
            }
            let f = n.as_f64().unwrap_or(0.0);
            if f.is_nan() {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "cannot convert float NaN to integer".to_owned(),
                ));
            }
            if f.is_infinite() {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "cannot convert float infinity to integer".to_owned(),
                ));
            }
            Ok(f.trunc() as i64)
        }
        Value::String(s) => parsuj::<i64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            )
        }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn repr_float_py(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x == f64::INFINITY {
        return "inf".to_owned();
    }
    if x == f64::NEG_INFINITY {
        return "-inf".to_owned();
    }
    repr_float(x)
}

fn float_to_json(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn normalizuj(mut m: Map<String, Value>, sesja_id: &str) -> Result<Value, Blad> {
    let podsumowanie = jest_podsumowaniem(&m);
    let mut tool_calls = m.remove("tool_calls").unwrap_or(Value::Null);
    if let Value::String(s) = &tool_calls {
        let nowe = json_py(s).unwrap_or_else(|| Value::Array(Vec::new()));
        tool_calls = nowe;
    }
    let content = m.remove("content").unwrap_or(Value::Null);
    let mut tresc = if podsumowanie {
        match m.get("display_content") {
            Some(v) => tekst_tresci(v),
            None => String::new(),
        }
    } else {
        match content {
            Value::String(s) => s,
            inna => tekst_tresci(&inna),
        }
    };
    let ts_wejsciowe = m.get("timestamp").cloned().unwrap_or(Value::Null);
    let ts_wartosc = if prawdziwa(&ts_wejsciowe) {
        ts_wejsciowe
    } else {
        Value::from(0i64)
    };
    let ts = float_json(&ts_wartosc)?;
    let rola = match m.get("role") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::String(String::new()),
    };
    let rola_user = matches!(&rola, Value::String(s) if s == "user");
    let rola_assistant = matches!(&rola, Value::String(s) if s == "assistant");
    if rola_user {
        let nowa = bez_kontekstu_tury(&tresc).to_owned();
        tresc = nowa;
    }
    let id_wejsciowe = m.get("id").cloned().unwrap_or(Value::Null);
    let id_wartosc = if prawdziwa(&id_wejsciowe) {
        id_wejsciowe
    } else {
        Value::from(0i64)
    };
    let id = int_python(&id_wartosc)?;
    let ma_tool_calls = prawdziwa(&tool_calls);
    let mysl = if rola_assistant && ma_tool_calls {
        let reasoning = m.get("reasoning").cloned().unwrap_or(Value::Null);
        let wybor = if prawdziwa(&reasoning) {
            reasoning
        } else {
            m.get("reasoning_content").cloned().unwrap_or(Value::Null)
        };
        tekst_tresci(&wybor)
    } else {
        String::new()
    };
    let tool_calls_wyjscie = match tool_calls {
        Value::Array(lista) => Value::Array(lista),
        _ => Value::Array(Vec::new()),
    };
    let display_metadata = m.get("display_metadata").cloned().unwrap_or(Value::Null);
    let meta_map = meta(&display_metadata);
    let rodzaj = rodzaj_wiersza(
        rola_user,
        m.get("display_kind").unwrap_or(&Value::Null),
        meta_map.as_ref(),
    )
    .map_or(Value::Null, Value::String);
    let meta_wyjscie = meta_map.map_or(Value::Null, Value::Object);
    let aktywny = m.get("active").is_none_or(prawdziwa);
    let skompaktowany = m.get("compacted").is_some_and(prawdziwa);
    let klucz_tresc = format!("{}|{}|{tresc}", tekst_pythona(&rola), repr_float_py(ts));
    let klucz_hex = sha256_hex(klucz_tresc.as_bytes());
    let klucz = klucz_hex.get(..16).unwrap_or("").to_owned();
    let tool_call_id = m.get("tool_call_id").cloned().unwrap_or(Value::Null);
    let tool_name = m.get("tool_name").cloned().unwrap_or(Value::Null);
    let mut out = Map::with_capacity(15);
    out.insert("id".to_owned(), Value::from(id));
    out.insert("sesja_id".to_owned(), Value::String(sesja_id.to_owned()));
    out.insert("rola".to_owned(), rola);
    out.insert("tresc".to_owned(), Value::String(tresc));
    out.insert("tool_calls".to_owned(), tool_calls_wyjscie);
    out.insert("mysl".to_owned(), Value::String(mysl));
    out.insert("tool_call_id".to_owned(), tool_call_id);
    out.insert("tool_name".to_owned(), tool_name);
    out.insert("ts".to_owned(), float_to_json(ts));
    out.insert("rodzaj".to_owned(), rodzaj);
    out.insert("meta".to_owned(), meta_wyjscie);
    out.insert("podsumowanie".to_owned(), Value::Bool(podsumowanie));
    out.insert("aktywny".to_owned(), Value::Bool(aktywny));
    out.insert("skompaktowany".to_owned(), Value::Bool(skompaktowany));
    out.insert("klucz".to_owned(), Value::String(klucz));
    Ok(Value::Object(out))
}

/// Ostatni tekst asystenta w turze po wierszu `po_id`, do najbliższej wiadomości użytkownika (dopiski turę niosą
/// dalej). Bez `z_bledem` tura zakończona `failed_turn` nie ma tekstu.
pub(crate) fn tekst_tury(
    conn: &Connection,
    sesje: &[String],
    po_id: i64,
    maks: i64,
    z_bledem: bool,
) -> Result<String, Blad> {
    let miejsca = vec!["?"; sesje.len()].join(", ");
    let sql = format!(
        "SELECT role, content, tool_calls, display_kind, display_metadata FROM messages \
         WHERE session_id IN ({miejsca}) AND id > ? AND role IN ('assistant', 'user') \
         AND (active = 1 OR compacted = 1) ORDER BY id LIMIT ?"
    );
    let mut parametry: Vec<SqlValue> = sesje.iter().map(|s| SqlValue::Text(s.clone())).collect();
    parametry.push(SqlValue::Integer(po_id));
    parametry.push(SqlValue::Integer(maks));
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(parametry))?;
    let mut wynik = String::new();
    while let Some(r) = rows.next()? {
        if meta(&wartosc_z_ref(r.get_ref(4)?)?)
            .and_then(|m| m.get("model_only").map(prawdziwa))
            .unwrap_or(false)
        {
            continue;
        }
        let dk = wartosc_z_ref(r.get_ref(3)?)?;
        let rodzaj = if prawdziwa(&dk) {
            tekst_pythona(&dk)
        } else {
            String::new()
        };
        let tresc = || -> Result<String, Blad> {
            Ok(tresc_wiersza(&match r.get_ref(1)? {
                ValueRef::Text(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
                inna => wartosc_z_ref(inna)?,
            }))
        };
        if wartosc_z_ref(r.get_ref(0)?)?.as_str() == Some("user") {
            if rodzaj != "steer" && !tresc()?.contains(ZNAK_DOPISKU) {
                break;
            }
            continue;
        }
        if rodzaj == "failed_turn" && !z_bledem {
            return Ok(String::new());
        }
        if !matches!(rodzaj.as_str(), "" | "failed_turn") {
            continue;
        }
        let ma_narzedzia = match wartosc_z_ref(r.get_ref(2)?)? {
            Value::String(s) => json_py(&s).is_some_and(|v| prawdziwa(&v)),
            _ => false,
        };
        if ma_narzedzia {
            continue;
        }
        let tresc = tresc()?;
        let tekst = system::py_strip(&tresc);
        if !tekst.is_empty() && tekst != "[SILENT]" {
            wynik = tekst.to_owned();
        }
    }
    Ok(wynik)
}

#[cfg(test)]
mod testy_wersji {
    use super::*;

    #[test]
    fn teksty_agenta_od_ostatniego_wiersza() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE messages(id INTEGER PRIMARY KEY, role TEXT, content TEXT, timestamp REAL);
             INSERT INTO messages VALUES (1, 'assistant', 'stare', 5), (2, 'user', 'pytanie', 20), (3, 'assistant', 'nowe', 20),
                                         (4, 'assistant', '', 21), (5, 'tool', 'wynik', 22), (6, 'assistant', NULL, 23);",
        )
        .unwrap();
        assert_eq!(
            teksty_od(&conn, None, 10.0).unwrap(),
            (6, vec![(20.0, "nowe".to_owned())])
        );
        conn.execute_batch("INSERT INTO messages VALUES (7, 'assistant', 'kolejne', 30);")
            .unwrap();
        assert_eq!(
            teksty_od(&conn, Some(6), 10.0).unwrap(),
            (7, vec![(30.0, "kolejne".to_owned())])
        );
        // baza po naprawie numeruje od nowa
        assert_eq!(teksty_od(&conn, Some(90), 10.0).unwrap().1.len(), 2);
    }

    #[test]
    fn tekst_tury_konczy_sie_na_nastepnej_wiadomosci_a_dopisek_ja_niesie() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            r#"CREATE TABLE messages(id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT, tool_calls TEXT,
                   display_kind TEXT, display_metadata TEXT, active INT, compacted INT);
               INSERT INTO messages VALUES
                   (1, 's', 'user', 'zlecenie', NULL, NULL, NULL, 1, 0),
                   (2, 's', 'assistant', 'szukam', '[{"id": "a"}]', NULL, NULL, 1, 0),
                   (3, 's', 'user', 'dopisek', NULL, 'steer', NULL, 1, 0),
                   (4, 's', 'assistant', ' gotowe ', NULL, NULL, NULL, 1, 0),
                   (5, 's', 'assistant', 'dla modelu', NULL, NULL, '{"model_only": 1}', 1, 0),
                   (6, 's', 'assistant', 'przerwane', NULL, 'failed_turn', NULL, 1, 0),
                   (7, 's', 'user', 'następne', NULL, NULL, NULL, 1, 0),
                   (8, 's', 'assistant', 'inna tura', NULL, NULL, NULL, 1, 0);"#,
        )
        .unwrap();
        let sesje = ["s".to_owned()];
        let tekst = |maks, z_bledem| tekst_tury(&conn, &sesje, 1, maks, z_bledem).unwrap();
        assert_eq!(tekst(4, false), "gotowe");
        assert_eq!(tekst(-1, true), "przerwane");
        assert_eq!(tekst(-1, false), "");
    }

    #[test]
    fn tekst_tury_znosi_zle_utf8_w_wierszach() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            r#"CREATE TABLE messages(id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT, tool_calls TEXT,
                   display_kind TEXT, display_metadata TEXT, active INT, compacted INT);
               INSERT INTO messages VALUES
                   (1, 's', 'assistant', CAST(X'ff' AS TEXT), '[{"id": "a"}]', NULL, NULL, 1, 0),
                   (2, 's', 'assistant', CAST(X'676f746f7765ff' AS TEXT), NULL, NULL, NULL, 1, 0);"#,
        )
        .unwrap();
        let sesje = ["s".to_owned()];
        assert_eq!(tekst_tury(&conn, &sesje, 0, -1, false).unwrap(), "gotowe\u{fffd}");
    }

    #[cfg(unix)]
    #[test]
    fn baza_agenta_spoza_profili_jest_odrzucona_takze_gdy_wraca_dowiazaniem() {
        let dom = tempfile::tempdir().unwrap();
        let home = dom.path().canonicalize().unwrap();
        for k in ["profiles/dobry", "obcy"] {
            std::fs::create_dir_all(home.join(k)).unwrap();
        }
        let baza = home.join("profiles/dobry/state.db");
        std::fs::write(&baza, "").unwrap();
        std::os::unix::fs::symlink(&baza, home.join("obcy/state.db")).unwrap();
        std::os::unix::fs::symlink(home.join("obcy"), home.join("profiles/zly")).unwrap();
        assert_eq!(plik_state_db(&home, "dobry"), Some(baza));
        assert_eq!(plik_state_db(&home, "zly"), None);
    }

    /// Odczyt rozmowy, gdy pamięć przyrostu zawodzi (zły `message_uid` w ukrytym wierszu), i gdy inny program trzyma bazę.
    #[test]
    fn rozmowa_czyta_sie_mimo_zlego_wiersza_i_zajetej_bazy() {
        let dom = tempfile::tempdir().unwrap();
        let profil = dom.path().join("profiles/jarvo");
        let flota = dom.path().join("plugins/jarvo-hq/dashboard");
        for k in [&profil, &flota] {
            std::fs::create_dir_all(k).unwrap();
        }
        std::fs::write(flota.join("fleet.json"), r#"{"agents": [{"name": "jarvo"}]}"#).unwrap();
        let zapis = Connection::open(profil.join("state.db")).unwrap();
        zapis
            .execute_batch(concat!(
                include_str!("../../../tests/data/hermes_state_schema.sql"),
                "\nINSERT INTO sessions (id, source, started_at) VALUES ('zajeta', 'api_server', 0);
                 INSERT INTO messages (session_id, role, content, timestamp, active, message_uid) VALUES
                     ('zajeta', 'user', 'pytanie', 1, 1, NULL), ('zajeta', 'user', 'cofnięte', 1, 0, CAST(X'ff' AS TEXT));"
            ))
            .unwrap();
        let sesje = ["zajeta".to_owned()];
        let ile = || linia(dom.path(), "jarvo", &sesje).unwrap()[0].wiersze.len();
        assert_eq!(ile(), 1);
        zapis
            .execute_batch(
                "UPDATE messages SET message_uid = NULL;
                 INSERT INTO messages (session_id, role, content, timestamp) VALUES ('zajeta', 'assistant', 'tak', 2);
                 BEGIN EXCLUSIVE;",
            )
            .unwrap();
        std::thread::scope(|s| {
            let czytelnik = s.spawn(ile);
            std::thread::sleep(Duration::from_millis(300));
            assert!(!czytelnik.is_finished(), "baza nie była zajęta");
            zapis.execute_batch("COMMIT").unwrap();
            assert_eq!(czytelnik.join().unwrap(), 2);
        });
    }

    #[test]
    fn wersja_bazy_widzi_zmiane_wiersza_w_miejscu_i_podmiane_pliku() {
        let katalog = std::env::temp_dir().join(format!("jarvo-panel-wersja-{}", std::process::id()));
        std::fs::create_dir_all(&katalog).unwrap();
        let plik = katalog.join("state.db");
        let zapis = Connection::open(&plik).unwrap();
        zapis
            .execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE m(id INTEGER PRIMARY KEY, active INT); INSERT INTO m VALUES (1, 1);")
            .unwrap();
        let pierwsza = wersja_bazy(&plik).unwrap();
        assert_eq!(wersja_bazy(&plik).unwrap(), pierwsza);
        zapis.execute("UPDATE m SET active = 0 WHERE id = 1", []).unwrap();
        let druga = wersja_bazy(&plik).unwrap();
        assert_ne!(druga, pierwsza);
        assert_eq!(wersja_bazy(&plik).unwrap(), druga);
        #[cfg(unix)]
        {
            let nowy = katalog.join("nowy.db");
            Connection::open(&nowy)
                .unwrap()
                .execute_batch("CREATE TABLE m(id INT);")
                .unwrap();
            std::fs::rename(&nowy, &plik).unwrap();
            assert_ne!(wersja_bazy(&plik).unwrap().0, druga.0);
        }
        WERSJE.lock().unwrap().remove(&plik);
        drop(zapis);
        std::fs::remove_dir_all(&katalog).unwrap();
    }
}

#[cfg(test)]
mod testy_dopisku {
    use super::*;

    #[test]
    fn dopisek_niesie_zlecenie_w_toku_a_rozmowa_go_nie_pokazuje() {
        let wyslany = z_przypomnieniem("p_1", "gdzie jest raport", "bierz wszystkie\ndarmowe konta");
        assert!(wyslany.contains("„bierz wszystkie darmowe konta”"));
        let wiersz = format!("{STEER_OTWARCIE} — od właściciela]\n{wyslany}\n{STEER_ZAMKNIECIE}");
        assert_eq!(tekst_steera(&wiersz), "gdzie jest raport");
        assert!(dopisek_w_steerze(&wiersz, "gdzie jest raport"));
        let dwa = format!("{wyslany}\n\n{}", z_przypomnieniem("p_2", "i jeszcze to", "bierz"));
        assert_eq!(bez_dopisku(&dwa), "gdzie jest raport\n\ni jeszcze to");
        let razem = format!("{wyslany}\n{}", z_przypomnieniem("p_2", "i jeszcze to", "bierz"));
        assert_eq!(bez_dopisku(&razem), "gdzie jest raport\ni jeszcze to");
        let sam = z_przypomnieniem("p_3", "sam dopisek", " ");
        assert!(sam.contains(&znak_dopisku("p_3")) && !sam.contains(&znak_dopisku("p_33")));
        assert_eq!(bez_dopisku(&sam), "sam dopisek");
        // wiersze sprzed numerów
        let dawny = "tak\n\n[Panel: dopisek w trakcie pracy. Odpowiedz właścicielowi krótko.]";
        assert_eq!(bez_dopisku(dawny), "tak");
    }
}

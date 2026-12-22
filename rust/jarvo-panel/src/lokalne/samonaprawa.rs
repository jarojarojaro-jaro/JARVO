//! Samonaprawa lokalnego serwera modeli i przerwanie czytania MLX (`jarvo/lokalny_instalator.py`,
//! `jarvo/nadzorca.py`): obniżenie okna/KV w `<stan>/llama-server.json` (najwyżej raz na 10 min),
//! restart przez systemd, nadzorcę albo proces, aktualizacja `local-ai.json` i profili oraz
//! zatrzymanie MLX czytającego prompt po Stopie tury. Bez Pythona.

use super::*;

#[cfg(unix)]
use hmac::{Hmac, Mac};
#[cfg(unix)]
use sha2::Sha256;

const COOLDOWN_SAMONAPRAWY_S: f64 = 600.0;
const LIMIT_STOPU_SERWERA: f64 = 20.0;
const KROK_PREFILLU_MLX: i64 = 256;
const FLAGI_OKNA: [(&str, usize); 5] = [
    ("-c", 1),
    ("-ctk", 1),
    ("-ctv", 1),
    ("-nkvo", 0),
    ("--override-kv", 1),
];
const FLAGI_OKNA_MLX: [(&str, usize); 4] = [
    ("--kv-bits", 1),
    ("--kv-group-size", 1),
    ("--prefill-step-size", 1),
    ("--prompt-cache-size", 1),
];

struct NaprawaZwalniacz(Arc<Stan>);

impl Drop for NaprawaZwalniacz {
    fn drop(&mut self) {
        let mut trwa = self.0.naprawa_trwa.lock().unwrap_or_else(|e| e.into_inner());
        *trwa = false;
    }
}

pub(super) fn samonapraw_w_tle(stan: &Arc<Stan>, powod: &str) -> bool {
    if !stan.dostepne {
        return false;
    }
    {
        let mut trwa = stan.naprawa_trwa.lock().unwrap_or_else(|e| e.into_inner());
        if *trwa {
            return false;
        }
        *trwa = true;
    }
    let stan2 = stan.clone();
    let powod2 = powod.to_owned();
    let wynik = std::thread::Builder::new()
        .name("jarvo-lokalne-naprawa".to_owned())
        .spawn(move || {
            let _zwalniacz = NaprawaZwalniacz(stan2.clone());
            let _ = samonapraw(&stan2, &powod2);
        });
    if wynik.is_err() {
        let mut trwa = stan.naprawa_trwa.lock().unwrap_or_else(|e| e.into_inner());
        *trwa = false;
        return false;
    }
    true
}

fn samonapraw(stan: &Arc<Stan>, powod: &str) -> Option<Value> {
    if !stan.dostepne {
        return None;
    }
    let u = uklad_instalacji()?;
    let wynik = samonapraw_serwer(&u, powod)?;
    {
        let mut cache = stan.serwery_cache.lock().unwrap_or_else(|e| e.into_inner());
        *cache = None;
        let mut rozmiary = stan.rozmiary_cache.lock().unwrap_or_else(|e| e.into_inner());
        *rozmiary = None;
        let mut plan = stan.plan_cache.lock().unwrap_or_else(|e| e.into_inner());
        *plan = None;
    }
    Some(wynik)
}

pub(super) fn przerwij_czytanie_w_tle(stan: &Arc<Stan>) {
    if !stan.dostepne {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("jarvo-lokalne-przerwij".to_owned())
        .spawn(|| {
            if let Some(u) = uklad_instalacji() {
                let _ = przerwij_czytanie_mlx(&u);
            }
        });
}

fn float_py(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => system::py_strip(s).parse::<f64>().ok(),
        _ => None,
    }
}

fn float_py_or_zero(v: Option<&Value>) -> f64 {
    match v {
        Some(x) if prawdziwa(x) => float_py(x).unwrap_or(0.0),
        _ => 0.0,
    }
}

fn int_py_or(v: Option<&Value>, domyslny: i64) -> i64 {
    match v {
        Some(x) if prawdziwa(x) => int_pythona(x).unwrap_or(domyslny),
        _ => domyslny,
    }
}

fn tekst_lub(v: Option<&Value>, domyslny: &str) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => domyslny.to_owned(),
    }
}

fn udzial_kv(kv: &str) -> f64 {
    TYPY_KV
        .iter()
        .find_map(|(k, u)| (*k == kv).then_some(*u))
        .unwrap_or(1.0)
}

fn ranga_kv(kv: &str) -> i32 {
    match kv {
        "f16" => 2,
        "q8_0" => 1,
        "q4_0" => 0,
        _ => 2,
    }
}

fn bez_flag_okna(argv: &[String]) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        if let Some((_, ile)) = FLAGI_OKNA.iter().find(|(flaga, _)| *flaga == a.as_str()) {
            i += 1 + *ile;
            continue;
        }
        wynik.push(a.clone());
        i += 1;
    }
    wynik
}

fn bez_flag_okna_mlx(argv: &[String]) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        if let Some((_, ile)) = FLAGI_OKNA_MLX.iter().find(|(flaga, _)| *flaga == a.as_str()) {
            i += 1 + *ile;
            continue;
        }
        wynik.push(a.clone());
        i += 1;
    }
    wynik
}

fn ub_z_argv(argv: &[String]) -> i64 {
    for flaga in ["-ub", "--ubatch-size"] {
        if let Some(idx) = argv.iter().position(|a| a == flaga)
            && let Some(wartosc) = argv.get(idx + 1)
            && let Some(v) = parsuj::<i64>(wartosc)
            && v > 0
        {
            return v;
        }
    }
    512
}

fn fa_wlaczone(argv: &[String]) -> bool {
    for flaga in ["-fa", "--flash-attn"] {
        if let Some(idx) = argv.iter().position(|a| a == flaga)
            && let Some(wartosc) = argv.get(idx + 1)
            && matches!(
                system::py_strip(wartosc).to_lowercase().as_str(),
                "off" | "0" | "false" | "no"
            )
        {
            return false;
        }
    }
    true
}

fn okno_z_argv(argv: &[String]) -> i64 {
    match argv.iter().position(|a| a == "-c").and_then(|i| argv.get(i + 1)) {
        Some(v) => parsuj::<i64>(v).unwrap_or(0),
        None => 0,
    }
}

fn kv_z_argv(argv: &[String]) -> String {
    match argv.iter().position(|a| a == "-ctk").and_then(|i| argv.get(i + 1)) {
        Some(v) => system::py_strip(v).to_lowercase(),
        None => "f16".to_owned(),
    }
}

fn kv_z_argv_mlx(argv: &[String]) -> String {
    let bits = argv
        .iter()
        .position(|a| a == "--kv-bits")
        .and_then(|i| argv.get(i + 1))
        .and_then(|v| parsuj::<i64>(v));
    match bits {
        Some(b) if b <= 4 => "q4_0".to_owned(),
        Some(b) if b <= 8 => "q8_0".to_owned(),
        _ => "f16".to_owned(),
    }
}

fn prefill_step_z_argv(argv: &[String], domyslny: i64) -> i64 {
    for (i, a) in argv.iter().enumerate() {
        if a == "--prefill-step-size" && i + 1 < argv.len() {
            return parsuj::<i64>(&argv[i + 1])
                .map(|v| if v > 0 { v } else { domyslny })
                .unwrap_or(domyslny);
        }
        if let Some(wartosc) = a.strip_prefix("--prefill-step-size=") {
            return parsuj::<i64>(wartosc)
                .map(|v| if v > 0 { v } else { domyslny })
                .unwrap_or(domyslny);
        }
    }
    domyslny
}

fn rozmiar_modelu_z_argv(argv: &[String]) -> (Option<PathBuf>, i64) {
    let Some(idx) = argv.iter().position(|a| a == "-m") else {
        return (None, 0);
    };
    let Some(wartosc) = argv.get(idx + 1) else {
        return (None, 0);
    };
    let model = PathBuf::from(wartosc);
    let mut rozmiar: i64 = 0;
    let katalog = jarvo_rdzen::fundament::sciezka::rodzic_pathlib(&model);
    let mut blad_metadanych = false;
    if let Ok(rd) = fs::read_dir(&katalog) {
        for wpis in rd.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa.ends_with(".gguf") && !nazwa.to_lowercase().contains("mmproj") {
                match wpis.metadata() {
                    Ok(meta) => rozmiar += meta.len() as i64,
                    Err(_) => {
                        blad_metadanych = true;
                        break;
                    }
                }
            }
        }
    }
    if blad_metadanych {
        rozmiar = 0;
    } else if rozmiar <= 0 && model.is_file() {
        rozmiar = fs::metadata(&model).map(|m| m.len() as i64).unwrap_or(0);
    }
    (Some(model), rozmiar)
}

fn meta_z_gguf(sciezka: &Path) -> MetaModel {
    let g = metadane_gguf(sciezka);
    if g.is_empty() {
        return MetaModel::default();
    }
    MetaModel {
        architektura: g.architektura.unwrap_or_default(),
        warstwy: g.warstwy,
        wymiar: g.wymiar,
        glowy: g.glowy,
        glowy_kv: g.glowy_kv,
        wymiar_klucza: g.wymiar_klucza,
        wymiar_wartosci: g.wymiar_wartosci,
        okno_treningu: g.okno_treningu,
        ma_wizje: false,
        kwant_bits: 0,
    }
}

fn nastepny_lzejszy_kandydat(argv: &[String], sprzet: Option<Sprzet>) -> Option<OknoKandydat> {
    let sprzet_eff = sprzet.unwrap_or_else(wykryj_sprzet);
    let (model, rozm_z_dysku) = rozmiar_modelu_z_argv(argv);
    let rozmiar = rozm_z_dysku;
    let meta_eff = match &model {
        Some(m) => meta_z_gguf(m),
        None => MetaModel::default(),
    };
    let ub = ub_z_argv(argv);
    let fa = fa_wlaczone(argv);
    let kandydaci = kandydaci_okna(&meta_eff, rozmiar, &sprzet_eff, ub, fa);

    let akt_okno_raw = okno_z_argv(argv);
    let akt_okno = if akt_okno_raw == 0 { KONTEKST_MIN } else { akt_okno_raw };
    let akt_kv = kv_z_argv(argv);
    let akt_nkvo = argv.iter().any(|a| a == "-nkvo");
    let akt_ranga = ranga_kv(&akt_kv);
    let rozm_gib = rozmiar as f64 / (1024.0 * 1024.0 * 1024.0);
    let akt_zapas = if sprzet_eff.gpu_typ == "apple" {
        zapas_obliczen_apple(akt_okno, ub)
    } else {
        0.0
    };
    let akt_pam = (if akt_nkvo {
        0.0
    } else {
        pamiec_kv_gib(&meta_eff, akt_okno, udzial_kv(&akt_kv), rozm_gib)
    }) + akt_zapas;

    let lzejszy = |k: &OknoKandydat| -> bool {
        let k_nkvo = k.flagi.iter().any(|f| f == "-nkvo");
        let k_okno = k.kontekst;
        let k_kv = if k.kv.is_empty() { "f16" } else { k.kv.as_str() };
        if (k_okno, k_kv, k_nkvo) == (akt_okno, akt_kv.as_str(), akt_nkvo) {
            return false;
        }
        if !akt_nkvo && k_nkvo {
            return true;
        }
        if akt_nkvo && !k_nkvo {
            return false;
        }
        let k_zapas = if sprzet_eff.gpu_typ == "apple" {
            zapas_obliczen_apple(k_okno, ub)
        } else {
            0.0
        };
        let k_pam = (if k_nkvo {
            0.0
        } else {
            pamiec_kv_gib(&meta_eff, k_okno, udzial_kv(k_kv), rozm_gib)
        }) + k_zapas;
        if k_pam < akt_pam - 0.01 {
            return true;
        }
        k_okno <= akt_okno && ranga_kv(k_kv) < akt_ranga
    };

    for k in &kandydaci {
        if lzejszy(k) {
            return Some(k.clone());
        }
    }

    let sufit = meta_eff
        .okno_treningu
        .max(KONTEKST_MIN)
        .max(akt_okno)
        .max(KONTEKST_MIN);
    let mut zbior: HashSet<i64> = HashSet::new();
    for o in OKNA {
        let m = o.min(sufit);
        if m <= akt_okno {
            zbior.insert(m);
        }
    }
    let mut okna: Vec<i64> = zbior.into_iter().collect();
    okna.sort_unstable_by(|a, b| b.cmp(a));
    let typy: Vec<(&str, f64)> = if kv_kwant_dozwolony(&meta_eff, fa) {
        TYPY_KV.to_vec()
    } else {
        vec![("f16", 1.0)]
    };
    for okno in okna {
        for (kv, udzial) in &typy {
            let mut flagi: Vec<String> = vec!["-c".to_owned(), okno.to_string()];
            if *kv != "f16" {
                flagi.extend([
                    "-ctk".to_owned(),
                    (*kv).to_owned(),
                    "-ctv".to_owned(),
                    (*kv).to_owned(),
                ]);
            }
            if !meta_eff.architektura.is_empty() && meta_eff.okno_treningu > 0 && meta_eff.okno_treningu < okno {
                flagi.push("--override-kv".to_owned());
                flagi.push(format!("{}.context_length=int:{okno}", meta_eff.architektura));
            }
            let k = OknoKandydat {
                kontekst: okno,
                kv: (*kv).to_owned(),
                pamiec_gib: zaokr(pamiec_kv_gib(&meta_eff, okno, *udzial, rozm_gib), 2),
                zapas_gib: if sprzet_eff.gpu_typ == "apple" {
                    zaokr(zapas_obliczen_apple(okno, ub), 2)
                } else {
                    0.0
                },
                miesci_sie: false,
                flagi,
            };
            if lzejszy(&k) {
                return Some(k);
            }
        }
    }
    None
}

struct Kandydat {
    kontekst: i64,
    kv: String,
    flagi: Vec<String>,
    wartosc: Value,
}

fn kandydat_llama_value(k: &OknoKandydat) -> Value {
    let mut m = Map::new();
    m.insert("kontekst".to_owned(), Value::from(k.kontekst));
    m.insert("kv".to_owned(), Value::String(k.kv.clone()));
    m.insert("pamiec_gib".to_owned(), Value::from(k.pamiec_gib));
    m.insert("zapas_gib".to_owned(), Value::from(k.zapas_gib));
    m.insert("miesci_sie".to_owned(), Value::Bool(k.miesci_sie));
    m.insert(
        "flagi".to_owned(),
        Value::Array(k.flagi.iter().map(|s| Value::String(s.clone())).collect()),
    );
    Value::Object(m)
}

fn kandydat_mlx_value(kontekst: i64, kv: &str, flagi: &[String]) -> Value {
    let mut m = Map::new();
    m.insert("kontekst".to_owned(), Value::from(kontekst));
    m.insert("kv".to_owned(), Value::String(kv.to_owned()));
    m.insert(
        "flagi".to_owned(),
        Value::Array(flagi.iter().map(|s| Value::String(s.clone())).collect()),
    );
    Value::Object(m)
}

fn nastepny_lzejszy_kandydat_mlx(argv: &[String], stan: &Value) -> Option<Kandydat> {
    let akt_kv = kv_z_argv_mlx(argv);
    let akt_okno = int_py_or(stan.get("kontekst"), KONTEKST_MIN).max(KONTEKST_MIN);
    let akt_step = prefill_step_z_argv(argv, KROK_PREFILLU_MLX);

    let zrob = |kontekst: i64, kv: &str, flagi: Vec<String>| -> Kandydat {
        let wartosc = kandydat_mlx_value(kontekst, kv, &flagi);
        Kandydat {
            kontekst,
            kv: kv.to_owned(),
            flagi,
            wartosc,
        }
    };

    if akt_kv == "f16" {
        return Some(zrob(
            akt_okno,
            "q8_0",
            vec![
                "--prompt-cache-size".to_owned(),
                "1".to_owned(),
                "--kv-bits".to_owned(),
                "8".to_owned(),
            ],
        ));
    }
    if akt_kv == "q8_0" {
        return Some(zrob(
            akt_okno,
            "q4_0",
            vec![
                "--prompt-cache-size".to_owned(),
                "1".to_owned(),
                "--kv-bits".to_owned(),
                "4".to_owned(),
            ],
        ));
    }
    if akt_okno > KONTEKST_MIN {
        let nowe_okno = OKNA
            .iter()
            .copied()
            .find(|o| *o < akt_okno)
            .unwrap_or(KONTEKST_MIN);
        return Some(zrob(
            nowe_okno,
            "q4_0",
            vec![
                "--prompt-cache-size".to_owned(),
                "1".to_owned(),
                "--kv-bits".to_owned(),
                "4".to_owned(),
            ],
        ));
    }
    if akt_step > 512 {
        let nowy_step = if akt_step > 1024 { 1024 } else { 512 };
        return Some(zrob(
            akt_okno,
            "q4_0",
            vec![
                "--prompt-cache-size".to_owned(),
                "1".to_owned(),
                "--kv-bits".to_owned(),
                "4".to_owned(),
                "--prefill-step-size".to_owned(),
                nowy_step.to_string(),
            ],
        ));
    }
    None
}

struct Zmiana {
    argv: Vec<String>,
    kontekst: i64,
    kv: String,
    kandydat: Value,
    stan: Value,
}

fn obniz_kandydata_w_stanie(u: &Uklad, powod: &str) -> Option<Zmiana> {
    let d = wczytaj_json(&u.stan.join(PLIK_USLUGI));
    let argv = argv_ze_stanu(&d);
    if argv.is_empty() {
        return None;
    }
    let now = czas_teraz();
    let ost = float_py_or_zero(d.get("ostatnia_samonaprawa_ts"));
    if ost > 0.0 && (now - ost) < COOLDOWN_SAMONAPRAWY_S {
        return None;
    }
    let silnik = tekst_lub(d.get("silnik"), "llama");
    let (kandydat, log_plik, nowe_argv) = if silnik == "mlx" {
        let k = nastepny_lzejszy_kandydat_mlx(&argv, &d)?;
        let log_plik = d
            .get("log_plik")
            .filter(|v| prawdziwa(v))
            .map(|v| PathBuf::from(tekst_pythona(v)))
            .unwrap_or_else(|| sciezka_logu_serwera(u, "mlx"));
        if let Some(kat) = log_plik.parent()
            && !kat.as_os_str().is_empty()
        {
            fs::create_dir_all(kat).ok()?;
        }
        let mut nowe = bez_flag_okna_mlx(&argv);
        nowe.extend(k.flagi.iter().cloned());
        (k, log_plik, nowe)
    } else {
        let k = nastepny_lzejszy_kandydat(&argv, None)?;
        let log_plik = d
            .get("log_plik")
            .filter(|v| prawdziwa(v))
            .map(|v| PathBuf::from(tekst_pythona(v)))
            .unwrap_or_else(|| sciezka_logu_serwera(u, "llama"));
        if let Some(kat) = log_plik.parent()
            && !kat.as_os_str().is_empty()
        {
            fs::create_dir_all(kat).ok()?;
        }
        let mut nowe = bez_flag_okna(&argv);
        nowe.extend(k.flagi.iter().cloned());
        if nowe.iter().any(|a| a == "-ctv")
            && !nowe.iter().any(|a| a == "-fa")
            && !nowe.iter().any(|a| a == "--flash-attn")
        {
            nowe.push("-fa".to_owned());
            nowe.push("on".to_owned());
        }
        if !nowe.iter().any(|a| a == "--metrics") {
            nowe.push("--metrics".to_owned());
        }
        if !nowe.iter().any(|a| a == "-fit") && !nowe.iter().any(|a| a == "--fit") {
            nowe.push("-fit".to_owned());
            nowe.push("off".to_owned());
        }
        if !nowe.iter().any(|a| a == "--log-file") {
            nowe.push("--log-file".to_owned());
            nowe.push(tekst_sciezki(&log_plik));
        }
        (
            Kandydat {
                kontekst: k.kontekst,
                kv: k.kv.clone(),
                flagi: k.flagi.clone(),
                wartosc: kandydat_llama_value(&k),
            },
            log_plik,
            nowe,
        )
    };
    let mut nowy_stan = d.as_object().cloned().unwrap_or_default();
    nowy_stan.insert(
        "argv".to_owned(),
        Value::Array(nowe_argv.iter().map(|s| Value::String(s.clone())).collect()),
    );
    nowy_stan.insert("kontekst".to_owned(), Value::from(kandydat.kontekst));
    nowy_stan.insert("kv".to_owned(), Value::String(kandydat.kv.clone()));
    nowy_stan.insert(
        "kv_rezerwa".to_owned(),
        Value::Bool(silnik == "mlx" && kandydat.kv == "f16"),
    );
    nowy_stan.insert("log_plik".to_owned(), Value::String(tekst_sciezki(&log_plik)));
    nowy_stan.insert("ostatnia_samonaprawa_ts".to_owned(), Value::from(now));
    let powod_kr: String = powod.chars().take(200).collect();
    nowy_stan.insert("ostatnia_samonaprawa_powod".to_owned(), Value::String(powod_kr));
    let nowy_stan_v = Value::Object(nowy_stan);
    zapisz_stan_uslugi(u, &nowy_stan_v).ok()?;

    let klucz_modelu = match d.get("model_api_id").filter(|v| prawdziwa(v)) {
        Some(v) => tekst_pythona(v),
        None => match d.get("model_id").filter(|v| prawdziwa(v)) {
            Some(v) => tekst_pythona(v),
            None => String::new(),
        },
    };
    if !klucz_modelu.is_empty() {
        let ust = wczytaj_json(&u.stan.join(PLIK_LOCAL_AI));
        if ust.get("wlaczony").is_some_and(prawdziwa) {
            let mut lista = Map::new();
            let mut wpis = Map::new();
            wpis.insert("context_length".to_owned(), Value::from(kandydat.kontekst));
            lista.insert(klucz_modelu, Value::Object(wpis));
            let _ = zapisz_local_ai_lista(u, &ust, &lista);
        }
    }
    Some(Zmiana {
        argv: nowe_argv,
        kontekst: kandydat.kontekst,
        kv: kandydat.kv,
        kandydat: kandydat.wartosc,
        stan: nowy_stan_v,
    })
}

fn zapisz_local_ai_lista(u: &Uklad, d: &Value, lista: &Map<String, Value>) -> Result<(), ()> {
    let mut d_obj = d.as_object().cloned().unwrap_or_default();
    let model = model_zapasowy(u, &Value::Object(d_obj.clone()), Some(lista));
    if !model.is_empty() {
        d_obj.insert("model".to_owned(), Value::String(model));
    }
    let d_v = Value::Object(d_obj);
    let tresc = format!("{}\n", dumps(&d_v, false, false, Some(2)));
    przenosne::zapisz_atomowo(&u.stan.join(PLIK_LOCAL_AI), tresc.as_bytes(), None, 20).map_err(|_| ())?;
    let mut agenci: Vec<String> = Vec::new();
    if let Ok(rd) = fs::read_dir(u.dane.join("profiles")) {
        for wpis in rd.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa == PROFIL_LEKKI {
                continue;
            }
            if wpis.path().join("config.yaml").symlink_metadata().is_ok() {
                agenci.push(nazwa);
            }
        }
    }
    agenci.sort();
    let w = wpis_local_ai(&d_v, Some(lista), d_v.get("z_kluczem").is_some_and(prawdziwa));
    let mut zmiany = Map::new();
    zmiany.insert(format!("providers.{DOSTAWCA}"), w);
    for (k, v) in zapasowy_klucze(u, &d_v, Some(lista)) {
        zmiany.insert(k, v);
    }
    let mut mapa = Map::new();
    for agent in &agenci {
        mapa.insert(agent.clone(), Value::Object(zmiany.clone()));
    }
    let _ = ustaw_w_profilach(u, &mapa)?;
    let _ = lekki_profil_zapewnij(u, &d_v, lista)?;
    Ok(())
}

fn wynik_samonaprawy(zmiana: &Zmiana, usluga: &str) -> Value {
    let mut m = Map::new();
    m.insert(
        "argv".to_owned(),
        Value::Array(zmiana.argv.iter().map(|s| Value::String(s.clone())).collect()),
    );
    m.insert("kontekst".to_owned(), Value::from(zmiana.kontekst));
    m.insert("kv".to_owned(), Value::String(zmiana.kv.clone()));
    m.insert("kandydat".to_owned(), zmiana.kandydat.clone());
    m.insert("stan".to_owned(), zmiana.stan.clone());
    m.insert("usluga".to_owned(), Value::String(usluga.to_owned()));
    Value::Object(m)
}

fn samonapraw_serwer(u: &Uklad, powod: &str) -> Option<Value> {
    let zmiana = obniz_kandydata_w_stanie(u, powod)?;
    let stan = zmiana.stan.clone();
    let argv = zmiana.argv.clone();
    let silnik = tekst_lub(stan.get("silnik"), "llama");
    let binarka = PathBuf::from(
        stan.get("binarka")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_else(|| argv.first().cloned().unwrap_or_default()),
    );
    let katalog = match stan.get("katalog").filter(|v| prawdziwa(v)) {
        Some(v) => PathBuf::from(tekst_pythona(v)),
        None => jarvo_rdzen::fundament::sciezka::rodzic_pathlib(&binarka),
    };
    let nazwa = stan
        .get("nazwa")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .or_else(|| stan.get("model_id").filter(|v| prawdziwa(v)).map(tekst_pythona))
        .unwrap_or_else(|| "model lokalny".to_owned());
    if silnik != "mlx"
        && stan.get("nadzor").and_then(Value::as_str) == Some("systemd")
        && system::SYS_PLATFORM == "linux"
        && system::ktory(OsStr::new("systemctl"), None).is_some()
    {
        match uruchom_systemd(u, &argv, &katalog, &nazwa) {
            Ok((true, _)) => return Some(wynik_samonaprawy(&zmiana, "systemd")),
            Ok((false, _)) => {},
            Err(()) => return None,
        }
    }
    if nadzorca_pilnuje_llamy(u) && nadzorca_restart_llama(u).is_ok() {
        return Some(wynik_samonaprawy(&zmiana, "nadzorca"));
    }
    let _ = zatrzymaj_poprzedni_serwer(u)
        .and_then(|_| {
            let mut nowy_stan = stan.as_object().cloned().unwrap_or_default();
            nowy_stan.insert("wlaczony".to_owned(), Value::Bool(true));
            zapisz_stan_uslugi(u, &Value::Object(nowy_stan))
        })
        .and_then(|_| {
            let log_p = stan
                .get("log_plik")
                .filter(|v| prawdziwa(v))
                .map(|v| PathBuf::from(tekst_pythona(v)));
            uruchom_proces_w_tle(u, &argv, &katalog, &silnik, log_p.as_deref())
        });
    Some(wynik_samonaprawy(&zmiana, "proces"))
}

fn shlex_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_owned();
    }
    let bezpieczne = s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "%+,-./:=@_".contains(c));
    if bezpieczne {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

fn tresc_jednostki_systemd(argv: &[String], katalog: &Path, nazwa_modelu: &str) -> String {
    let cmd = argv
        .iter()
        .map(|a| shlex_quote(a))
        .collect::<Vec<_>>()
        .join(" ");
    let opis = if nazwa_modelu.is_empty() {
        "Jarvo llama-server".to_owned()
    } else {
        format!("Jarvo llama-server ({nazwa_modelu})")
    };
    let katalog_s = tekst_sciezki(katalog);
    format!(
        "[Unit]\nDescription={opis}\nAfter=network.target\n\n[Service]\nType=simple\nWorkingDirectory={katalog_s}\nEnvironment=LD_LIBRARY_PATH={katalog_s}\nExecStart={cmd}\nRestart=on-failure\nRestartSec=5\nTimeoutStopSec=30\n\n[Install]\nWantedBy=default.target\n"
    )
}

fn resolve_py(p: &Path) -> PathBuf {
    let rozwinieta = system::rozwin_dom_os(p.as_os_str());
    system::realpath(&rozwinieta).unwrap_or_else(|_| system::pathlib(&rozwinieta))
}

fn nazwa_jednostki_systemd(u: &Uklad) -> String {
    let proces = Proces;
    let bez = jarvo_rdzen::otoczenie::Bez {
        otoczenie: &proces,
        nazwa: "JARVO_ROOT",
    };
    let domyslny = sciezki::korzen(&bez).unwrap_or_default();
    let ten_sam = match (
        system::realpath(u.root.as_os_str()),
        system::realpath(domyslny.as_os_str()),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => tekst_sciezki(&u.root) == tekst_sciezki(&domyslny),
    };
    if ten_sam {
        return "jarvo-llama.service".to_owned();
    }
    let root = resolve_py(&u.root);
    let skrot: String = jarvo_rdzen::fundament::skrot::sha256_hex(tekst_sciezki(&root).as_bytes())
        .chars()
        .take(8)
        .collect();
    format!("jarvo-llama-{skrot}.service")
}

fn zmiany_hosta_zapisz_plik(u: &Uklad, sciezka: &Path, tresc: &str) -> Result<bool, ()> {
    let dane = tresc.as_bytes();
    let sha = jarvo_rdzen::fundament::skrot::sha256_hex(dane);
    zmiany_hosta_dopisz_plik(u, sciezka, &sha)?;
    if sciezka.is_file() {
        let stare = fs::read(sciezka).map_err(|_| ())?;
        if stare.as_slice() == dane {
            return Ok(false);
        }
    }
    przenosne::zapisz_atomowo(sciezka, dane, Some(0o644), 20).map_err(|_| ())?;
    Ok(true)
}

fn zmiany_hosta_dopisz_plik(u: &Uklad, sciezka: &Path, sha: &str) -> Result<(), ()> {
    let plik = u.stan.join("zmiany-hosta.jsonl");
    let zamek = u.stan.join("zmiany-hosta.jsonl.zamek");
    let _blokada = przenosne::Zamek::new(&zamek, true)
        .zajmij(&mut || -> std::io::Result<()> { Ok(()) })
        .map_err(|_| ())?;
    let bajty = match fs::read(&plik) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return Err(()),
    };
    let tekst_raw = String::from_utf8_lossy(&bajty);
    let tekst = tekst_raw.strip_prefix('\u{feff}').unwrap_or(tekst_raw.as_ref());
    let mut lista: Vec<Value> = Vec::new();
    for linia in tekst.split('\n') {
        if system::py_strip(linia).is_empty() {
            continue;
        }
        if let Ok(w) = serde_json::from_str::<Value>(linia)
            && w.get("rodzaj").and_then(Value::as_str).is_some()
            && w.get("szczegoly").is_some_and(|v| v.is_object())
        {
            lista.push(w);
        }
    }
    let mut szczegoly = Map::new();
    szczegoly.insert("sciezka".to_owned(), Value::String(tekst_sciezki(sciezka)));
    szczegoly.insert("sha256".to_owned(), Value::String(sha.to_owned()));
    let szczegoly_v = Value::Object(szczegoly);
    for w in &lista {
        if w.get("rodzaj").and_then(Value::as_str) == Some("plik")
            && w.get("szczegoly") == Some(&szczegoly_v)
        {
            return Ok(());
        }
    }
    let czas = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let mut wpis = Map::new();
    wpis.insert("czas".to_owned(), Value::String(czas));
    wpis.insert("rodzaj".to_owned(), Value::String("plik".to_owned()));
    wpis.insert("szczegoly".to_owned(), szczegoly_v);
    lista.push(Value::Object(wpis));
    let mut tresc = String::new();
    for w in &lista {
        tresc.push_str(&dumps(w, false, false, None));
        tresc.push('\n');
    }
    przenosne::zapisz_atomowo(&plik, tresc.as_bytes(), None, 20).map_err(|_| ())?;
    Ok(())
}

fn uruchom_systemd(
    u: &Uklad,
    argv: &[String],
    katalog: &Path,
    nazwa_modelu: &str,
) -> Result<(bool, String), ()> {
    if system::SYS_PLATFORM != "linux" || system::ktory(OsStr::new("systemctl"), None).is_none() {
        return Ok((false, "brak systemctl".to_owned()));
    }
    let baza = match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(x) => PathBuf::from(x),
        None => system::dom().map_err(|_| ())?.join(".config"),
    };
    let katalog_u = baza.join("systemd").join("user");
    fs::create_dir_all(&katalog_u).map_err(|_| ())?;
    let nazwa = nazwa_jednostki_systemd(u);
    let plik = katalog_u.join(&nazwa);
    let tresc = tresc_jednostki_systemd(argv, katalog, nazwa_modelu);
    zmiany_hosta_zapisz_plik(u, &plik, &tresc)?;
    let (kod1, _) = wykonaj_cicho(&["systemctl", "--user", "daemon-reload"], 10.0);
    if kod1 != 0 {
        return Ok((false, "brak user busa systemd".to_owned()));
    }
    let (kod2, wyj2) = wykonaj_cicho(&["systemctl", "--user", "enable", "--now", nazwa.as_str()], 15.0);
    if kod2 != 0 {
        return Ok((
            false,
            if wyj2.is_empty() {
                "systemctl enable --now nie powiodło się".to_owned()
            } else {
                wyj2
            },
        ));
    }
    let (kod3, _) = wykonaj_cicho(&["systemctl", "--user", "restart", nazwa.as_str()], 15.0);
    Ok((kod3 == 0, format!("systemd --user ({nazwa})")))
}

fn uruchom_proces_w_tle(
    u: &Uklad,
    argv: &[String],
    katalog: &Path,
    silnik: &str,
    log_plik: Option<&Path>,
) -> Result<(), ()> {
    let logi = u.stan.join("logs");
    fs::create_dir_all(&logi).map_err(|_| ())?;
    let cel_logu: PathBuf = if let Some(p) = log_plik {
        let p = system::pathlib(p.as_os_str());
        if let Some(kat) = p.parent().filter(|x| !x.as_os_str().is_empty()) {
            fs::create_dir_all(kat).map_err(|_| ())?;
        }
        p
    } else if silnik == "mlx" {
        sciezka_logu_serwera(u, "mlx")
    } else {
        logi.join(if argv.iter().any(|a| a == "--log-file") {
            "llama-server.err.log"
        } else {
            "llama-server.log"
        })
    };
    let plik_logu = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&cel_logu)
        .map_err(|_| ())?;
    let plik_bledow = plik_logu.try_clone().map_err(|_| ())?;
    let pierwszy = argv.first().ok_or(())?;
    let mut cmd = Command::new(pierwszy);
    cmd.args(&argv[1..]);
    cmd.current_dir(katalog);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::from(plik_logu));
    cmd.stderr(Stdio::from(plik_bledow));
    if silnik == "mlx" {
        let hf = u.cache.join("hf");
        let _ = fs::create_dir_all(hf.join("hub"));
        cmd.env("HF_HOME", &hf);
        cmd.env("HF_HUB_OFFLINE", "1");
        cmd.env("PYTHONUNBUFFERED", "1");
    } else if system::SYS_PLATFORM.starts_with("linux") {
        let mut ld = tekst_sciezki(katalog);
        if let Ok(stare) = std::env::var("LD_LIBRARY_PATH")
            && !stare.is_empty()
        {
            ld.push(':');
            ld.push_str(&stare);
        }
        cmd.env("LD_LIBRARY_PATH", ld);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(przenosne::flagi_tla());
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: w procesie potomnym przed exec wywołujemy tylko setsid (async-signal-safe).
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let dziecko = cmd.spawn().map_err(|_| ())?;
    drop(dziecko);
    Ok(())
}

#[cfg(unix)]
fn port_wolny(host: &str, port: u16) -> bool {
    use std::ffi::CString;
    let Ok(host_c) = CString::new(host) else {
        return false;
    };
    // SAFETY: gniazdo AF_INET z SO_REUSEADDR jak w Pythonie; struktury lokalne i zamykane po próbie bind.
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return false;
        }
        let jeden: libc::c_int = 1;
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            (&jeden as *const libc::c_int).cast::<libc::c_void>(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
        let mut addr: libc::sockaddr_in = std::mem::zeroed();
        #[cfg(target_os = "macos")]
        {
            addr.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8;
        }
        addr.sin_family = libc::AF_INET as libc::sa_family_t;
        addr.sin_port = port.to_be();
        if libc::inet_pton(
            libc::AF_INET,
            host_c.as_ptr(),
            (&mut addr.sin_addr as *mut libc::in_addr).cast::<libc::c_void>(),
        ) != 1
        {
            libc::close(fd);
            return false;
        }
        let ok = libc::bind(
            fd,
            (&addr as *const libc::sockaddr_in).cast::<libc::sockaddr>(),
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        ) == 0;
        libc::close(fd);
        ok
    }
}

#[cfg(not(unix))]
fn port_wolny(host: &str, port: u16) -> bool {
    std::net::TcpListener::bind((host, port)).is_ok()
}

fn procesy_na_porcie(port: u16) -> Vec<(i64, String)> {
    let pary: Vec<(String, String)> = if przenosne::WINDOWS {
        let skrypt = format!(
            "Get-NetTCPConnection -LocalPort {port} -State Listen -ErrorAction SilentlyContinue | ForEach-Object {{ $p = Get-Process -Id $_.OwningProcess -ErrorAction SilentlyContinue; if ($p) {{ \"$($p.Id) $($p.ProcessName)\" }} }}"
        );
        let (_, wyj) = wykonaj_cicho(&["powershell", "-NoProfile", "-Command", skrypt.as_str()], 15.0);
        let mut out = Vec::new();
        for linia in ftekst::linie(&wyj) {
            let linia = system::py_strip(linia);
            if linia.is_empty() {
                continue;
            }
            if let Some((pid, nazwa)) = linia.split_once(|c: char| c.is_whitespace()) {
                out.push((pid.to_owned(), system::py_strip(nazwa).to_owned()));
            }
        }
        out
    } else {
        let port_s = port.to_string();
        let filtr = format!("-iTCP:{port_s}");
        let (_, wyj) = wykonaj_cicho(&["lsof", "-nP", filtr.as_str(), "-sTCP:LISTEN", "-Fpc"], 10.0);
        let mut out: Vec<(String, String)> = Vec::new();
        let mut pid = String::new();
        for linia in ftekst::linie(&wyj) {
            if let Some(p) = linia.strip_prefix('p') {
                pid = p.to_owned();
            } else if let Some(c) = linia.strip_prefix('c')
                && !pid.is_empty()
            {
                out.push((pid.clone(), c.to_owned()));
            }
        }
        if out.is_empty() && system::SYS_PLATFORM == "linux" {
            let arg = format!("sport = :{port}");
            let (_, wyj2) = wykonaj_cicho(&["ss", "-ltnpH", arg.as_str()], 10.0);
            static RE_SS: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r#"users:\(\("([^"]+)",pid=(\d+)"#).unwrap());
            for cap in RE_SS.captures_iter(&wyj2) {
                let nazwa = cap.get(1).map(|m| m.as_str().to_owned()).unwrap_or_default();
                let pid = cap.get(2).map(|m| m.as_str().to_owned()).unwrap_or_default();
                out.push((pid, nazwa));
            }
        }
        out
    };
    let mut wynik: Vec<(i64, String)> = pary
        .into_iter()
        .filter_map(|(p, n)| {
            if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
                Some((p.parse::<i64>().ok()?, system::py_strip(&n).to_owned()))
            } else {
                None
            }
        })
        .collect();
    wynik.sort();
    wynik.dedup();
    wynik
}

fn zabij_pid(pid: i64, sigkill: bool) {
    #[cfg(unix)]
    {
        let Ok(p) = libc::pid_t::try_from(pid) else {
            return;
        };
        let sygnal = if sigkill { libc::SIGKILL } else { libc::SIGTERM };
        // SAFETY: kill wysyła sygnał do procesu o podanym PID; błąd ignorujemy jak Python.
        unsafe {
            libc::kill(p, sygnal);
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
        let Ok(pid_u32) = u32::try_from(pid) else {
            return;
        };
        // SAFETY: wywołanie API Windows z poprawnymi parametrami.
        let uchwyt = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid_u32) };
        if !uchwyt.is_null() {
            // SAFETY: uchwyt otwarty powyżej.
            unsafe {
                TerminateProcess(uchwyt, if sigkill { 9 } else { 15 });
                CloseHandle(uchwyt);
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (pid, sigkill);
    }
}

fn zatrzymaj_poprzedni_serwer(u: &Uklad) -> Result<(), ()> {
    let stan = wczytaj_json(&u.stan.join(PLIK_USLUGI));
    let silnik_pop = tekst_lub(stan.get("silnik"), "llama");
    if stan.get("wlaczony").is_some_and(prawdziwa) {
        let mut nowy = stan.as_object().cloned().unwrap_or_default();
        nowy.insert("wlaczony".to_owned(), Value::Bool(false));
        zapisz_stan_uslugi(u, &Value::Object(nowy))?;
    }
    if system::SYS_PLATFORM == "linux" && system::ktory(OsStr::new("systemctl"), None).is_some() {
        let nazwa = nazwa_jednostki_systemd(u);
        let _ = wykonaj_cicho(
            &["systemctl", "--user", "stop", nazwa.as_str()],
            LIMIT_STOPU_SERWERA + 5.0,
        );
    }
    let port_raw = match stan.get("port") {
        Some(v) if prawdziwa(v) => int_pythona(v).unwrap_or(PORT as i64),
        _ => PORT as i64,
    };
    let Ok(port_cel) = u16::try_from(port_raw) else {
        return Err(());
    };
    let start = Instant::now();
    while !port_wolny("127.0.0.1", port_cel) {
        let minelo = start.elapsed().as_secs_f64();
        if minelo >= 2.0 {
            let procesy = procesy_na_porcie(port_cel);
            let dozwolone = |n: &str| -> bool {
                let n = n.to_lowercase();
                if silnik_pop == "mlx" {
                    n.contains("python") || n.contains("mlx") || n.contains("llama")
                } else {
                    n.contains("llama")
                }
            };
            if procesy.iter().any(|(_, n)| !dozwolone(n)) {
                return Err(());
            }
            for (pid, _) in &procesy {
                let sigkill = !przenosne::WINDOWS && minelo >= LIMIT_STOPU_SERWERA / 2.0;
                zabij_pid(*pid, sigkill);
            }
        }
        if minelo >= LIMIT_STOPU_SERWERA {
            return Err(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}

fn mtime_bezpiecznie(p: &Path) -> f64 {
    match fs::metadata(p).and_then(|m| m.modified()) {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -e.duration().as_secs_f64(),
        },
        Err(_) => -1.0,
    }
}

fn aktywny_log_mlx(u: &Uklad, stan: &Value) -> Option<PathBuf> {
    let mut kandydaci: Vec<PathBuf> = vec![u.logi.join("llama.log")];
    if let Some(v) = stan.get("log_plik").filter(|v| prawdziwa(v)) {
        let p = PathBuf::from(tekst_pythona(v));
        if !kandydaci.contains(&p) {
            kandydaci.push(p);
        }
    }
    let istniejace: Vec<PathBuf> = kandydaci.into_iter().filter(|p| p.is_file()).collect();
    if istniejace.is_empty() {
        return None;
    }
    if istniejace.len() == 1 {
        return istniejace.first().cloned();
    }
    let mut najlepszy = istniejace[0].clone();
    let mut najlepszy_czas = mtime_bezpiecznie(&najlepszy);
    for p in &istniejace[1..] {
        let czas = mtime_bezpiecznie(p);
        if czas > najlepszy_czas {
            najlepszy = p.clone();
            najlepszy_czas = czas;
        }
    }
    Some(najlepszy)
}

fn mlx_czyta(log_plik: &Path) -> bool {
    let Ok(mut plik) = fs::File::open(log_plik) else {
        return false;
    };
    let Ok(meta) = plik.metadata() else {
        return false;
    };
    let rozmiar = meta.len();
    let start = rozmiar.saturating_sub(65536);
    if plik.seek(SeekFrom::Start(start)).is_err() {
        return false;
    }
    let mut ogon = Vec::new();
    if plik.read_to_end(&mut ogon).is_err() {
        return false;
    }
    static RE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
        regex::bytes::Regex::new(
            r"(?-u)Prompt processing progress:\s*(\d+)\s*/\s*(\d+)|Starting httpd",
        )
        .unwrap()
    });
    let mut ostatni: Option<(Option<u64>, Option<u64>)> = None;
    for cap in RE.captures_iter(&ogon) {
        let a = cap
            .get(1)
            .and_then(|m| std::str::from_utf8(m.as_bytes()).ok())
            .and_then(|s| s.parse::<u64>().ok());
        let b = cap
            .get(2)
            .and_then(|m| std::str::from_utf8(m.as_bytes()).ok())
            .and_then(|s| s.parse::<u64>().ok());
        ostatni = Some((a, b));
    }
    matches!(ostatni, Some((Some(a), Some(b))) if a < b)
}

fn przerwij_czytanie_mlx(u: &Uklad) -> Result<bool, String> {
    let stan = wczytaj_json(&u.stan.join(PLIK_USLUGI));
    if tekst_lub(stan.get("silnik"), "") != "mlx" {
        return Ok(false);
    }
    let Some(log_plik) = aktywny_log_mlx(u, &stan) else {
        return Ok(false);
    };
    if !mlx_czyta(&log_plik) {
        return Ok(false);
    }
    if !nadzorca_pilnuje_llamy(u) {
        return Ok(false);
    }
    nadzorca_restart_llama(u)?;
    Ok(true)
}

fn pid_z_value(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .filter(|p| *p > 0),
        Some(Value::Bool(b)) => Some(i64::from(*b)).filter(|p| *p > 0),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn odcisk_pid(pid: i64) -> Option<String> {
    let bajty = fs::read(format!("/proc/{pid}/stat")).ok()?;
    let tekst = String::from_utf8_lossy(&bajty);
    let reszta = tekst.rsplit_once(')').map(|(_, r)| r).unwrap_or(&tekst);
    let pola: Vec<&str> = reszta.split_whitespace().collect();
    if pola.len() > 19 && pola[0] != "Z" && pola[0] != "X" {
        Some(pola[19].to_owned())
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
#[repr(C)]
struct InfoBsd {
    pbi_flags: u32,
    pbi_status: u32,
    pbi_xstatus: u32,
    pbi_pid: u32,
    pbi_ppid: u32,
    pbi_uid: u32,
    pbi_gid: u32,
    pbi_ruid: u32,
    pbi_rgid: u32,
    pbi_svuid: u32,
    pbi_svgid: u32,
    rfu_1: u32,
    pbi_comm: [u8; 16],
    pbi_name: [u8; 32],
    pbi_nfiles: u32,
    pbi_pgid: u32,
    pbi_pjobc: u32,
    e_tdev: u32,
    e_tpgid: u32,
    pbi_nice: i32,
    pbi_start_tvsec: u64,
    pbi_start_tvusec: u64,
}

#[cfg(target_os = "macos")]
#[link(name = "System")]
unsafe extern "C" {
    fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buffer: *mut std::ffi::c_void, buffersize: i32) -> i32;
}

#[cfg(target_os = "macos")]
fn odcisk_pid(pid: i64) -> Option<String> {
    let Ok(pid_i32) = i32::try_from(pid) else {
        return None;
    };
    // SAFETY: struct proc_bsdinfo to ciąg liczb i tablic bajtów; zera są poprawną wartością przed wypełnieniem.
    let mut info: InfoBsd = unsafe { std::mem::zeroed() };
    let rozmiar = std::mem::size_of::<InfoBsd>() as i32;
    // SAFETY: proc_pidinfo wypełnia bufor o podanym rozmiarze; wskaźnik wskazuje lokalną strukturę.
    let n = unsafe {
        proc_pidinfo(
            pid_i32,
            3,
            0,
            &mut info as *mut InfoBsd as *mut std::ffi::c_void,
            rozmiar,
        )
    };
    if n != rozmiar || info.pbi_pid as i64 != pid || info.pbi_status == 5 {
        return None;
    }
    Some(format!("bsd:{}.{:06}", info.pbi_start_tvsec, info.pbi_start_tvusec))
}

#[cfg(windows)]
fn odcisk_pid(pid: i64) -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let Ok(pid_u32) = u32::try_from(pid) else {
        return None;
    };
    // SAFETY: wywołanie API Windows z poprawnymi parametrami.
    let uchwyt: HANDLE = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid_u32) };
    if uchwyt.is_null() {
        return None;
    }
    let mut kod: u32 = 0;
    let mut czas: FILETIME = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut pusty1: FILETIME = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut pusty2: FILETIME = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut pusty3: FILETIME = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    // SAFETY: uchwyt otwarty powyżej, wskaźniki na lokalne struktury.
    let ok = unsafe {
        GetExitCodeProcess(uchwyt, &mut kod) != 0
            && kod == 259
            && GetProcessTimes(uchwyt, &mut czas, &mut pusty1, &mut pusty2, &mut pusty3) != 0
    };
    // SAFETY: uchwyt otwarty powyżej.
    unsafe { CloseHandle(uchwyt) };
    if !ok {
        return None;
    }
    let wartosc = (u64::from(czas.dwHighDateTime) << 32) | u64::from(czas.dwLowDateTime);
    Some(wartosc.to_string())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn odcisk_pid(_pid: i64) -> Option<String> {
    None
}

fn nadzorca_stan_z_pliku(u: &Uklad) -> Value {
    let dane = wczytaj_json(&u.stan.join("nadzorca.json"));
    let Some(obj) = dane.as_object() else {
        return Value::Object(Map::new());
    };
    if obj.is_empty() {
        return Value::Object(Map::new());
    }
    let n = obj
        .get("nadzorca")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let odcisk = n.get("odcisk");
    let dziala = n.get("stan").and_then(Value::as_str) != Some("zatrzymany")
        && odcisk.is_some_and(prawdziwa)
        && match (pid_z_value(n.get("pid")).and_then(odcisk_pid), odcisk) {
            (Some(o), Some(Value::String(z))) => o.as_str() == z.as_str(),
            _ => false,
        };
    let mut wynik = obj.clone();
    wynik.insert("dziala".to_owned(), Value::Bool(dziala));
    let zatrzymanie = if u.stan.join("zatrzymany.json").is_file() {
        let z = wczytaj_json(&u.stan.join("zatrzymany.json"));
        if prawdziwa(&z) {
            z
        } else {
            let mut m = Map::new();
            m.insert("kiedy".to_owned(), Value::Null);
            Value::Object(m)
        }
    } else {
        Value::Null
    };
    wynik.insert("zatrzymanie".to_owned(), zatrzymanie);
    Value::Object(wynik)
}

fn nadzorca_pilnuje_llamy(u: &Uklad) -> bool {
    let stan = nadzorca_stan_z_pliku(u);
    let dziala = stan.get("dziala").is_some_and(prawdziwa);
    let ma = match stan.get("uslugi") {
        Some(Value::Object(m)) => m.contains_key("llama"),
        Some(Value::Array(a)) => a.iter().any(|v| v.as_str() == Some("llama")),
        Some(Value::String(s)) => s.contains("llama"),
        _ => false,
    };
    dziala && ma
}

fn katalog_tymczasowy() -> PathBuf {
    for nazwa in ["TMPDIR", "TEMP", "TMP"] {
        if let Some(v) = std::env::var_os(nazwa)
            && !v.is_empty()
        {
            return PathBuf::from(v);
        }
    }
    #[cfg(unix)]
    {
        for p in ["/tmp", "/var/tmp", "/usr/tmp"] {
            if Path::new(p).is_dir() {
                return PathBuf::from(p);
            }
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/tmp"))
    }
    #[cfg(not(unix))]
    {
        std::env::temp_dir()
    }
}

#[cfg(unix)]
fn adres_kanalu(u: &Uklad) -> (String, bool) {
    let skrot = {
        let root = resolve_py(&u.root);
        let norm = system::normcase(root.as_os_str());
        jarvo_rdzen::fundament::skrot::sha256_hex(norm.as_encoded_bytes())
            .chars()
            .take(16)
            .collect::<String>()
    };
    if przenosne::WINDOWS {
        return (format!(r"\\.\pipe\jarvo-nadzorca-{skrot}"), true);
    }
    let p = u.stan.join("nadzorca.sock");
    if p.as_os_str().as_encoded_bytes().len() <= 100 {
        return (tekst_sciezki(&p), false);
    }
    // SAFETY: getuid nie przyjmuje argumentów i nie może zawieść.
    let uid = unsafe { libc::getuid() };
    let mut wybrana = p;
    for baza in [katalog_tymczasowy(), PathBuf::from("/tmp")] {
        wybrana = baza
            .join(format!("jarvo-{uid}-{skrot}"))
            .join("nadzorca.sock");
        if wybrana.as_os_str().as_encoded_bytes().len() <= 100 {
            break;
        }
    }
    (tekst_sciezki(&wybrana), false)
}

#[cfg(unix)]
fn wyslij_bajty(s: &mut impl Write, dane: &[u8]) -> Result<(), String> {
    let n = dane.len();
    if n > 0x7fff_ffff {
        let mut h = Vec::with_capacity(12);
        h.extend_from_slice(&(-1i32).to_be_bytes());
        h.extend_from_slice(&(n as u64).to_be_bytes());
        s.write_all(&h).map_err(|e| e.to_string())?;
    } else {
        s.write_all(&(n as i32).to_be_bytes()).map_err(|e| e.to_string())?;
    }
    s.write_all(dane).map_err(|e| e.to_string())?;
    s.flush().map_err(|e| e.to_string())
}

#[cfg(unix)]
fn odbierz_bajty(s: &mut impl Read, maks: Option<usize>) -> Result<Vec<u8>, String> {
    let mut h = [0u8; 4];
    s.read_exact(&mut h).map_err(|e| e.to_string())?;
    let pierwsze = i32::from_be_bytes(h);
    let rozmiar: u64 = if pierwsze == -1 {
        let mut h8 = [0u8; 8];
        s.read_exact(&mut h8).map_err(|e| e.to_string())?;
        u64::from_be_bytes(h8)
    } else if pierwsze < 0 {
        return Err("ujemny rozmiar wiadomości".to_owned());
    } else {
        pierwsze as u64
    };
    if let Some(max) = maks
        && rozmiar > max as u64
    {
        return Err("za duża wiadomość".to_owned());
    }
    let rozmiar = usize::try_from(rozmiar).map_err(|_| "za duża wiadomość".to_owned())?;
    let mut buf = vec![0u8; rozmiar];
    s.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

#[cfg(unix)]
fn digest_i_mac(wiadomosc: &[u8]) -> Option<(String, &[u8])> {
    if wiadomosc.len() == 20 || wiadomosc.len() == 16 {
        return Some((String::new(), wiadomosc));
    }
    if wiadomosc.first() == Some(&b'{') {
        let pozycja = wiadomosc.iter().skip(1).take(9).position(|&b| b == b'}')?;
        let koniec = pozycja + 1;
        let digest = std::str::from_utf8(&wiadomosc[1..koniec]).ok()?;
        if matches!(digest, "md5" | "sha256" | "sha384" | "sha3_256" | "sha3_384") {
            return Some((digest.to_owned(), &wiadomosc[koniec + 1..]));
        }
    }
    None
}

#[cfg(unix)]
fn rowne(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut roznica = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        roznica |= x ^ y;
    }
    roznica == 0
}

#[cfg(unix)]
fn md5(dane: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
        14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15,
        21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501, 0x698098d8,
        0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340,
        0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87,
        0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c,
        0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039,
        0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92,
        0xffeff47d, 0x85845dd1, 0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut wiadomosc = dane.to_vec();
    let bity = (dane.len() as u64).wrapping_mul(8);
    wiadomosc.push(0x80);
    while wiadomosc.len() % 64 != 56 {
        wiadomosc.push(0);
    }
    wiadomosc.extend_from_slice(&bity.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) =
        (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    for blok in wiadomosc.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, w) in m.iter_mut().enumerate() {
            *w = u32::from_le_bytes([blok[4 * i], blok[4 * i + 1], blok[4 * i + 2], blok[4 * i + 3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for (i, (&k, &s)) in K.iter().zip(S.iter()).enumerate() {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let suma = f
                .wrapping_add(a)
                .wrapping_add(k)
                .wrapping_add(m[g])
                .rotate_left(s);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(suma);
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

#[cfg(unix)]
fn hmac_md5(klucz: &[u8], wiadomosc: &[u8]) -> [u8; 16] {
    let mut k = [0u8; 64];
    if klucz.len() > 64 {
        k[..16].copy_from_slice(&md5(klucz));
    } else {
        k[..klucz.len()].copy_from_slice(klucz);
    }
    let mut wewn = Vec::with_capacity(64 + wiadomosc.len());
    wewn.extend(k.iter().map(|b| b ^ 0x36));
    wewn.extend_from_slice(wiadomosc);
    let wewn_h = md5(&wewn);
    let mut zewn = Vec::with_capacity(64 + 16);
    zewn.extend(k.iter().map(|b| b ^ 0x5c));
    zewn.extend_from_slice(&wewn_h);
    md5(&zewn)
}

#[cfg(unix)]
fn utworz_odpowiedz(klucz: &[u8], wiadomosc: &[u8]) -> Result<Vec<u8>, String> {
    if wiadomosc.len() == 20 {
        return Ok(hmac_md5(klucz, wiadomosc).to_vec());
    }
    let (digest, _) = digest_i_mac(wiadomosc).ok_or_else(|| "zły format wyzwania".to_owned())?;
    if digest == "sha256" {
        let mut mac = Hmac::<Sha256>::new_from_slice(klucz).map_err(|_| "zły klucz".to_owned())?;
        mac.update(wiadomosc);
        let wynik = mac.finalize().into_bytes();
        let mut out = b"{sha256}".to_vec();
        out.extend_from_slice(&wynik[..]);
        return Ok(out);
    }
    if digest == "md5" {
        let mut out = b"{md5}".to_vec();
        out.extend_from_slice(&hmac_md5(klucz, wiadomosc));
        return Ok(out);
    }
    if digest.is_empty() {
        return Ok(hmac_md5(klucz, wiadomosc).to_vec());
    }
    Err(format!("nieobsługiwany skrót wyzwania: {digest}"))
}

#[cfg(unix)]
fn sprawdz_odpowiedz(klucz: &[u8], wiadomosc: &[u8], odpowiedz: &[u8]) -> Result<(), String> {
    if odpowiedz.len() == 16 {
        let oczekiwana = hmac_md5(klucz, wiadomosc);
        return if rowne(odpowiedz, &oczekiwana) {
            Ok(())
        } else {
            Err("zły skrót odpowiedzi".to_owned())
        };
    }
    let (digest, mac_bajty) = digest_i_mac(odpowiedz).ok_or_else(|| "zła odpowiedź wyzwania".to_owned())?;
    if digest == "md5" {
        let oczekiwana = hmac_md5(klucz, wiadomosc);
        return if rowne(mac_bajty, &oczekiwana) {
            Ok(())
        } else {
            Err("zły skrót odpowiedzi".to_owned())
        };
    }
    if digest != "sha256" {
        return Err("nieobsługiwany skrót odpowiedzi".to_owned());
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(klucz).map_err(|_| "zły klucz".to_owned())?;
    mac.update(wiadomosc);
    mac.verify_slice(mac_bajty)
        .map_err(|_| "zły skrót odpowiedzi".to_owned())
}

#[cfg(unix)]
fn nadzorca_restart_llama(u: &Uklad) -> Result<(), String> {
    use std::os::unix::net::UnixStream;

    let klucz = fs::read(u.stan.join("nadzorca.klucz")).map_err(|_| "brak klucza kanału".to_owned())?;
    let (adres, _) = adres_kanalu(u);
    let mut s = UnixStream::connect(&adres).map_err(|e| e.to_string())?;
    let limit = Duration::from_secs_f64(15.0);
    let _ = s.set_read_timeout(Some(limit));
    let _ = s.set_write_timeout(Some(limit));

    let wiadomosc = odbierz_bajty(&mut s, Some(256))?;
    if !wiadomosc.starts_with(&b"#CHALLENGE#"[..]) {
        return Err("zły protokół wyzwania".to_owned());
    }
    let wyzwanie = &wiadomosc[11..];
    if wyzwanie.len() < 20 {
        return Err("za krótkie wyzwanie".to_owned());
    }
    let odpowiedz = utworz_odpowiedz(&klucz, wyzwanie)?;
    wyslij_bajty(&mut s, &odpowiedz)?;
    let powitanie = odbierz_bajty(&mut s, Some(256))?;
    if powitanie.as_slice() != &b"#WELCOME#"[..] {
        return Err("odrzucono klucz".to_owned());
    }

    let mut moje = [0u8; 20];
    getrandom::getrandom(&mut moje).map_err(|e| e.to_string())?;
    let mut pelne = Vec::with_capacity(11 + moje.len());
    pelne.extend_from_slice(b"#CHALLENGE#");
    pelne.extend_from_slice(&moje);
    wyslij_bajty(&mut s, &pelne)?;
    let odp = odbierz_bajty(&mut s, Some(256))?;
    if sprawdz_odpowiedz(&klucz, &moje, &odp).is_err() {
        let _ = wyslij_bajty(&mut s, &b"#FAILURE#"[..]);
        return Err("odrzucono wyzwanie".to_owned());
    }
    wyslij_bajty(&mut s, &b"#WELCOME#"[..])?;

    let mut zadanie = Map::new();
    zadanie.insert("polecenie".to_owned(), Value::String("restart".to_owned()));
    zadanie.insert("nazwa".to_owned(), Value::String("llama".to_owned()));
    let cialo = dumps(&Value::Object(zadanie), true, false, None);
    wyslij_bajty(&mut s, cialo.as_bytes())?;
    let odpowiedz_b = odbierz_bajty(&mut s, Some(1 << 20))?;
    let tekst = String::from_utf8_lossy(&odpowiedz_b);
    let odpowiedz_v: Value = serde_json::from_str(&tekst).map_err(|_| "zła odpowiedź".to_owned())?;
    if odpowiedz_v.get("ok").is_some_and(prawdziwa) {
        return Ok(());
    }
    Err(odpowiedz_v
        .get("blad")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "Nadzorca odrzucił polecenie.".to_owned()))
}

#[cfg(not(unix))]
fn nadzorca_restart_llama(_u: &Uklad) -> Result<(), String> {
    Err("kanał nadzorcy dostępny tylko na POSIX".to_owned())
}

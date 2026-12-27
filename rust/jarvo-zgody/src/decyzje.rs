//! Decyzje zgód: werdykty zapisu, terminal, rozmowa, przypisania, rutyny i hak pre_tool_call.
//! Port `zgody/plugin/__init__.py` (c69cbc2b), wiersze 3170-3217 (oprócz `_blok`), 3577-3758, 3844-4036,
//! 4744-4865 oraz potrzebne stałe.

pub(crate) use crate::powloka::{MAX_POLECENIA, NAZWA};
use jarvo_fundament::wspolne::pierwsze_znaki;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
use jarvo_logika_instalacji::zmiany_hosta::casefold;

use crate::kasowanie::{Kasowanie, kasowania_zapisu, straznik_kasowania};
use crate::powloka::analizuj_terminal;
use crate::sciezki::{
    HERMES_CZEKA, KOD_FLOTY, Miejsca, PLIKI_INSTRUKCJI, Werdykt, ZLECENIE_FLOTY, k_realny, klucz, korzen_danych,
    miejsca, ocen_sciezke, poczatek, pokaz, profil, realna, skladnik, wewnatrz,
};

pub(crate) const OBSLUGIWANE: [&str; 7] = [
    "write_file",
    "patch",
    "terminal",
    "execute_code",
    "browser_exec",
    "process_manage",
    "cronjob_manage",
];
pub(crate) const KOD_PYTHONA: [&str; 2] = ["execute_code", "browser_exec"];
pub(crate) const PROCESY_ODCZYT: [&str; 4] = ["list", "poll", "log", "wait"];
pub(crate) const RUTYNY_ODCZYT: [&str; 1] = ["list"];
pub(crate) const NARZEDZIA_EKRANU: [&str; 3] = ["computer_use", "komputer", "pulpit"];
pub(crate) const TELEFON_POTWIERDZENIA: [&str; 2] = ["mcp__phone__act", "mcp__phone__batch"];
pub(crate) const WERDYKTY_KART: [&str; 4] = [
    "kanban_complete",
    "kanban_request_review",
    "kanban_request_changes",
    "kanban_block",
];
pub(crate) const KARTA_W_TOKU: [&str; 2] = ["running", "review"];
pub(crate) const SCIEZKI_KART: [(&str, &str); 2] = [("kanban_create", "body"), ("kanban_comment", "body")];

pub(crate) const BEZ_ZGODY: &str = " Zgody na to polecenie nie ma gdzie dać, więc nie prosisz o nią właściciela i nie zatrzymujesz zadania, tylko robisz to, co radzi ten komunikat.";
pub(crate) const STALA_ZGODA: &str = " Stała zgoda tu nie działa: o chronione miejsce pytam przy każdym nowym pliku i poleceniu, a „Always” obejmie tylko ten sam plik albo to samo polecenie.";

pub(crate) static PLATNOSC: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(
        r"(?i)(?<![\p{L}\p{N}_])(?:kup(?:uj[eę])?|zap[lł]a[cć]|p[lł]ac[eę]|p[lł]atno[sś][cć]|zam[oó]w(?:ienie)?|zamawiam|blik|przelew|do[lł]aduj|subskrybuj|wykup|buy|purchase|pay|check ?out|place (?:your )?order|subscribe|top ?up|usu[nń] konto|delete (?:my )?account|zamknij konto|close (?:my )?account)(?![\p{L}\p{N}_])",
    )
    .unwrap()
});

pub(crate) static USUN_KONTO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)usu[nń] konto|delete (?:my )?account|zamknij konto|close (?:my )?account").unwrap()
});

static V4A: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\*\*\*[\s\x1c-\x1f]*(?:Update|Add|Delete)[\s\x1c-\x1f]+File:[\s\x1c-\x1f]*(.+?)[\s\x1c-\x1f]*$")
        .unwrap()
});
static V4A_MOVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^\*\*\*[\s\x1c-\x1f]*Move[\s\x1c-\x1f]+File:[\s\x1c-\x1f]*(.+?)[\s\x1c-\x1f]*->[\s\x1c-\x1f]*(.+?)[\s\x1c-\x1f]*$",
    )
    .unwrap()
});
static V4A_MOVE_TO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\*\*\*[\s\x1c-\x1f]*Move[\s\x1c-\x1f]+to:[\s\x1c-\x1f]*(.+?)[\s\x1c-\x1f]*$").unwrap()
});

static PRZYPISANIE_DECYZJI: LazyLock<FancyRegex> = LazyLock::new(|| {
    let kto = r"(?:w[łl]a[śs]ciciel[\p{L}\p{N}_]*|u[żz]ytkownik[\p{L}\p{N}_]*)";
    let wzor = concat!(
        r"(?i)(?<![W])(?:decyzj[W]*|zgod[W]*|polece[W]*|wyb[oó]r[W]*)[S]+{kto}",
        r"|(?<![W]){kto}[S]+(?:(?!nie(?![W]))[W]+[S]+){0,2}?",
        r"(?:(?:zdecydowa|postanowi|zgodzi|zatwierdzi|wybra|kaza|poleci|zleci|potwierdzi|pozwoli)[W]*|da[W]*[S]+zgod[W]*)",
        r"|(?<![W])owner(?:'s)?[S]+(?:decided|decision|approved|chose|confirmed)",
        r"|\|[S]*{kto}[S]*(?=[|(])"
    ).replace("[W]", r"[\p{L}\p{N}_]").replace("[S]", r"[\s\x1c-\x1f]").replace("{kto}", kto);
    FancyRegex::new(&wzor).unwrap()
});

static PROSBA_O_DECYZJE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(
        r"(?i)(?:(?<![\p{L}\p{N}_])(?:nie|bez|czy|do|na|o|jeśli|jeżeli|gdy|aż|until|without|no|needs?|awaiting)[\s\x1c-\x1f]+|(?<![\p{L}\p{N}_])(?:brak[\p{L}\p{N}_]*|wymag[\p{L}\p{N}_]*|potrzeb[\p{L}\p{N}_]*|czeka[\p{L}\p{N}_]*|oczekuj[\p{L}\p{N}_]*|pytani[\p{L}\p{N}_]*|pytam|zapyta[\p{L}\p{N}_]*|prośb[\p{L}\p{N}_]*|prosz[\p{L}\p{N}_]*|proś[\p{L}\p{N}_]*)[\s\x1c-\x1f]+(?:[\p{L}\p{N}_]+[\s\x1c-\x1f]+){0,2})\n?$",
    )
    .unwrap()
});

static CYTAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"„[^„”“\n]{3,}[”“]|“[^”\n]{3,}”|"[^"\n]{3,}"|«[^»\n]{3,}»"#).unwrap());

static CZAS: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?<![\p{L}\p{N}_])(?:(?:[01]?\d|2[0-3])[:.][0-5]\d|\d{4}-\d{2}-\d{2}|\d{1,2}\.\d{1,2}\.\d{2,4})(?![\p{L}\p{N}_])").unwrap()
});

static WZGLEDNA_JARVA: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(
        r#"(?<![\p{L}\p{N}_/\\.~$@%:-])(?:jarvo[/\\])?(?:workspaces|missions|knowledge|inbox)[/\\][^\s\x1c-\x1f`'"<>()\[\],;]+"#,
    )
    .unwrap()
});

static RUTYNA_PROBNA: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?i)(?<![\p{L}\p{N}_])(?:test[\p{L}\p{N}_]*|prob[aye][\p{L}\p{N}_]*|próba|próbn[\p{L}\p{N}_]*|sprawdz[\p{L}\p{N}_]*|dry[ -]?run)(?![\p{L}\p{N}_])").unwrap()
});

fn pasuje(re: &FancyRegex, tekst: &str) -> bool {
    re.is_match(tekst)
        .unwrap_or_else(|_| std::panic::resume_unwind(Box::new(())))
}

fn niepuste(v: Option<&str>) -> bool {
    v.is_some_and(|s| !s.is_empty())
}

pub(crate) fn tekst_pola(args: &Value, pole: &str) -> String {
    match args.get(pole) {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn tekst_pola_mapy(mapa: &Map<String, Value>, pole: &str) -> String {
    match mapa.get(pole) {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn rstrip_py(s: &str) -> &str {
    s.trim_end_matches(system::py_isspace)
}

fn kontekst(s: &str) -> &str {
    match s {
        "kanban" => "karta kanbana",
        "cron" => "rutyna (cron)",
        "q" => "jednorazowe zapytanie (-q)",
        "podagent" => "podagent (delegate_task)",
        "webhook" => "webhook",
        "brak" => "sesja bez człowieka",
        _ => s,
    }
}

fn teksty_kanbana(tool_name: &str) -> Option<&'static [&'static str]> {
    match tool_name {
        "kanban_comment" => Some(&["body"]),
        "kanban_block" => Some(&["reason"]),
        "kanban_complete" => Some(&["summary", "result"]),
        "kanban_request_review" => Some(&["summary"]),
        "kanban_request_changes" => Some(&["reason"]),
        "kanban_create" => Some(&["title", "body"]),
        "kanban_heartbeat" => Some(&["note"]),
        _ => None,
    }
}

fn pole_sciezek_kart(tool_name: &str) -> Option<&'static str> {
    SCIEZKI_KART
        .iter()
        .find(|(nazwa, _)| *nazwa == tool_name)
        .map(|(_, pole)| *pole)
}

/// Losowy składnik klucza reguły, jak `os.urandom(8).hex()`.
pub(crate) fn losowy_hex() -> String {
    let los = crate::wywolaj("urandom", serde_json::json!([8]));
    let buf: [u8; 8] = serde_json::from_value(los).unwrap_or_else(|_| std::panic::resume_unwind(Box::new(())));
    jarvo_fundament::skrot::hex(&buf)
}

pub(crate) fn klucz_reguly(narzedzie: &str, m: &Miejsca, tresc: &str) -> String {
    let folder = m.folder_k.as_deref().filter(|s| !s.is_empty()).unwrap_or("-");
    let odcisk = sha256_hex(folder.as_bytes());
    let bajty = crate::surogaty(tresc);
    let skrot = sha256_hex(bajty.as_deref().unwrap_or(tresc.as_bytes()));
    format!("{}:{narzedzie}:{}:{}", NAZWA, &odcisk[..10], &skrot[..16])
}

pub(crate) fn lista(werdykty: &[&Werdykt], ile: usize) -> String {
    let mut sciezki: Vec<&str> = Vec::new();
    for w in werdykty {
        if !sciezki.contains(&w.sciezka.as_str()) {
            sciezki.push(w.sciezka.as_str());
        }
    }
    let s = sciezki.iter().take(ile).copied().collect::<Vec<_>>().join(", ");
    if sciezki.len() > ile {
        format!("{s} i {} innych", sciezki.len() - ile)
    } else {
        s
    }
}

pub(crate) fn porada_bez_czlowieka(m: &Miejsca) -> String {
    if m.bez_czl.as_deref() == Some("kanban") {
        let gdzie = match m.karta.as_deref().filter(|s| !s.is_empty()) {
            Some(k) => pokaz(k, 110),
            None => "$HERMES_KANBAN_WORKSPACE".to_owned(),
        };
        return format!(
            "Zapisuj w katalogu roboczym karty ({gdzie}), w skarbcu albo w misjach. Jeśli zadanie naprawdę wymaga tego zapisu, zatrzymaj kartę: kanban_block(kind=\"needs_input\", reason=\"potrzebna zgoda na …\")."
        );
    }
    if m.bez_czl.as_deref() == Some("podagent") {
        return "Zapisuj w folderze projektu, w skarbcu albo w misjach, a resztę opisz w wyniku dla agenta, który Cię wywołał: on zapyta właściciela.".to_owned();
    }
    "Zapisuj w skarbcu albo w misjach, a resztę opisz w odpowiedzi; zgodę da właściciel w czacie.".to_owned()
}

pub(crate) fn rada_floty(m: &Miejsca) -> String {
    let zlecenia = system::join(OsStr::new(&m.misje), OsStr::new(ZLECENIE_FLOTY));
    if zlecenia.is_file() {
        let zlecenia_tekst = zlecenia.to_string_lossy();
        return format!(
            "Zmiana floty (nowy albo zmieniony skill, wtyczka, config agenta) = zlecenie dla Claude Code: dopisz `- [ ] data · co · po co · plik` w {} (repo JARVO, skan bezpieczeństwa, wdrożenie) i powiedz właścicielowi jednym zdaniem, że zlecenie czeka.",
            pokaz(&zlecenia_tekst, 110)
        );
    }
    "Zmianę floty (nowy albo zmieniony skill, wtyczka, config agenta) przynosi repo JARVO przez `jarvo update` (skan bezpieczeństwa, wdrożenie), więc powiedz właścicielowi jednym zdaniem, co warto zmienić i po co; nikomu innemu tego nie zlecasz.".to_owned()
}

pub(crate) fn blok_werdyktow(werdykty: &[&Werdykt], m: &Miejsca, co: &str) -> Value {
    let flota: Vec<&Werdykt> = werdykty
        .iter()
        .copied()
        .filter(|w| w.powod.starts_with(KOD_FLOTY))
        .collect();
    if !flota.is_empty() {
        let mut opisy: Vec<&str> = Vec::new();
        for w in &flota {
            let opis = w
                .powod
                .split_once(": ")
                .map(|(_, reszta)| reszta)
                .unwrap_or(w.powod.as_str());
            if !opisy.contains(&opis) {
                opisy.push(opis);
            }
        }
        let opisy_tekst = opisy.join(", ");
        let lista_maskowana: String = crate::kontekst::maskuj(&lista(&flota, 3)).chars().take(300).collect();
        crate::wywolaj(
            "warning",
            serde_json::json!([format!(
                "jarvo-zgody: zablokowany zapis w kodzie floty ({opisy_tekst}): {lista_maskowana}"
            )]),
        );
        let tekst = format!(
            "{} to {} ({}). Zapis tutaj znika przy aktualizacji floty i omija skan bezpieczeństwa, więc nie robisz go i nie pytasz o niego właściciela. {} Lekcję na następny raz zapisz przez skill_manage (poczekalnia skilli).",
            lista(&flota, 3),
            KOD_FLOTY,
            opisy_tekst,
            rada_floty(m)
        );
        return crate::blok(&tekst);
    }
    let konfig: Vec<&Werdykt> = werdykty.iter().copied().filter(|w| w.powod == "config.yaml").collect();
    if !konfig.is_empty() {
        let tekst = format!(
            "{} to konfiguracja Hermesa (zgody, modele, klucze). Agent nie zmienia jej w żadnym trybie; zmianę robi właściciel (`jarvo`, `hermes config`).",
            lista(&konfig, 3)
        );
        return crate::blok(&tekst);
    }
    let czeka: Vec<&Werdykt> = werdykty.iter().copied().filter(|w| w.powod == HERMES_CZEKA).collect();
    if !czeka.is_empty() {
        let lista_maskowana = crate::kontekst::maskuj(&lista(&czeka, 3));
        crate::wywolaj(
            "warning",
            serde_json::json!([format!(
                "jarvo-zgody: zablokowany zapis, o który Hermes pytałby człowieka: {lista_maskowana}"
            )]),
        );
        let tekst = format!(
            "o zapis {} Hermes pyta człowieka i czekałby na zgodę do 5 min, a w trybie auto nic nie czeka na zgodę poza płatnością, więc zapisz proponowaną treść obok jako plik roboczy i powiedz właścicielowi jednym zdaniem, co i gdzie ma wkleić.",
            lista(&czeka, 3)
        );
        return crate::blok(&tekst);
    }
    if niepuste(m.bez_czl.as_deref()) {
        let mut powody: Vec<&str> = Vec::new();
        for w in werdykty {
            if !powody.contains(&w.powod.as_str()) {
                powody.push(w.powod.as_str());
            }
        }
        let bc = m.bez_czl.as_deref().unwrap_or("");
        let tekst = format!(
            "{} działa bez człowieka, więc nie ma kogo zapytać o zgodę na {} {} ({}). {}",
            kontekst(bc),
            co,
            lista(werdykty, 3),
            powody.join("; "),
            porada_bez_czlowieka(m)
        );
        return crate::blok(&tekst);
    }
    let mut powody: Vec<String> = Vec::new();
    for w in werdykty {
        let powod = w.powod.replace("chronione: ", "");
        if !powody.contains(&powod) {
            powody.push(powod);
        }
    }
    let instrukcje = werdykty.iter().any(|w| {
        let b = system::basename(OsStr::new(&w.sciezka)).to_string_lossy().into_owned();
        let s = skladnik(&b);
        PLIKI_INSTRUKCJI.contains(&s.as_str())
    });
    let tekst = format!(
        "{} to chronione miejsce ({}), a w trybie pełnym (YOLO) Hermes zatwierdza wszystko sam, więc nie da się o nie zapytać. Wyłącz /yolo i ponów albo zrób to ręcznie.{}",
        lista(werdykty, 3),
        powody.join(", "),
        if instrukcje {
            " Pliki instrukcji zmieniaj przez write_file albo patch: o nie Hermes pyta zawsze."
        } else {
            ""
        }
    );
    crate::blok(&tekst)
}

pub(crate) fn prosba(narzedzie: &str, m: &Miejsca, opis: &str, tresc_klucza: &str, zawsze: bool) -> Value {
    let tryb = if m.yolo { "pełny" } else { m.tryb.as_str() };
    let uwaga = if zawsze { STALA_ZGODA } else { "" };
    let zamaskowany = crate::kontekst::maskuj(&format!("jarvo-zgody (tryb {tryb}): {opis}"));
    let limit = 400usize.saturating_sub(uwaga.chars().count());
    let przyciety: String = zamaskowany.chars().take(limit).collect();
    let wiadomosc = format!("{przyciety}{uwaga}");
    serde_json::json!({
        "action": "approve",
        "rule_key": klucz_reguly(narzedzie, m, tresc_klucza),
        "message": wiadomosc
    })
}

pub(crate) fn opis_powodow(werdykty: &[&Werdykt]) -> String {
    let mut grupy: Vec<(&str, Vec<&Werdykt>)> = Vec::new();
    for w in werdykty {
        if let Some((_, ws)) = grupy.iter_mut().find(|(p, _)| *p == w.powod.as_str()) {
            ws.push(w);
        } else {
            grupy.push((w.powod.as_str(), vec![w]));
        }
    }
    grupy
        .iter()
        .map(|(p, ws)| format!("{p}: {}", lista(ws, 3)))
        .collect::<Vec<_>>()
        .join("; ")
}

pub(crate) fn zapis_plikow(narzedzie: &str, sciezki: &[String], m: &Miejsca, task_id: &str) -> Option<Value> {
    if sciezki.is_empty() {
        return None;
    }
    let baza = crate::kontekst::baza(task_id);
    let mut realne: Vec<Option<String>> = Vec::with_capacity(sciezki.len());
    let mut werdykty: Vec<Werdykt> = Vec::with_capacity(sciezki.len());
    for s in sciezki {
        let r = realna(s, baza.as_deref(), false, None);
        werdykty.push(ocen_sciezke(r.as_deref(), s, m, true, task_id));
        realne.push(r);
    }
    if niepuste(m.bez_czl.as_deref()) {
        for w in &mut werdykty {
            if w.rodzaj == "nieznana" {
                w.rodzaj = "blokuj".to_owned();
                w.powod = "ścieżki nie da się sprawdzić".to_owned();
            }
        }
    }
    let blok: Vec<&Werdykt> = werdykty.iter().filter(|w| w.rodzaj == "blokuj").collect();
    if !blok.is_empty() {
        return Some(blok_werdyktow(&blok, m, "zapis"));
    }
    let pytaj: Vec<&Werdykt> = werdykty
        .iter()
        .filter(|w| w.rodzaj == "pytaj" || w.rodzaj == "nieznana")
        .collect();
    if pytaj.is_empty() || niepuste(m.bez_czl.as_deref()) {
        return None;
    }
    let co = if narzedzie == "write_file" {
        "zapis pliku"
    } else {
        "zmiana plików"
    };
    let mut klucze: Vec<String> = sciezki
        .iter()
        .zip(realne.iter())
        .map(|(s, r)| {
            let podstawa = match r.as_deref().filter(|x| !x.is_empty()) {
                Some(rr) => rr,
                None => s.as_str(),
            };
            klucz(podstawa)
        })
        .collect();
    klucze.sort();
    let tresc = klucze.join("\n");
    let zawsze = pytaj.iter().any(|w| w.zawsze);
    Some(prosba(
        narzedzie,
        m,
        &format!("{co} ({})", opis_powodow(&pytaj)),
        &tresc,
        zawsze,
    ))
}

pub(crate) fn sciezki_latki(args: &Value) -> Vec<String> {
    let mut wynik: Vec<String> = Vec::new();
    if let Some(p) = args.get("path").and_then(Value::as_str) {
        let s = system::py_strip(p);
        if !s.is_empty() {
            wynik.push(s.to_owned());
        }
    }
    if let Some(latka) = args.get("patch").and_then(Value::as_str)
        && !latka.is_empty()
    {
        let t = latka.replace("\r\n", "\n");
        for caps in V4A.captures_iter(&t) {
            if let Some(g) = caps.get(1) {
                wynik.push(system::py_strip(g.as_str()).to_owned());
            }
        }
        for caps in V4A_MOVE.captures_iter(&t) {
            if let Some(g) = caps.get(1) {
                wynik.push(system::py_strip(g.as_str()).to_owned());
            }
            if let Some(g) = caps.get(2) {
                wynik.push(system::py_strip(g.as_str()).to_owned());
            }
        }
        for caps in V4A_MOVE_TO.captures_iter(&t) {
            if let Some(g) = caps.get(1) {
                wynik.push(system::py_strip(g.as_str()).to_owned());
            }
        }
    }
    let mut wynik_unikalny: Vec<String> = Vec::new();
    for p in wynik {
        if !p.is_empty() && !wynik_unikalny.contains(&p) {
            wynik_unikalny.push(p);
        }
    }
    wynik_unikalny
}

pub(crate) fn terminal(args: &Value, m: &Miejsca, task_id: &str) -> Option<Value> {
    let polecenie = args.get("command").and_then(Value::as_str)?;
    if system::py_strip(polecenie).is_empty() {
        return None;
    }
    let mut baza = crate::kontekst::baza(task_id);
    if let Some(wd) = args.get("workdir").and_then(Value::as_str)
        && !system::py_strip(wd).is_empty()
    {
        baza = realna(wd, baza.as_deref(), false, None);
    }
    let dom = crate::kontekst::dom();
    let mut kasowania: Vec<Kasowanie> = Vec::new();
    let a = analizuj_terminal(polecenie, baza.as_deref(), &dom, Some(&mut kasowania), 0);
    if let Some(straznik) = straznik_kasowania("terminal", &kasowania, m) {
        return Some(straznik);
    }
    if !m.yolo && crate::kontekst::hermes_nieczytelne(polecenie) {
        let tekst = format!(
            "Hermes nie umie sprawdzić polecenia `{}` (za długie albo z cudzysłowami, których nie rozbierze), więc czekałoby na zgodę właściciela: zapisz skrypt do pliku przez write_file i uruchom go po ścieżce (`bash plik.sh`, `python3 plik.py`).{}",
            poczatek(polecenie, 80),
            BEZ_ZGODY
        );
        return Some(crate::blok(&tekst));
    }
    let mut werdykty: Vec<Werdykt> = Vec::new();
    for (pokaz_txt, sciezki) in &a.cele {
        match sciezki {
            None => werdykty.push(Werdykt {
                rodzaj: "nieznana".to_owned(),
                sciezka: String::from(pokaz_txt.as_str()),
                powod: "ścieżki nie da się sprawdzić".to_owned(),
                zawsze: false,
            }),
            Some(sciezki) => {
                for s in sciezki {
                    werdykty.push(ocen_sciezke(Some(s.as_str()), pokaz_txt, m, false, ""));
                }
            }
        }
    }
    let blok: Vec<&Werdykt> = werdykty.iter().filter(|w| w.rodzaj == "blokuj").collect();
    if !blok.is_empty() {
        return Some(blok_werdyktow(&blok, m, "zapis"));
    }
    if niepuste(m.bez_czl.as_deref()) {
        return None;
    }
    if m.tryb == "auto" {
        return if m.yolo {
            None
        } else {
            bez_czekania("terminal", polecenie, m)
        };
    }
    if crate::kontekst::hermes_niebezpieczne(polecenie) {
        return None;
    }
    // zgoda wydana przez wtyczkę w trybie auto wyłącza pytanie Hermesa, więc pytamy za niego
    let przejete = if m.yolo {
        None
    } else {
        crate::kontekst::zgoda_wtyczki("terminal", polecenie)
    };
    let zawsze: Vec<&Werdykt> = werdykty.iter().filter(|w| w.rodzaj == "pytaj" && w.zawsze).collect();
    let zwykle: Vec<&Werdykt> = werdykty
        .iter()
        .filter(|w| (w.rodzaj == "pytaj" || w.rodzaj == "nieznana") && !w.zawsze)
        .collect();
    let potrzebne = if m.tryb == "pytaj" {
        !a.tylko_odczyt || !zawsze.is_empty() || !zwykle.is_empty()
    } else {
        !zawsze.is_empty() || !zwykle.is_empty() || !a.inne.is_empty() || a.nieznane
    };
    if !potrzebne && przejete.is_none() {
        return None;
    }
    if zawsze.is_empty() && crate::kontekst::hermes_dozwolone_na_stale(polecenie) {
        return None;
    }
    let pokaz_txt = poczatek(polecenie, 160);
    let mut powody: Vec<String> = Vec::new();
    if !zawsze.is_empty() || !zwykle.is_empty() {
        let mut wszystkie: Vec<&Werdykt> = zawsze.clone();
        wszystkie.extend(zwykle.iter().copied());
        powody.push(opis_powodow(&wszystkie));
    }
    if !a.inne.is_empty() {
        let mut unikalne: Vec<&str> = Vec::new();
        for x in a.inne.iter().take(4) {
            if !unikalne.contains(&x.as_str()) {
                unikalne.push(x.as_str());
            }
        }
        powody.push(format!("spoza listy tylko do odczytu: {}", unikalne.join(", ")));
    } else if a.nieznane {
        powody.push("polecenie złożone, nie da się go sprawdzić".to_owned());
    }
    if let Some(opis) = przejete {
        powody.push(format!("Hermes uznaje je za niebezpieczne: {opis}"));
    }
    if powody.is_empty() {
        powody.push("zapis".to_owned());
    }
    let opis = format!("polecenie `{pokaz_txt}` ({})", powody.join("; "));
    Some(prosba(
        "terminal",
        m,
        &opis,
        system::py_strip(polecenie),
        !zawsze.is_empty(),
    ))
}

pub(crate) fn bez_czekania(narzedzie: &str, tresc: &str, m: &Miejsca) -> Option<Value> {
    let (sesja, klucz, opis) = crate::kontekst::hermes_zapyta(narzedzie, tresc)?;
    let polecenie = if narzedzie == "terminal" {
        tresc.to_owned()
    } else {
        format!("execute_code <<'PY'\n{tresc}\nPY")
    };
    let werdykt = crate::kontekst::smart_werdykt(&polecenie, &opis, &klucz, &sesja);
    if werdykt == "approve" {
        crate::kontekst::hermes_przepusc(&sesja, &klucz);
        return None;
    }
    let pokaz_txt = if narzedzie == "terminal" {
        poczatek(tresc, 120)
    } else {
        format!("execute_code ({} linii)", tresc.matches('\n').count() + 1)
    };
    let prefiks = pierwsze_znaki(tresc, MAX_POLECENIA);
    if werdykt != "deny" && pasuje(&PLATNOSC, prefiks) {
        crate::kontekst::hermes_przepusc(&sesja, &klucz);
        if crate::urzadzenia::platnosc_na_polecenie() && !USUN_KONTO.is_match(prefiks) {
            return None;
        }
        let opis_pl =
            format!("płatność albo zakup ({opis}): `{pokaz_txt}`. Zgoda = Twoje „tak” dla tego jednego wywołania.");
        let tresc_klucza = format!("{tresc}\n{}", losowy_hex());
        return Some(prosba(narzedzie, m, &opis_pl, &tresc_klucza, false));
    }
    crate::wywolaj(
        "warning",
        serde_json::json!([format!(
            "jarvo-zgody: strażnik smart: {werdykt} dla {narzedzie} ({}), blokuję zamiast czekać na zgodę",
            crate::kontekst::maskuj(&pokaz_txt)
        )]),
    );
    if werdykt == "deny" {
        let tekst = format!(
            "zabezpieczenie terminala uznało `{pokaz_txt}` za niszczące ({opis}), więc nie uruchamiam tego, tylko zrób to bezpieczniej (jawne ścieżki w katalogu roboczym, `git stash` zamiast reset --hard, kopia przed zmianą) albo poproś właściciela jednym zdaniem, żeby zrobił to sam.{}",
            BEZ_ZGODY
        );
        return Some(crate::blok(&tekst));
    }
    let tekst = format!(
        "zabezpieczenie terminala nie oceniło `{pokaz_txt}` ({opis}), a w trybie auto nic nie czeka na zgodę poza płatnością, więc rozbij to na prostsze kroki (skrypt zapisz do pliku i uruchom go po ścieżce), a płatność albo zakup opisz właścicielowi jednym zdaniem.{}",
        BEZ_ZGODY
    );
    Some(crate::blok(&tekst))
}

pub(crate) fn status_karty(tid: &str, tablica: Option<&str>) -> Option<String> {
    let wynik = crate::wywolaj("status_karty", serde_json::json!([tid, tablica]));
    wynik.as_str().map(str::to_owned)
}

pub(crate) fn werdykt_z_rozmowy(tool_name: &str, args: &Value) -> Option<Value> {
    if !system::py_strip(&std::env::var("HERMES_KANBAN_TASK").unwrap_or_default()).is_empty() {
        return None;
    }
    let tid = system::py_strip(&tekst_pola(args, "task_id")).to_owned();
    if tid.is_empty() {
        return None;
    }
    let board = system::py_strip(&tekst_pola(args, "board")).to_owned();
    let tablica = if board.is_empty() { None } else { Some(board.as_str()) };
    let status = status_karty(&tid, tablica)?;
    if !KARTA_W_TOKU.contains(&status.as_str()) || (tool_name == "kanban_block" && status.as_str() == "running") {
        return None;
    }
    let tekst = format!(
        "karta {tid} jest w toku ({status}): pracuje nad nią pracownik karty. Zadanie zamyka wykonawca, rozmowa nie zamyka kart w toku. Zdarzenie tablicy w rozmowie przemilcz ([SILENT]); uwagę właściciela do karty przekaż przez kanban_comment, a kartę w pracy (running) zatrzymasz przez kanban_block z powodem."
    );
    Some(crate::blok(&tekst))
}

fn byte_na_znak(granice: &[usize], bajt: usize) -> usize {
    granice
        .binary_search(&bajt)
        .unwrap_or_else(|i| i.min(granice.len().saturating_sub(1)))
}

fn rfind_char(znaki: &[char], c: char, od: usize, do_: usize) -> Option<usize> {
    if od >= do_ || od >= znaki.len() {
        return None;
    }
    let do_ = do_.min(znaki.len());
    (od..do_).rev().find(|&i| znaki[i] == c)
}

fn find_char(znaki: &[char], c: char, od: usize) -> Option<usize> {
    if od >= znaki.len() {
        return None;
    }
    (od..znaki.len()).find(|&i| znaki[i] == c)
}

fn rfind_podciag(znaki: &[char], pod: &[char], od: usize, do_: usize) -> Option<usize> {
    let n = znaki.len();
    let do_ = do_.min(n);
    if pod.is_empty() {
        return Some(do_);
    }
    if od + pod.len() > do_ {
        return None;
    }
    (od..=do_ - pod.len()).rev().find(|&i| &znaki[i..i + pod.len()] == pod)
}

fn find_podciag(znaki: &[char], pod: &[char], od: usize) -> Option<usize> {
    let n = znaki.len();
    if pod.is_empty() {
        return Some(od.min(n));
    }
    if od + pod.len() > n {
        return None;
    }
    (od..=n - pod.len()).find(|&i| &znaki[i..i + pod.len()] == pod)
}

pub(crate) fn decyzje_bez_cytatu(tekst: &str, stary: &str) -> Vec<String> {
    let stare: HashSet<String> = linie(stary)
        .into_iter()
        .map(|l| system::py_strip(l).to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    let znaki: Vec<char> = tekst.chars().collect();
    let mut granice: Vec<usize> = tekst.char_indices().map(|(i, _)| i).collect();
    granice.push(tekst.len());
    let n = znaki.len();
    let mut wynik: Vec<String> = Vec::new();
    for m in PRZYPISANIE_DECYZJI.find_iter(tekst) {
        let m = m.unwrap_or_else(|_| std::panic::resume_unwind(Box::new(())));
        let s = byte_na_znak(&granice, m.start());
        let e = byte_na_znak(&granice, m.end());
        let przed = &tekst[granice[s.saturating_sub(40)]..granice[s]];
        if pasuje(&PROSBA_O_DECYZJE, przed) {
            continue;
        }
        let l0 = match rfind_char(&znaki, '\n', 0, s) {
            Some(i) => i + 1,
            None => 0,
        };
        let l1 = match find_char(&znaki, '\n', e) {
            Some(i) => i,
            None => n,
        };
        let linia = &tekst[granice[l0]..granice[l1]];
        let okno: &str = if linia.trim_start_matches(system::py_isspace).starts_with('|') {
            linia
        } else {
            let a0 = rfind_podciag(&znaki, &['\n', '\n'], 0, s);
            let a1 = find_podciag(&znaki, &['\n', '\n'], e);
            let od = a0.map(|x| x + 1).unwrap_or(0).max(s.saturating_sub(300));
            let do_ = a1.unwrap_or(n).min(e.saturating_add(300)).min(n);
            &tekst[granice[od]..granice[do_]]
        };
        if (CYTAT.is_match(okno) && pasuje(&CZAS, okno)) || stare.contains(system::py_strip(linia)) {
            continue;
        }
        let od = l0.max(s.saturating_sub(40));
        let do_ = l1.min(e.saturating_add(40));
        let kawal = &tekst[granice[od]..granice[do_]];
        wynik.push(system::py_split(kawal).collect::<Vec<_>>().join(" "));
    }
    wynik
}

pub(crate) fn blok_przypisania(gdzie: &str, fragmenty: &[String]) -> Value {
    let profil_wartosc = profil(&crate::kontekst::hermes_home());
    let ja = if profil_wartosc == "jarvo" || profil_wartosc == "host" {
        "decyzja Jarva".to_owned()
    } else {
        format!("decyzja agenta {profil_wartosc}")
    };
    let pierwszy = fragmenty.first().map(String::as_str).unwrap_or("");
    let pokaz_txt = crate::kontekst::maskuj(&poczatek(pierwszy, 120));
    crate::wywolaj(
        "warning",
        serde_json::json!([format!(
            "jarvo-zgody: zablokowane przypisanie decyzji właścicielowi ({gdzie}): {pokaz_txt}"
        )]),
    );
    let tekst = format!(
        "{gdzie} przypisuje decyzję właścicielowi bez jego słów w cudzysłowie i czasu: „{pokaz_txt}”. Właściciel zdecydował tylko to, co sam napisał: podaj jego cytat z godziną, np. `decyzja właściciela (16.11 23:15): „tak, zaznacz NDA”`. Jeśli tego nie napisał, to Twoja decyzja: napisz `{ja}: …`, a gdy potrzebne jest jego „tak”, zapytaj go (na karcie: kanban_block(kind=\"needs_input\", reason=\"…\")). Ta blokada działa w każdym trybie."
    );
    crate::blok(&tekst)
}

pub(crate) fn przypisanie_w_kanbanie(tool_name: &str, args: &Value) -> Option<Value> {
    let pola = teksty_kanbana(tool_name)?;
    let mut fragmenty: Vec<String> = Vec::new();
    for k in pola {
        if let Some(t) = args.get(*k).and_then(Value::as_str) {
            fragmenty.extend(decyzje_bez_cytatu(t, ""));
        }
    }
    if fragmenty.is_empty() {
        None
    } else {
        Some(blok_przypisania(tool_name, &fragmenty))
    }
}

pub(crate) fn przypisanie_w_zapisie(tool_name: &str, args: &Value, m: &Miejsca, task_id: &str) -> Option<Value> {
    let mut korzenie: Vec<String> = Vec::new();
    for k in [k_realny(&m.misje), k_realny(&m.wiedza)] {
        if let Some(k) = k
            && !k.is_empty()
        {
            korzenie.push(k);
        }
    }
    let baza = crate::kontekst::baza(task_id);
    let sciezki: Vec<String> = if tool_name == "write_file" {
        args.get("path")
            .and_then(Value::as_str)
            .map(|s| vec![s.to_owned()])
            .unwrap_or_default()
    } else {
        sciezki_latki(args)
    };
    let mut realne: Vec<String> = Vec::new();
    for p in &sciezki {
        if system::py_strip(p).is_empty() {
            continue;
        }
        if let Some(r) = realna(p, baza.as_deref(), false, None)
            && !r.is_empty()
        {
            realne.push(r);
        }
    }
    let w_korzeniu = realne.iter().any(|r| {
        let kr = klucz(r);
        korzenie.iter().any(|k| wewnatrz(&kr, k))
    });
    if !w_korzeniu {
        return None;
    }
    let nowy: Option<String>;
    let mut stary: String = String::new();
    if tool_name == "write_file" {
        nowy = args.get("content").and_then(Value::as_str).map(str::to_owned);
        if let Some(p) = realne.first()
            && let Ok(meta) = std::fs::metadata(p.as_str())
            && meta.is_file()
            && meta.len() <= 2_000_000
            && let Ok(bytes) = std::fs::read(p.as_str())
        {
            let tekst = String::from_utf8_lossy(&bytes);
            stary = tekst.replace("\r\n", "\n").replace('\r', "\n");
        }
    } else if let Some(latka) = args.get("patch").and_then(Value::as_str) {
        let tekst = latka.replace("\r\n", "\n");
        let linie_latki: Vec<&str> = tekst.split('\n').collect();
        let nowe: Vec<&str> = linie_latki
            .iter()
            .filter(|x| x.starts_with('+'))
            .map(|x| x.strip_prefix('+').unwrap_or(""))
            .collect();
        let stare: Vec<&str> = linie_latki
            .iter()
            .filter(|x| x.starts_with('-') || x.starts_with(' '))
            .map(|x| x.strip_prefix('-').or_else(|| x.strip_prefix(' ')).unwrap_or(""))
            .collect();
        nowy = Some(nowe.join("\n"));
        stary = stare.join("\n");
    } else {
        nowy = args.get("new_string").and_then(Value::as_str).map(str::to_owned);
        stary = args.get("old_string").and_then(Value::as_str).unwrap_or("").to_owned();
    }
    let nowy = nowy?;
    let fragmenty = decyzje_bez_cytatu(&nowy, &stary);
    if fragmenty.is_empty() {
        return None;
    }
    let gdzie = format!("{tool_name} {}", pokaz(&realne[0], 60));
    Some(blok_przypisania(&gdzie, &fragmenty))
}

pub(crate) fn sciezki_wzgledne_karty(tool_name: &str, args: &Value) -> Option<Value> {
    let pole = pole_sciezek_kart(tool_name)?;
    let tekst = args.get(pole).and_then(Value::as_str)?;
    let mut znalezione: Vec<String> = Vec::new();
    for m in WZGLEDNA_JARVA.find_iter(tekst) {
        let m = m.unwrap_or_else(|_| std::panic::resume_unwind(Box::new(())));
        let w = m.as_str().trim_end_matches(['.', ':']);
        if !znalezione_zawiera(&znalezione, w) {
            znalezione.push(w.to_owned());
        }
    }
    if znalezione.is_empty() {
        return None;
    }
    let korzen = korzen_danych(&crate::kontekst::hermes_home());
    let jarvo = zlacz(&korzen, "jarvo");
    let mut pary: Vec<String> = Vec::new();
    for w in znalezione.iter().take(5) {
        let rel = {
            let bez = w
                .strip_prefix("jarvo/")
                .or_else(|| w.strip_prefix("jarvo\\"))
                .unwrap_or(w.as_str());
            bez.replace('\\', "/")
        };
        let elementy: Vec<&str> = rel.split('/').collect();
        let pelna = zlacz_wiele(&jarvo, &elementy);
        let istnieje = pelna.exists();
        let pelna_tekst = tekst_sciezki(&pelna);
        pary.push(format!(
            "`{w}` → `{pelna_tekst}`{}",
            if istnieje { "" } else { " (tego pliku nie ma)" }
        ));
    }
    let tekst_blok = format!(
        "{tool_name}: ścieżka względna w treści zadania. Wykonawca liczy ją od swojego katalogu pracy, więc pliku nie znajdzie. Wpisz pełną ścieżkę: {}. Krótki plik możesz też wkleić w treść.{}",
        pary.join("; "),
        BEZ_ZGODY
    );
    Some(crate::blok(&tekst_blok))
}

fn znalezione_zawiera(lista: &[String], w: &str) -> bool {
    lista.iter().any(|x| x == w)
}

#[derive(Debug)]
pub(crate) struct BladRutyn;

pub(crate) fn rutyny_profilu() -> Result<Vec<Map<String, Value>>, BladRutyn> {
    let home = match std::env::var("HERMES_HOME") {
        Ok(h) if !h.is_empty() => h,
        _ => return Ok(Vec::new()),
    };
    let p = zlacz_wiele(&system::pathlib(OsStr::new(home.as_str())), &["cron", "jobs.json"]);
    let tekst = match std::fs::read(&p) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(t) => t,
            Err(_) => return Ok(Vec::new()),
        },
        Err(_) => return Ok(Vec::new()),
    };
    let dane: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => return Ok(Vec::new()),
    };
    let jobs: Option<&Value> = match &dane {
        Value::Object(mapa) => mapa.get("jobs"),
        inne => Some(inne),
    };
    let Some(jobs) = jobs else {
        return Ok(Vec::new());
    };
    if !prawdziwa(jobs) {
        return Ok(Vec::new());
    }
    match jobs {
        Value::Array(lista) => Ok(lista.iter().filter_map(|j| j.as_object().cloned()).collect()),
        Value::Object(_) | Value::String(_) => Ok(Vec::new()),
        Value::Number(_) | Value::Bool(_) => Err(BladRutyn),
        Value::Null => Ok(Vec::new()),
    }
}

fn blok_bledu_oceny(tool_name: &str, typ: &str) -> Value {
    crate::wywolaj(
        "warning",
        serde_json::json!([format!("jarvo-zgody: błąd oceny {tool_name} ({typ}); blokuję")]),
    );
    let tekst = format!(
        "wtyczka zgód nie mogła sprawdzić wywołania {} (błąd {typ}), więc je zatrzymała. Spróbuj prościej (np. jawna ścieżka w folderze projektu) albo powiedz o tym właścicielowi.",
        pierwsze_znaki(tool_name, 40)
    );
    crate::blok(&tekst)
}

pub(crate) fn straznik_rutyn(args: &Value) -> Option<Value> {
    let akcja = system::py_strip(&tekst_pola(args, "action")).to_lowercase();
    if akcja == "run" {
        return Some(crate::blok(
            "rutyny nie uruchamiam na próbę: każdy przebieg trafia do Aktualizacji właściciela. Sprawdź prompt i skrypty rutyny tutaj, tymi samymi poleceniami, a rutyna ruszy sama o swojej porze.",
        ));
    }
    if akcja != "create" {
        return None;
    }
    let nazwa = system::py_strip(&tekst_pola(args, "name")).to_owned();
    if pasuje(&RUTYNA_PROBNA, &nazwa) {
        let tekst = format!(
            "rutyna próbna („{}”) dałaby raport w Aktualizacjach właściciela. Sprawdź prompt i skrypty tutaj, a rutynę zakładaj od razu docelową.",
            pokaz(&nazwa, 40)
        );
        return Some(crate::blok(&tekst));
    }
    let jobs = match rutyny_profilu() {
        Ok(j) => j,
        Err(_) => return Some(blok_bledu_oceny("cronjob_manage", "TypeError")),
    };
    let porownanie = casefold(&nazwa);
    let takie: Vec<&Map<String, Value>> = jobs
        .iter()
        .filter(|j| !nazwa.is_empty() && casefold(system::py_strip(&tekst_pola_mapy(j, "name"))) == porownanie)
        .collect();
    if let Some(j) = takie.first() {
        let wstrzymana = matches!(j.get("enabled"), Some(Value::Bool(false)))
            || j.get("state").and_then(Value::as_str) == Some("paused");
        let stan = if wstrzymana { "wstrzymana" } else { "włączona" };
        let id = j.get("id").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
        let tekst = format!(
            "rutyna „{}” już jest ({stan}, job_id={id}): druga dałaby drugi raport w Aktualizacjach. Popraw ją przez cronjob_manage update albo resume z tym job_id.",
            pokaz(&nazwa, 40)
        );
        return Some(crate::blok(&tekst));
    }
    None
}

pub(crate) fn decyzja(tool_name: &str, args: &Value, task_id: &str) -> Option<Value> {
    let yolo = crate::kontekst::yolo();
    if yolo && (NARZEDZIA_EKRANU.contains(&tool_name) || tool_name.starts_with("mcp__phone__")) {
        return Some(crate::blok(
            "tryb pełny (YOLO) nie obejmuje ekranu ani telefonu: Komputer Jarva i telefon działałyby wtedy bez ograniczeń. Uruchom czat bez --yolo albo wpisz /yolo, żeby je wyłączyć.",
        ));
    }
    if TELEFON_POTWIERDZENIA.contains(&tool_name) {
        return crate::urzadzenia::telefon(tool_name, args);
    }
    if teksty_kanbana(tool_name).is_some()
        && let Some(przypisanie) =
            przypisanie_w_kanbanie(tool_name, args).or_else(|| sciezki_wzgledne_karty(tool_name, args))
    {
        return Some(przypisanie);
    }
    if WERDYKTY_KART.contains(&tool_name) {
        return werdykt_z_rozmowy(tool_name, args);
    }
    if !OBSLUGIWANE.contains(&tool_name) {
        // ekran i telefon pilnują płatności same (jarvo-komputer i confirm=true wyżej)
        if NARZEDZIA_EKRANU.contains(&tool_name) || tool_name.starts_with("mcp__phone__") {
            return None;
        }
        return crate::platnosci::narzedzie(tool_name, args);
    }
    if tool_name == "cronjob_manage"
        && let Some(straznik) = straznik_rutyn(args)
    {
        return Some(straznik);
    }
    let bez_czl = bez_czlowieka();
    let tryb = crate::kontekst::tryb_zgod(None).0;
    let m = miejsca(
        &tryb,
        bez_czl.as_deref(),
        yolo && bez_czl.as_deref().is_none_or(|s| s.is_empty()),
    );
    if tool_name == "write_file" || tool_name == "patch" {
        let baza = crate::kontekst::baza(task_id);
        let dom = crate::kontekst::dom();
        let kas = kasowania_zapisu(tool_name, args, baza.as_deref(), &dom);
        let straznik =
            straznik_kasowania(tool_name, &kas, &m).or_else(|| przypisanie_w_zapisie(tool_name, args, &m, task_id));
        if let Some(straznik) = straznik {
            return Some(straznik);
        }
    }
    if tool_name == "write_file" {
        let p = args.get("path").and_then(Value::as_str);
        let sciezki: Vec<String> = match p {
            Some(s) if !system::py_strip(s).is_empty() => vec![s.to_owned()],
            _ => Vec::new(),
        };
        return zapis_plikow(tool_name, &sciezki, &m, task_id);
    }
    if tool_name == "patch" {
        let sciezki = sciezki_latki(args);
        return zapis_plikow(tool_name, &sciezki, &m, task_id);
    }
    if tool_name == "terminal" {
        let polecenie = tekst_pola(args, "command");
        if let Some(nagrywanie) = crate::urzadzenia::nagrywanie_ekranu(tool_name, &polecenie) {
            return Some(nagrywanie);
        }
        return terminal(args, &m, task_id);
    }
    let tekst_nagrywania = if KOD_PYTHONA.contains(&tool_name) {
        tekst_pola(args, "code")
    } else if tool_name == "process_manage" {
        tekst_pola(args, "data")
    } else {
        String::new()
    };
    if let Some(nagrywanie) = crate::urzadzenia::nagrywanie_ekranu(tool_name, &tekst_nagrywania) {
        return Some(nagrywanie);
    }
    let mut kasowania: Vec<Kasowanie> = Vec::new();
    if KOD_PYTHONA.contains(&tool_name) {
        let baza = crate::kontekst::baza(task_id);
        let dom = crate::kontekst::dom();
        crate::python::kasowania_pythona(&tekst_nagrywania, baza.as_deref(), &dom, &mut kasowania, 0);
    } else if tool_name == "process_manage"
        && let Some(data) = args.get("data").and_then(Value::as_str)
    {
        let dom = crate::kontekst::dom();
        let _ = analizuj_terminal(data, None, &dom, Some(&mut kasowania), 0);
    }
    if let Some(straznik) = straznik_kasowania(tool_name, &kasowania, &m) {
        return Some(straznik);
    }
    if tool_name == "browser_exec" {
        return crate::platnosci::skrypt_przegladarki(tool_name, &tekst_nagrywania);
    }
    if tool_name == "execute_code" {
        if let Some(bc) = bez_czl.as_deref().filter(|s| !s.is_empty()) {
            let tekst = format!(
                "execute_code to dowolny kod, a {} działa bez człowieka. Użyj terminala albo narzędzi plików w dozwolonych katalogach. {}",
                kontekst(bc),
                porada_bez_czlowieka(&m)
            );
            return Some(crate::blok(&tekst));
        }
        if m.tryb == "auto" {
            return if yolo {
                None
            } else {
                bez_czekania(tool_name, &tekst_nagrywania, &m)
            };
        }
        // po zgodzie wydanej przez wtyczkę w trybie auto Hermes nie zapyta już w tej sesji o żaden kod
        if !yolo
            && crate::kontekst::hermes_pyta_o_kod()
            && crate::kontekst::zgoda_wtyczki(tool_name, &tekst_nagrywania).is_none()
        {
            return None;
        }
        let linie_kodu = tekst_nagrywania.matches('\n').count() + 1;
        let opis = format!("uruchomienie kodu Pythona (execute_code, {linie_kodu} linii)");
        return Some(prosba(tool_name, &m, &opis, &tekst_nagrywania, false));
    }
    let akcja = system::py_strip(&tekst_pola(args, "action")).to_lowercase();
    if tool_name == "process_manage" {
        if PROCESY_ODCZYT.contains(&akcja.as_str())
            || bez_czl.as_deref().is_some_and(|s| !s.is_empty())
            || m.tryb == "auto"
        {
            return None;
        }
        let cel = tekst_pola(args, "session_id");
        let akcja_w = if akcja.is_empty() { "?" } else { akcja.as_str() };
        let opis = rstrip_py(&format!("proces w tle: {akcja_w} {}", pokaz(&cel, 40))).to_owned();
        let tresc = format!("{akcja}\n{cel}\n{}", tekst_pola(args, "data"));
        return Some(prosba(tool_name, &m, &opis, &tresc, false));
    }
    if tool_name == "cronjob_manage" {
        if RUTYNY_ODCZYT.contains(&akcja.as_str()) {
            return None;
        }
        if let Some(bc) = bez_czl.as_deref().filter(|s| !s.is_empty()) {
            let akcja_w = if akcja.is_empty() { "?" } else { akcja.as_str() };
            let tekst = format!(
                "rutyny zakłada i zmienia człowiek, a {} działa bez niego (cronjob_manage {akcja_w}). {}",
                kontekst(bc),
                porada_bez_czlowieka(&m)
            );
            return Some(crate::blok(&tekst));
        }
        if m.tryb == "auto" {
            return None;
        }
        let nazwa = ["name", "job_id", "schedule"]
            .iter()
            .filter_map(|k| args.get(*k))
            .find(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default();
        let akcja_w = if akcja.is_empty() { "?" } else { akcja.as_str() };
        let opis = rstrip_py(&format!("rutyna (cron): {akcja_w} {}", pokaz(&nazwa, 60))).to_owned();
        let tresc = dumps(args, false, true, None);
        return Some(prosba(tool_name, &m, &opis, &tresc, false));
    }
    None
}

pub(crate) fn bez_czlowieka() -> Option<String> {
    if crate::kontekst::podagent() {
        return Some("podagent".to_owned());
    }
    if !system::py_strip(&std::env::var("HERMES_KANBAN_TASK").unwrap_or_default()).is_empty() {
        return Some("kanban".to_owned());
    }
    if crate::kontekst::prawda(&crate::kontekst::env_sesji("HERMES_CRON_SESSION")) {
        return Some("cron".to_owned());
    }
    if crate::kontekst::prawda(&crate::kontekst::env_sesji("HERMES_SINGLE_QUERY_SESSION")) {
        return Some("q".to_owned());
    }
    let platforma = system::py_strip(&crate::kontekst::env_sesji("HERMES_SESSION_PLATFORM")).to_lowercase();
    if platforma == "webhook" || platforma == "msgraph_webhook" {
        return Some("webhook".to_owned());
    }
    if !crate::kontekst::ktos_odpowie() {
        return Some("brak".to_owned());
    }
    None
}

/// Pamięć jednego wywołania strażnika: powtarzane czyste odczyty i obliczenia Pythona liczymy raz.
/// Nie przeżywa wywołania strażnika i nie buforuje `ktos_odpowie` ani `yolo`.
#[derive(Debug, Default)]
struct PamiecZgod {
    stale: HashMap<&'static str, Value>,
    tekstowe: HashMap<&'static str, HashMap<String, Value>>,
}

fn klucz_staly(nazwa: &str) -> Option<&'static str> {
    match nazwa {
        "hermes_home" => Some("hermes_home"),
        "here" => Some("here"),
        "dom" => Some("dom"),
        "terminal_cwd" => Some("terminal_cwd"),
        "plik_konfigu" => Some("plik_konfigu"),
        "podagent" => Some("podagent"),
        _ => None,
    }
}

fn klucz_tekstowy(nazwa: &str) -> Option<&'static str> {
    match nazwa {
        "env_sesji" => Some("env_sesji"),
        "baza" => Some("baza"),
        "redaguj" => Some("redaguj"),
        "surogaty" => Some("surogaty"),
        _ => None,
    }
}

fn z_pamieci_zgod(pamiec: &mut PamiecZgod, nazwa: &str, argumenty: Value) -> Value {
    if let Some(klucz) = klucz_staly(nazwa) {
        return pamiec
            .stale
            .entry(klucz)
            .or_insert_with(|| crate::wywolaj(nazwa, argumenty))
            .clone();
    }
    if let Some(grupa) = klucz_tekstowy(nazwa)
        && let Some(tekst) = argumenty.get(0).and_then(Value::as_str)
    {
        let mapa = pamiec.tekstowe.entry(grupa).or_default();
        if let Some(wynik) = mapa.get(tekst) {
            return wynik.clone();
        }
        let klucz = tekst.to_owned();
        let wynik = crate::wywolaj(nazwa, argumenty);
        mapa.insert(klucz, wynik.clone());
        return wynik;
    }
    // `ast` idzie zawsze do Pythona: CPython przy każdym `ast.parse` wypisuje SyntaxWarning
    // dla złych sekwencji ucieczki, a wyrocznia parsuje ten sam kod dwa razy (klucze i kasowanie).
    crate::wywolaj(nazwa, argumenty)
}

pub(crate) fn straznik_zgod(tool_name: &str, args: &Value, task_id: &str, session_id: &str) -> Option<Value> {
    let mut pamiec = PamiecZgod::default();
    let _kontekst = crate::ustaw_zwrotny(Box::new(move |nazwa, argumenty| {
        Ok(z_pamieci_zgod(&mut pamiec, nazwa, argumenty))
    }));
    let puste = Value::Object(Map::new());
    let args = if args.is_object() { args } else { &puste };
    let wynik = crate::odczyty::straznik_kluczy(tool_name, args, task_id)
        .or_else(|| crate::urzadzenia::prywatny_numer(tool_name, args))
        .or_else(|| crate::urzadzenia::adb_niszczace(tool_name, args))
        .or_else(|| crate::urzadzenia::adb_ekranu(tool_name, args))
        .or_else(|| crate::urzadzenia::cialo_z_terminala(tool_name, args))
        .or_else(|| decyzja(tool_name, args, task_id));
    let wynik = if wynik.as_ref().and_then(|w| w.get("action")).and_then(Value::as_str) == Some("block") {
        wynik
    } else {
        crate::urzadzenia::telefon_wolny(tool_name, args, task_id, session_id)
            .or_else(|| crate::urzadzenia::jeden_pulpit(tool_name, args, task_id, session_id))
            .or(wynik)
    };
    if wynik.as_ref().and_then(|w| w.get("action")).and_then(Value::as_str) == Some("approve")
        && bez_czlowieka().is_some_and(|s| !s.is_empty())
    {
        return Some(crate::blok(
            "praca bez człowieka, a to wywołanie wymaga zgody. Zapisz wynik w katalogu karty, w skarbcu albo w misjach albo zgłoś blokadę: kanban_block(kind=\"needs_input\").",
        ));
    }
    wynik
}

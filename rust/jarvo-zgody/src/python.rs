//! Rozbiór kodu Pythona w strażnikach zgód: port `zgody/plugin/__init__.py` (c69cbc2b),
//! funkcje `_kasowania_pythona` i `_kl_python`. AST i `_PyWartosci` liczy CPython przez
//! `crate::wywolaj("ast", …)`; decyzje, kolejność i teksty jak w Pythonie.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::kasowanie::{
    FlagiCelu, Kasowanie, PY_POWLOKA, dodaj_cel, kasowanie_nierozebrane, tymczasowe, zabijanie_pid,
    zagniezdzone_polecenie,
};
use crate::klucze::Miejsca;
use crate::odczyty::{
    KL_OBCY_CZYTA, KL_PY_CZYTA, KL_PY_CZYTA_PLIK, KL_PY_KOPIUJE, Odczyt, kl_literal_poufny, kl_literaly, kl_terminal,
};
use crate::powloka::{Arg, Jezyk};
use crate::sciezki::{poczatek, realna};

fn rmtree_slowo() -> &'static Regex {
    static R: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:rmtree|removedirs)\b").expect("wzór rmtree/removedirs"));
    &R
}

#[derive(Clone, Debug, Default)]
enum PidAst {
    #[default]
    Nieznany,
    Liczba(i64),
    PozaZakresem,
}

#[derive(Clone, Debug, Default)]
struct WywolanieAst {
    full: String,
    last: String,
    attr: bool,
    receiver: Option<String>,
    args: Vec<Option<String>>,
    kw: HashMap<String, Option<String>>,
    delete: Option<String>,
    read: Option<String>,
    has_delete: bool,
    show: String,
    pid: PidAst,
    shell_delete: Option<String>,
    shell_read: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct OdpowiedzAst {
    calls: Vec<WywolanieAst>,
    strings: Vec<String>,
}

fn tekst_albo_null(obj: &Map<String, Value>, nazwa: &str) -> Result<Option<String>, ()> {
    match obj.get(nazwa) {
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(Value::Null) => Ok(None),
        _ => Err(()),
    }
}

fn tekst_wymagany(obj: &Map<String, Value>, nazwa: &str) -> Result<String, ()> {
    match obj.get(nazwa) {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(()),
    }
}

fn bool_wymagany(obj: &Map<String, Value>, nazwa: &str) -> Result<bool, ()> {
    match obj.get(nazwa) {
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(()),
    }
}

fn parsuj_args(v: Option<&Value>) -> Result<Vec<Option<String>>, ()> {
    let Some(v) = v else {
        return Err(());
    };
    let Value::Array(items) = v else {
        return Err(());
    };
    let mut wynik = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Value::String(s) => wynik.push(Some(s.clone())),
            Value::Null => wynik.push(None),
            _ => return Err(()),
        }
    }
    Ok(wynik)
}

fn parsuj_kw(v: Option<&Value>) -> Result<HashMap<String, Option<String>>, ()> {
    let Some(v) = v else {
        return Err(());
    };
    let Value::Object(map) = v else {
        return Err(());
    };
    let mut wynik = HashMap::with_capacity(map.len());
    for (nazwa, item) in map {
        match item {
            Value::String(s) => {
                wynik.insert(nazwa.clone(), Some(s.clone()));
            }
            Value::Null => {
                wynik.insert(nazwa.clone(), None);
            }
            _ => return Err(()),
        }
    }
    Ok(wynik)
}

fn parsuj_pid(v: Option<&Value>) -> Result<PidAst, ()> {
    match v {
        Some(Value::Null) => Ok(PidAst::Nieznany),
        Some(Value::Number(n)) => {
            if let Some(x) = n.as_i64() {
                if x < -1 && x.checked_neg().is_none() {
                    Ok(PidAst::PozaZakresem)
                } else {
                    Ok(PidAst::Liczba(x))
                }
            } else if n.is_u64() || n.is_f64() {
                Ok(PidAst::PozaZakresem)
            } else {
                Err(())
            }
        }
        _ => Err(()),
    }
}

fn parsuj_strings(v: Option<&Value>) -> Result<Vec<String>, ()> {
    let Some(v) = v else {
        return Err(());
    };
    let Value::Array(items) = v else {
        return Err(());
    };
    let mut wynik = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Value::String(s) => wynik.push(s.clone()),
            _ => return Err(()),
        }
    }
    Ok(wynik)
}

fn parsuj_wywolanie(v: &Value) -> Result<WywolanieAst, ()> {
    let Value::Object(obj) = v else {
        return Err(());
    };
    Ok(WywolanieAst {
        full: tekst_wymagany(obj, "full")?,
        last: tekst_wymagany(obj, "last")?,
        attr: bool_wymagany(obj, "attr")?,
        receiver: tekst_albo_null(obj, "receiver")?,
        args: parsuj_args(obj.get("args"))?,
        kw: parsuj_kw(obj.get("kw"))?,
        delete: tekst_albo_null(obj, "delete")?,
        read: tekst_albo_null(obj, "read")?,
        has_delete: bool_wymagany(obj, "has_delete")?,
        show: tekst_wymagany(obj, "show")?,
        pid: parsuj_pid(obj.get("pid"))?,
        shell_delete: tekst_albo_null(obj, "shell_delete")?,
        shell_read: tekst_albo_null(obj, "shell_read")?,
    })
}

fn parsuj_odpowiedz(v: &Value) -> Result<Option<OdpowiedzAst>, ()> {
    if v.is_null() {
        return Ok(None);
    }
    let Value::Object(obj) = v else {
        return Err(());
    };
    let Some(Value::Array(calls_items)) = obj.get("calls") else {
        return Err(());
    };
    let mut calls = Vec::with_capacity(calls_items.len());
    for item in calls_items {
        calls.push(parsuj_wywolanie(item)?);
    }
    let strings = parsuj_strings(obj.get("strings"))?;
    Ok(Some(OdpowiedzAst { calls, strings }))
}

fn rozbierz_python(kod: &str, cwd: Option<&str>, dom: &str) -> Result<Option<OdpowiedzAst>, ()> {
    let wynik = crate::wywolaj("ast", serde_json::json!([kod, cwd, dom, tymczasowe()]));
    parsuj_odpowiedz(&wynik)
}

fn kasowanie_fail_closed(kod: &str, wynik: &mut Vec<Kasowanie>) {
    let przed = wynik.len();
    kasowanie_nierozebrane(kod, "kodu Pythona nie da się rozebrać", wynik);
    if wynik.len() == przed {
        wynik.push(Kasowanie {
            forma: "kasowanie".to_owned(),
            rodzaj: "usun".to_owned(),
            sciezki: None,
            pokaz: poczatek(kod, 80),
            rekurencyjne: true,
            wymuszone: true,
            pusto: false,
            uwaga: "kodu Pythona nie da się rozebrać".to_owned(),
            karta: String::new(),
        });
    }
}

pub(crate) fn kasowania_pythona(kod: &str, cwd: Option<&str>, dom: &str, wynik: &mut Vec<Kasowanie>, glebokosc: usize) {
    let odpowiedz = match rozbierz_python(kod, cwd, dom) {
        Ok(Some(o)) => o,
        Ok(None) => {
            kasowanie_nierozebrane(kod, "kodu Pythona nie da się rozebrać", wynik);
            return;
        }
        Err(()) => {
            kasowanie_fail_closed(kod, wynik);
            return;
        }
    };
    let mut drzewa = 0usize;
    for call in &odpowiedz.calls {
        let ostatnia = call.last.as_str();
        let pelna = call.full.as_str();
        let pokaz: String = crate::kontekst::maskuj(&call.show).chars().take(80).collect();
        if ostatnia == "rmtree" || ostatnia == "removedirs" {
            drzewa += 1;
            let arg = Arg {
                tekst: call.delete.clone(),
                pokaz: pokaz.clone(),
            };
            let forma = format!("{ostatnia} (Python)");
            dodaj_cel(
                wynik,
                &arg,
                cwd,
                dom,
                &forma,
                "usun",
                FlagiCelu::nowe(true, true, false),
            );
        } else if matches!(pelna, "os.remove" | "os.unlink" | "remove" | "unlink") {
            if let Some(sciezka) = call.delete.as_deref().filter(|s| !s.is_empty()) {
                let arg = Arg {
                    tekst: Some(sciezka.to_owned()),
                    pokaz: pokaz.clone(),
                };
                let forma = format!("{pelna} (Python)");
                dodaj_cel(
                    wynik,
                    &arg,
                    cwd,
                    dom,
                    &forma,
                    "plik",
                    FlagiCelu::nowe(false, false, false),
                );
            }
        } else if call.attr && ostatnia == "unlink" {
            if let Some(sciezka) = call.receiver.as_deref().filter(|s| !s.is_empty()) {
                let arg = Arg {
                    tekst: Some(sciezka.to_owned()),
                    pokaz: sciezka.to_owned(),
                };
                dodaj_cel(
                    wynik,
                    &arg,
                    cwd,
                    dom,
                    "Path.unlink (Python)",
                    "plik",
                    FlagiCelu::nowe(false, false, false),
                );
            }
        } else if matches!(pelna, "os.kill" | "os.killpg" | "kill" | "killpg") && call.has_delete {
            let forma = format!("{pelna} (Python)");
            match &call.pid {
                PidAst::Nieznany => zabijanie_pid(&forma, None::<i64>, &pokaz, wynik),
                PidAst::Liczba(pid) => zabijanie_pid(&forma, Some(*pid), &pokaz, wynik),
                PidAst::PozaZakresem => {}
            }
        } else if PY_POWLOKA.contains(&ostatnia)
            && call.has_delete
            && let Some(polecenie) = call.shell_delete.as_deref().filter(|s| !s.is_empty())
        {
            zagniezdzone_polecenie(polecenie, Jezyk::Powloka, cwd, dom, wynik, glebokosc);
        }
    }
    if drzewa == 0 && rmtree_slowo().is_match(kod) {
        wynik.push(Kasowanie {
            forma: "rmtree (Python)".to_owned(),
            rodzaj: "usun".to_owned(),
            sciezki: None,
            pokaz: "rmtree".to_owned(),
            rekurencyjne: true,
            wymuszone: true,
            pusto: false,
            uwaga: "rmtree albo removedirs pod inną nazwą, więc nie wiadomo, co skasuje".to_owned(),
            karta: String::new(),
        });
    }
}

fn tryb_zapisu(tryb: Option<&str>) -> bool {
    let Some(t) = tryb else {
        return false;
    };
    !t.is_empty() && t.chars().any(|c| matches!(c, 'w' | 'a' | 'x')) && !t.contains('+') && !t.contains('r')
}

fn sprawdz_kl(
    sciezka: Option<&str>,
    kto: &str,
    cwd: Option<&str>,
    dom: &str,
    mk: &Miejsca,
    wynik: &mut Vec<Odczyt>,
    nieznane: &mut bool,
) {
    let Some(sciezka) = sciezka else {
        *nieznane = true;
        return;
    };
    if let Some((miejsce, pokaz)) = kl_literal_poufny(sciezka, cwd, dom, mk) {
        wynik.push(Odczyt {
            program: kto.to_owned(),
            miejsce,
            pokaz,
        });
    }
}

fn kl_python_literaly(kod: &str, cwd: Option<&str>, dom: &str, mk: &Miejsca, wynik: &mut Vec<Odczyt>, prog: &str) {
    if !KL_OBCY_CZYTA.is_match(kod) {
        return;
    }
    for tekst in kl_literaly(kod) {
        if let Some((miejsce, pokaz)) = kl_literal_poufny(tekst, cwd, dom, mk) {
            wynik.push(Odczyt {
                program: prog.to_owned(),
                miejsce,
                pokaz,
            });
        }
    }
}

fn kl_python_fail_closed(kod: &str, cwd: Option<&str>, dom: &str, mk: &Miejsca, wynik: &mut Vec<Odczyt>, prog: &str) {
    let przed = wynik.len();
    kl_python_literaly(kod, cwd, dom, mk, wynik, prog);
    if wynik.len() == przed {
        wynik.push(Odczyt {
            program: prog.to_owned(),
            miejsce: "kod Pythona".to_owned(),
            pokaz: crate::kontekst::maskuj(kod).chars().take(80).collect(),
        });
    }
}

pub(crate) fn kl_python(
    kod: &str,
    cwd: Option<&str>,
    dom: &str,
    mk: &Miejsca,
    wynik: &mut Vec<Odczyt>,
    gl: usize,
    prog: &str,
) {
    let odpowiedz = match rozbierz_python(kod, cwd, dom) {
        Ok(Some(o)) => o,
        Ok(None) => {
            kl_python_literaly(kod, cwd, dom, mk, wynik, prog);
            return;
        }
        Err(()) => {
            kl_python_fail_closed(kod, cwd, dom, mk, wynik, prog);
            return;
        }
    };
    let mut nieznane = false;
    for call in &odpowiedz.calls {
        let ostatnia = call.last.as_str();
        let pelna = call.full.as_str();
        if ostatnia == "open"
            && (!call.attr
                || matches!(
                    pelna,
                    "io.open" | "codecs.open" | "os.open" | "builtins.open" | "gzip.open"
                ))
        {
            let tryb = if call.args.len() > 1 {
                call.args[1].as_deref()
            } else {
                call.kw.get("mode").and_then(|v| v.as_deref())
            };
            if !tryb_zapisu(tryb) {
                sprawdz_kl(
                    call.read.as_deref(),
                    &format!("{prog}: open"),
                    cwd,
                    dom,
                    mk,
                    wynik,
                    &mut nieznane,
                );
            }
        } else if call.attr && KL_PY_CZYTA.contains(&ostatnia) {
            sprawdz_kl(
                call.receiver.as_deref(),
                &format!("{prog}: {ostatnia}"),
                cwd,
                dom,
                mk,
                wynik,
                &mut nieznane,
            );
        } else if call.attr
            && ostatnia == "open"
            && !pelna.starts_with("os.")
            && !pelna.starts_with("io.")
            && !pelna.starts_with("codecs.")
        {
            let tryb = if !call.args.is_empty() {
                call.args[0].as_deref()
            } else {
                call.kw.get("mode").and_then(|v| v.as_deref())
            };
            if !tryb_zapisu(tryb) {
                sprawdz_kl(
                    call.receiver.as_deref(),
                    &format!("{prog}: Path.open"),
                    cwd,
                    dom,
                    mk,
                    wynik,
                    &mut nieznane,
                );
            }
        } else if KL_PY_KOPIUJE.contains(&ostatnia)
            && (pelna.starts_with("shutil.") || pelna.starts_with("copy") || pelna.starts_with("move"))
        {
            let cel = if call.args.len() > 1 {
                call.args[1].as_deref()
            } else {
                None
            };
            let r = cel
                .filter(|s| !s.is_empty())
                .and_then(|s| realna(s, cwd, true, Some(dom)));
            let w_sejfie = r.as_deref().filter(|s| !s.is_empty()).is_some_and(|s| mk.w_sejfie(s));
            if !w_sejfie {
                sprawdz_kl(
                    call.read.as_deref(),
                    &format!("{prog}: {ostatnia}"),
                    cwd,
                    dom,
                    mk,
                    wynik,
                    &mut nieznane,
                );
            }
        } else if KL_PY_CZYTA_PLIK.contains(&ostatnia) {
            if let Some(sciezka) = call.read.as_deref() {
                sprawdz_kl(
                    Some(sciezka),
                    &format!("{prog}: {ostatnia}"),
                    cwd,
                    dom,
                    mk,
                    wynik,
                    &mut nieznane,
                );
            }
        } else if PY_POWLOKA.contains(&ostatnia)
            && let Some(polecenie) = call.shell_read.as_deref().filter(|s| !s.is_empty())
        {
            kl_terminal(polecenie, cwd, dom, mk, wynik, gl + 1, false);
        }
    }
    if nieznane && !wynik.iter().any(|o| o.program.starts_with(prog)) {
        for tekst in &odpowiedz.strings {
            if (tekst.contains('\\') || tekst.contains('/') || tekst.starts_with('~'))
                && let Some((miejsce, pokaz)) = kl_literal_poufny(tekst, cwd, dom, mk)
            {
                wynik.push(Odczyt {
                    program: prog.to_owned(),
                    miejsce,
                    pokaz,
                });
                return;
            }
        }
    }
}

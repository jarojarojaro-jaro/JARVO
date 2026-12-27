//! Redakcja sekretów: `ochrona.utajnij`, `ochrona.utajnij_krok` i `ochrona.poufny_krok`
//! z pełnym `agent.redact.redact_sensitive_text(force=True)` Hermesa 1.0.8
//! (commit a6a705983d77be85fa50121eb5f7768f4f6c321d), bez Pythona i bez sieci.

use std::collections::HashSet;
use std::sync::LazyLock;

use fancy_regex::{Regex as FancyRegex, RegexBuilder as FancyRegexBuilder};
use jarvo_fundament::json::wartosc_cyfry;
use jarvo_fundament::wzor_py::{wzor_py, wzor_py_granice};
use jarvo_logika_komputera::infra_zasady;
use regex::{Captures, Regex};

/// Wzorzec z nawrotami w dwóch budżetach kroków. Domyślny milion kończył się na tekście od ok. 90 kB bez żadnego
/// sekretu i cała odpowiedź wracała jako `[redaction-unavailable]`; długi tekst dostaje więc większy budżet, a krótki
/// zostaje przy domyślnym, żeby złośliwy wiersz w kroku nie kosztował panelu pięćdziesiąt razy więcej.
struct Wzor {
    zwykly: FancyRegex,
    dlugi: FancyRegex,
}

const DLUGI_OD: usize = 64 * 1024;
const KROKI_DLUGIEGO: usize = 50_000_000;

impl Wzor {
    fn nowy(wzor: &str, bez_wielkosci_liter: bool) -> Self {
        let zbuduj = |kroki: Option<usize>| {
            let mut b = FancyRegexBuilder::new(wzor);
            b.case_insensitive(bez_wielkosci_liter);
            if let Some(k) = kroki {
                b.backtrack_limit(k);
            }
            b.build().expect("wzorzec redakcji")
        };
        Self {
            zwykly: zbuduj(None),
            dlugi: zbuduj(Some(KROKI_DLUGIEGO)),
        }
    }

    fn dla(&self, tekst: &str) -> &FancyRegex {
        if tekst.len() > DLUGI_OD {
            &self.dlugi
        } else {
            &self.zwykly
        }
    }
}

pub(crate) const UKRYTE: &str = "[ukryte]";
const REDACTED_KEY: &str = "[REDACTED PRIVATE KEY]";
pub(crate) const REDACTION_UNAVAILABLE: &str = "[redaction-unavailable]";

pub(crate) fn rozgrzej() {
    let _ = (
        sekrety_re(),
        bearer_re(),
        przypisanie_re(),
        haslo_w_adresie_re(),
        plik_poswiadczen_alt3_re(),
        ssh_wykluczenie_re(),
        cli_login_gate_re(),
    );
}

/// `ochrona.utajnij`: redakcja Hermesa (`force=True`), potem wzorce `SEKRETY` i numery kart.
pub(crate) fn utajnij(tekst: &str) -> String {
    if tekst.is_empty() {
        return String::new();
    }
    let po_hermesie = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hermes_redact_sensitive_text_force(tekst)
    })) {
        Ok(t) => t,
        Err(_) => return REDACTION_UNAVAILABLE.to_owned(),
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| utajnij_wzorce_ochrony(&po_hermesie))) {
        Ok(t) => t,
        Err(_) => REDACTION_UNAVAILABLE.to_owned(),
    }
}

/// `ochrona.poufny_krok`: czy tekst wskazuje plik z poświadczeniami.
pub(crate) fn poufny_krok(tekst: &str) -> bool {
    if tekst.is_empty() {
        return false;
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| poufny_krok_wewn(tekst))).unwrap_or(true)
}

/// `ochrona.utajnij_krok`: `utajnij` i wzorce nagłówków, przypisań oraz hasła w adresie.
pub(crate) fn utajnij_krok(tekst: &str) -> String {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut t = utajnij(tekst);
        t = zamien_od_granicy(bearer_re(), &t, |caps| {
            format!(
                "{}{}{UKRYTE}",
                caps.get(1).map(|m| m.as_str()).unwrap_or(""),
                caps.get(2).map(|m| m.as_str()).unwrap_or("")
            )
        });
        t = zamien_od_granicy(przypisanie_re(), &t, |caps| {
            let calosc = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let prefiks = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let wartosc = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            if wartosc.chars().any(|c| c.is_ascii_alphabetic()) {
                format!("{prefiks}{UKRYTE}")
            } else {
                calosc.to_owned()
            }
        });
        t = zamien_od_granicy(haslo_w_adresie_re(), &t, |caps| {
            format!(
                "{}{UKRYTE}{}",
                caps.get(1).map(|m| m.as_str()).unwrap_or(""),
                caps.get(2).map(|m| m.as_str()).unwrap_or("")
            )
        });
        t
    }))
    .unwrap_or_else(|_| REDACTION_UNAVAILABLE.to_owned())
}

fn utajnij_wzorce_ochrony(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut ostatni = 0usize;
    if sekrety_szybkie_re().is_match(tekst) {
        for m in sekrety_re().dla(tekst).find_iter(tekst) {
            let m = m.expect("redakcja: błąd wzorca SEKRETY");
            if m.start() < ostatni {
                continue;
            }
            wynik.push_str(&tekst[ostatni..m.start()]);
            wynik.push_str(UKRYTE);
            if m.as_str().ends_with('\n') {
                wynik.push('\n');
            }
            ostatni = m.end();
        }
    }
    wynik.push_str(&tekst[ostatni..]);
    let cyfry = wynik.chars().filter(|z| wartosc_cyfry(*z).is_some());
    if cyfry.take(13).count() == 13 {
        for numer in infra_zasady::numery_kart(&wynik) {
            wynik = wynik.replace(&numer, UKRYTE);
        }
    }
    wynik
}

/// Szybki filtr przed `sekrety_re`: te same wzorce bez granic `\b` (nadzbiór dopasowań), więc brak trafienia
/// pozwala pominąć wolniejsze `fancy_regex` bez zmiany wyniku.
fn sekrety_szybkie_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let wzor = infra_zasady::WZORY_SEKRETOW
            .iter()
            .map(|w| {
                if w.contains(r"[\s\S]") {
                    (*w).to_owned()
                } else {
                    wzor_py(w).replace(r"\b", "")
                }
            })
            .collect::<Vec<_>>()
            .join("|")
            .replacen("|$)", r"|(?:\n?\z))", 1);
        Regex::new(&wzor).expect("wzorzec SEKRETY szybki")
    });
    &RE
}

fn sekrety_re() -> &'static Wzor {
    static RE: LazyLock<Wzor> = LazyLock::new(|| {
        let wzor = infra_zasady::WZORY_SEKRETOW
            .iter()
            .map(|w| {
                if w.contains(r"[\s\S]") {
                    (*w).to_owned()
                } else {
                    wzor_py_granice(w)
                }
            })
            .collect::<Vec<_>>()
            .join("|")
            .replacen("|$)", r"|(?:\n?\z))", 1);
        Wzor::nowy(&wzor, false)
    });
    &RE
}

// Trzy wzorce kroku są liniowe (`regex`), a granicę słowa z ich początku sprawdza `zamien_od_granicy`: z `\b` jako
// spojrzeniem w tył silnik z nawrotami szedł kwadratowo po każdym ciągu liter z kreskami i kropkami (adres, lista
// plików) i tekst bez sekretu wracał jako `[redaction-unavailable]`.
fn bearer_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(r"(?i)(bearer|basic)(\s+)[A-Za-z0-9._~+/-]{8,}=*")).expect("wzorzec Bearer")
    });
    &RE
}

fn przypisanie_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r#"(?i)([A-Za-z0-9_.-]*(?:api[_-]?key|secret|token|passw(?:or)?d|pwd|credential|private[_-]?key|access[_-]?key)[A-Za-z0-9_.-]*["']?\s*[:=]\s*["']?)([^\s"',;}]{4,})"#,
        ))
        .expect("wzorzec przypisania sekretu")
    });
    &RE
}

fn haslo_w_adresie_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(r"(?i)([a-z][a-z0-9+.-]*://[^:/\s@]+:)[^@/\s]+(@)")).expect("wzorzec hasła w adresie")
    });
    &RE
}

/// Granica słowa jak pythonowe `\b` w miejscu `pos`.
fn granica_slowa(tekst: &str, pos: usize) -> bool {
    let przed = prev_char(tekst, pos).is_some_and(py_is_word);
    let po = tekst[pos..].chars().next().is_some_and(py_is_word);
    przed != po
}

/// Zamienia trafienia wzorca, które zaczynają się na granicy słowa (wzorzec Pythona miał `\b` na początku).
fn zamien_od_granicy(wzor: &Regex, tekst: &str, mut zamiana: impl FnMut(&Captures<'_>) -> String) -> String {
    let mut out = String::with_capacity(tekst.len());
    let (mut ostatni, mut od) = (0usize, 0usize);
    while od <= tekst.len() {
        let Some(caps) = wzor.captures_at(tekst, od) else { break };
        let Some(m) = caps.get(0) else { break };
        if !granica_slowa(tekst, m.start()) {
            // trafienie ze środka słowa: następne może zacząć się dopiero na najbliższej granicy
            od = next_char_boundary(tekst, m.start());
            while od < tekst.len() && !granica_slowa(tekst, od) {
                od = next_char_boundary(tekst, od);
            }
            if od >= tekst.len() {
                break;
            }
            continue;
        }
        out.push_str(&tekst[ostatni..m.start()]);
        out.push_str(&zamiana(&caps));
        ostatni = m.end();
        od = if m.end() > m.start() { m.end() } else { m.end() + 1 };
    }
    out.push_str(&tekst[ostatni..]);
    out
}

fn poufny_krok_wewn(tekst: &str) -> bool {
    plik_poswiadczen_alt1_re().is_match(tekst)
        || plik_poswiadczen_alt2_re().is_match(tekst)
        || plik_poswiadczen_alt3_re().is_match(tekst).unwrap_or(true)
        || ma_ssh_bez_wykluczenia(tekst)
}

fn plik_poswiadczen_alt1_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r#"(?:^|[\s/"'=:(<])(?:[\w.-]*\.env|\.env(?:\.[\w-]+)?|\.envrc|auth\.json|[\w.-]+\.token|body_token|adbkey|state\.db(?:-wal|-shm)?|[\w.-]+\.(?:keystore|jks|p12|pfx|sekret|klucz)|[\w.-]+-token|id_(?:rsa|ed25519|ecdsa|dsa))(?:\z|[\s"';|)&>,])"#,
        ))
        .expect("wzorzec plikow poswiadczen 1")
    });
    &RE
}

fn plik_poswiadczen_alt2_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r#"/(?:[\w.-]+\.(?:pem|key)|(?:[\w.-]*[._-])?credentials(?:\.\w+)?|\.netrc|\.git-credentials|\.pypirc|Cookies|Login Data(?: For Account)?|Web Data|Local State)(?:\z|[\s"';|)&>,])"#,
        ))
        .expect("wzorzec plikow poswiadczen 2")
    });
    &RE
}

fn plik_poswiadczen_alt3_re() -> &'static FancyRegex {
    static RE: LazyLock<FancyRegex> = LazyLock::new(|| {
        FancyRegex::new(&wzor_py_granice(
            r"\.secrets/|\.config/gh/|deploy3/|\.vnc/|\.agy-konta/|\.local/share/keyrings/|\.gnupg/|/proc/[^/\s]+/environ\b",
        ))
        .expect("wzorzec plikow poswiadczen 3")
    });
    &RE
}

fn ssh_po_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.ssh/").expect("wzorzec .ssh/"));
    &RE
}

fn ssh_wykluczenie_re() -> &'static FancyRegex {
    static RE: LazyLock<FancyRegex> = LazyLock::new(|| {
        FancyRegex::new(&wzor_py_granice(r"^(?:config\b|[\w.-]+\.pub\b)")).expect("wzorzec wykluczenia .ssh")
    });
    &RE
}

fn ma_ssh_bez_wykluczenia(tekst: &str) -> bool {
    for m in ssh_po_re().find_iter(tekst) {
        let reszta = &tekst[m.end()..];
        if !ssh_wykluczenie_re().is_match(reszta).unwrap_or(false) {
            return true;
        }
    }
    false
}

// --------------------------------------------------------------------------- pomocnicze

fn py_is_space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

fn py_is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn py_is_alpha(c: char) -> bool {
    c.is_alphabetic()
}

fn py_is_upper(c: char) -> bool {
    c.is_uppercase()
}

fn py_is_lower(c: char) -> bool {
    c.is_lowercase()
}

fn casefold(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            'ß' | 'ẞ' => out.push_str("ss"),
            'ς' => out.push('σ'),
            'ſ' => out.push('s'),
            'ﬀ' => out.push_str("ff"),
            'ﬁ' => out.push_str("fi"),
            'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"),
            'ﬄ' => out.push_str("ffl"),
            'ﬅ' | 'ﬆ' => out.push_str("st"),
            _ => out.extend(c.to_lowercase()),
        }
    }
    out
}

fn next_char_boundary(s: &str, pos: usize) -> usize {
    if pos >= s.len() {
        return s.len();
    }
    pos + s[pos..].chars().next().map(|c| c.len_utf8()).unwrap_or(1)
}

fn prev_char(s: &str, pos: usize) -> Option<char> {
    s[..pos].chars().next_back()
}

fn replace_scanning<F>(text: &str, mut try_at: F) -> String
where
    F: FnMut(&str, usize) -> Option<(usize, String)>,
{
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut pos = 0usize;
    while pos < text.len() {
        if let Some((match_end, replacement)) = try_at(text, pos)
            && match_end > pos
        {
            out.push_str(&text[cursor..pos]);
            out.push_str(&replacement);
            cursor = match_end;
            pos = match_end;
            continue;
        }
        pos = next_char_boundary(text, pos);
    }
    out.push_str(&text[cursor..]);
    out
}

fn starts_with_ignore_ascii_case(s: &str, wzor: &str) -> bool {
    s.len() >= wzor.len() && s.as_bytes()[..wzor.len()].eq_ignore_ascii_case(wzor.as_bytes())
}

fn find_ignore_ascii_case(s: &str, wzor: &str) -> Option<usize> {
    if wzor.is_empty() {
        return Some(0);
    }
    let hay = s.as_bytes();
    let needle = wzor.as_bytes();
    if needle.len() > hay.len() {
        return None;
    }
    for i in 0..=hay.len() - needle.len() {
        if hay[i..i + needle.len()].eq_ignore_ascii_case(needle) {
            return Some(i);
        }
    }
    None
}

fn byte_to_char_idx(starts: &[usize], byte: usize) -> usize {
    starts.partition_point(|&b| b < byte)
}

fn push_chars(out: &mut String, chars: &[char]) {
    for c in chars {
        out.push(*c);
    }
}

fn is_py_digit_str(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| wartosc_cyfry(c).is_some())
}

// --------------------------------------------------------------------------- wzorce wspólne

fn env_lookup_value_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:os\.(?:getenv|environ)|process\.env|\$ENV\{)").expect("env lookup"));
    &RE
}

fn env_lookup_value(value: &str) -> bool {
    env_lookup_value_re().is_match(value)
}

fn shell_var_ref_pattern() -> &'static str {
    r"\$(?:\{[A-Za-z_]\w*[^}]*\}|[A-Za-z_]\w*)"
}

fn shell_var_ref_full_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(&format!(r"\A(?:{})\z", shell_var_ref_pattern()))).expect("shell var ref")
    });
    &RE
}

fn dsn_placeholder_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\A(?:<(?:[a-z][a-z_ -]*|[A-Z][A-Z_ -]*)>|\$\{?[A-Z_][A-Z0-9_]*\}?|%[A-Z_][A-Z0-9_]*%)\z")
            .expect("dsn placeholder")
    });
    &RE
}

fn dsn_placeholder_fullmatch(value: &str) -> bool {
    dsn_placeholder_re().is_match(value)
}

fn is_userinfo_placeholder(password: &str) -> bool {
    (password.starts_with('{') && password.ends_with('}'))
        || dsn_placeholder_fullmatch(password)
        || matches!(
            casefold(password).as_str(),
            "password" | "passwd" | "pass" | "pw" | "pwd" | "secret" | "token"
        )
}

fn password_key_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)passwd|password|pass|pw").expect("password key"));
    &RE
}

fn password_word_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)passwd|password").expect("password word"));
    &RE
}

fn key_keyword_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)(?:api|auth|access|refresh|session|secret)[ _.\\-]?(?:key|token)|token|secret|passwd|password|pass|pw|credential|auth|key",
        )
        .expect("key keyword")
    });
    &RE
}

fn strong_key_keyword_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)(?:api|auth|access|refresh|session|id|bearer)[ _.\\-]?(?:key|token)|key[ _.\\-]?material|secret|passwd|password|pass|pw|credential|auth|bearer",
        )
        .expect("strong key keyword")
    });
    &RE
}

fn glued_credential_env_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\A(?:PGPASSWORD|MYSQL_PWD|SSHPASS)\z").expect("glued credential"));
    &RE
}

fn yaml_cfg_names() -> &'static str {
    r"(?:api[ _.-]?key|token|secret|passwd|password|credential|client[ _.-]?key[ _.-]?data|(?:private|signing|encryption|master|hmac)[ _.-]?key)"
}

fn yaml_cfg_word_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("(?i){}", yaml_cfg_names())).expect("yaml cfg word"));
    &RE
}

fn secret_cfg_names() -> &'static str {
    r"(?:api[ _.-]?key|token|secret|passwd|password|credential|auth)"
}

fn cfg_secret_word_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("(?i){}", secret_cfg_names())).expect("cfg secret word"));
    &RE
}

fn config_placeholder_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\A(?:<[a-z]+(?:[ _-][a-z]+)+>|<(?:key|token|secret|password|value)>|true|false|yes|no|null|none|default)\z")
            .expect("config placeholder")
    });
    &RE
}

fn path_or_var_value_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(&format!(
            r"\A(?:{}|\$\(|~|/)(?:[\w./:-]|{})(?:\n)?\z",
            shell_var_ref_pattern(),
            shell_var_ref_pattern()
        )))
        .expect("path or var value")
    });
    &RE
}

fn opaque_path_segment(s: &str) -> bool {
    let mut len = 0usize;
    let mut has_lower = false;
    let mut has_upper = false;
    let mut has_digit = false;
    for c in s.chars() {
        if c == '.' {
            return false;
        }
        len += 1;
        if c.is_ascii_lowercase() {
            has_lower = true;
        } else if c.is_ascii_uppercase() {
            has_upper = true;
        } else if c.is_ascii_digit() {
            has_digit = true;
        }
    }
    len >= 16 && has_lower && has_upper && has_digit
}

fn is_word_start(chars: &[char], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let prev = chars[i - 1];
    let cur = chars[i];
    if !py_is_alpha(prev) || (py_is_upper(cur) && py_is_lower(prev)) {
        return true;
    }
    py_is_upper(cur) && py_is_upper(prev) && i + 1 < chars.len() && py_is_lower(chars[i + 1])
}

fn is_word_end(chars: &[char], j: usize, allow_plural: bool) -> bool {
    if j >= chars.len() {
        return true;
    }
    let cur = chars[j];
    if !py_is_alpha(cur) || (py_is_upper(cur) && py_is_lower(chars[j - 1])) {
        return true;
    }
    allow_plural && (cur == 's' || cur == 'S') && is_word_end(chars, j + 1, false)
}

fn has_word_bounded_keyword(key: &str, re: &Regex) -> bool {
    let chars: Vec<char> = key.chars().collect();
    for m in re.find_iter(key) {
        let start = key[..m.start()].chars().count();
        let end = start + m.as_str().chars().count();
        if start < chars.len() && end <= chars.len() && is_word_start(&chars, start) && is_word_end(&chars, end, true) {
            return true;
        }
    }
    false
}

fn has_password_keyword(key: &str) -> bool {
    let chars: Vec<char> = key.chars().collect();
    for m in password_word_re().find_iter(key) {
        let start = key[..m.start()].chars().count();
        let end = start + m.as_str().chars().count();
        if start < chars.len() && end <= chars.len() && is_word_end(&chars, end, true) {
            return true;
        }
    }
    false
}

fn is_glued_credential_env(key: &str) -> bool {
    glued_credential_env_re().is_match(key.trim_matches(|c| c == '"' || c == '\''))
}

fn key_has_secret_keyword(key: &str) -> bool {
    has_word_bounded_keyword(key, key_keyword_re()) || has_password_keyword(key) || is_glued_credential_env(key)
}

fn looks_like_opaque_credential(value: &str) -> bool {
    if value == "***" || value.starts_with("«redacted:") {
        return true;
    }
    let len = value.chars().count();
    if len >= 16 && value.chars().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    if len >= 20
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '+' | '=' | '-'))
    {
        return true;
    }
    if len < 12 {
        return false;
    }
    let mut rodzaje = 0;
    if value.chars().any(|c| c.is_ascii_lowercase()) {
        rodzaje += 1;
    }
    if value.chars().any(|c| c.is_ascii_uppercase()) {
        rodzaje += 1;
    }
    if value.chars().any(|c| c.is_ascii_digit()) {
        rodzaje += 1;
    }
    rodzaje >= 2
}

fn key_name_words(key: &str) -> Vec<String> {
    let mut spaced = String::new();
    let mut prev: Option<char> = None;
    for c in key.chars() {
        if let Some(p) = prev
            && (p.is_ascii_lowercase() || p.is_ascii_digit())
            && c.is_ascii_uppercase()
        {
            spaced.push('_');
        }
        spaced.push(c);
        prev = Some(c);
    }
    spaced
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect()
}

fn is_qualified_key_name(key: &str) -> bool {
    let words = key_name_words(key);
    if words.len() < 2 || words.last().map(String::as_str) != Some("key") {
        return false;
    }
    words[..words.len() - 1].iter().any(|w| {
        matches!(
            w.as_str(),
            "secret" | "private" | "signing" | "encryption" | "encrypt" | "master" | "hmac" | "symmetric" | "access"
        )
    })
}

const PYTHON_REPR_SECRET_KEYS: &[&str] = &[
    "access_token",
    "refresh_token",
    "id_token",
    "auth_token",
    "token",
    "api_key",
    "apikey",
    "client_secret",
    "secret",
    "password",
    "passwd",
    "private_key",
    "credential",
    "credentials",
    "authorization",
    "bearer",
    "secret_value",
    "raw_secret",
    "secret_input",
    "key_material",
];

const PYTHON_REPR_ENV_SUFFIXES: &[&str] = &[
    "_API_KEY",
    "_TOKEN",
    "_SECRET",
    "_PASSWORD",
    "_PASSWD",
    "_CREDENTIAL",
    "_CREDENTIALS",
];

const PYTHON_REPR_CREDENTIAL_SUFFIXES: &[&str] = &[
    "apikey",
    "api_key",
    "token",
    "secret",
    "password",
    "passwd",
    "credential",
    "credentials",
];

fn is_python_repr_secret_key(key: &str) -> bool {
    let folded = casefold(key);
    if PYTHON_REPR_SECRET_KEYS.contains(&folded.as_str()) {
        return true;
    }
    let is_upper = key.chars().any(|c| c.is_uppercase()) && !key.chars().any(|c| c.is_lowercase());
    if is_upper && PYTHON_REPR_ENV_SUFFIXES.iter().any(|s| key.ends_with(s)) {
        return true;
    }
    if PYTHON_REPR_CREDENTIAL_SUFFIXES.iter().any(|s| folded.ends_with(s)) {
        return true;
    }
    is_qualified_key_name(key)
}

fn strip_json_value_suffix(key: &str) -> String {
    for suf in ["value", "Value", "VALUE"] {
        if key.ends_with(suf) {
            let base_len = key.len() - suf.len();
            let base = &key[..base_len];
            if let Some(last) = base.chars().next_back()
                && matches!(last, '_' | '.' | '-')
            {
                let cut = base_len - last.len_utf8();
                return key[..cut].to_owned();
            }
            return base.to_owned();
        }
    }
    key.to_owned()
}

fn json_key_names() -> &'static str {
    r"(?:api_?[Kk]ey|token|secret|password|pgpassword|mysql_pwd|sshpass|access_token|refresh_token|auth_token|bearer|secret_value|raw_secret|secret_input|key_material|client[_.-]?key[_.-]?data|[\w.-]*(?:secret|private|signing|encryption|encrypt|master|hmac|symmetric|access)[_.-]?(?:key|Key|KEY))"
}

fn json_key_names_full_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(&format!(r"(?i)\A(?:{})\z", json_key_names()))).expect("json key names full")
    });
    &RE
}

fn is_numeric_secret_key(key: &str) -> bool {
    json_key_names_full_re().is_match(key) || is_python_repr_secret_key(&strip_json_value_suffix(key))
}

fn should_redact_assignment(key: &str, value: &str, check_keyword: bool) -> bool {
    if env_lookup_value(value) {
        return false;
    }
    if value == "***" || value.starts_with("«redacted") {
        return false;
    }
    if matches!(
        value.to_lowercase().as_str(),
        "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "none"
    ) {
        return false;
    }
    if check_keyword && !key_has_secret_keyword(key) {
        return false;
    }
    let password_key = has_word_bounded_keyword(key, password_key_re()) || has_password_keyword(key);
    if path_or_var_value_re().is_match(value) && !password_key {
        let starts_dollar = value.starts_with('$');
        let ma_opak = value.split('/').any(opaque_path_segment);
        if starts_dollar || !ma_opak {
            return false;
        }
    }
    password_key
        || has_word_bounded_keyword(key, strong_key_keyword_re())
        || is_glued_credential_env(key)
        || (is_qualified_key_name(key) && !config_placeholder_re().is_match(value))
        || looks_like_opaque_credential(value)
}

fn is_redaction_marker(full: &str, value_end: usize, value: &str) -> bool {
    if value == "[REDACTED" {
        return full[value_end..].starts_with(" PRIVATE KEY]");
    }
    redaction_marker_re().is_match(value)
}

fn redaction_marker_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r"\A(?:\*{3}|«redacted(?::[^»\s]*|-secret)»|\[REDACTED(?: PRIVATE KEY\])?)\z",
        ))
        .expect("redaction marker")
    });
    &RE
}

// --------------------------------------------------------------------------- Hermes: początek

fn hermes_redact_sensitive_text_force(tekst: &str) -> String {
    // `redact_sensitive_text(force=True)` ma puste rejestry vault/secret-source,
    // bo ten moduł nie ma rejestracji wartości dokładnych.
    let mut text = tekst.to_owned();
    text = redact_private_key_blocks(&text);
    if has_known_prefix_substring(&text) {
        text = mask_control_split_tokens(&text);
        text = mask_prefix_matches(&text);
    }
    if text.contains('.') {
        text = redact_zhipu(&text);
        text = redact_discord_tokens(&text);
    }
    text = redact_assignments(&text);
    text = redact_cli_secrets(&text);
    text = redact_labelled_fields(&text);
    if text.contains('=') && text.contains(':') {
        text = redact_basic_pairs(&text);
    }
    text = redact_authorization_headers(&text);
    if text.contains(':') {
        text = redact_header_credentials(&text);
        text = redact_telegram_tokens(&text);
    }
    if text.contains("://") {
        text = redact_url_credentials(&text);
    }
    if text.contains("//") {
        text = redact_network_path_userinfo(&text);
    }
    if kv_connstr_gate_re().is_match(&text) {
        text = redact_kv_connection_strings(&text);
    }
    if text.contains("eyJ") {
        text = jwt_re()
            .replace_all(&text, |caps: &Captures| {
                mask_token(caps.get(0).map(|m| m.as_str()).unwrap_or(""))
            })
            .into_owned();
    }
    if text.contains("hermes-session=") || text.contains("/webapp/launch#") {
        text = redact_webapp_links(&text);
    }
    if text.contains('&') && text.contains('=') {
        text = redact_form_body(&text);
    }
    if text.contains('+') {
        text = redact_phone_numbers(&text);
    }
    text
}

// --------------------------------------------------------------------------- maskowanie

fn mask_token(token: &str) -> String {
    if token.is_empty() {
        return "***".to_owned();
    }
    mask_secret(token, 6, 4, 18)
}

fn mask_secret(value: &str, head: usize, tail: usize, floor: usize) -> String {
    let czysty: String = value
        .chars()
        .filter(|c| {
            !matches!(
                *c,
                '\u{0}'..='\u{1f}'
                    | '\u{7f}'
                    | '\u{80}'..='\u{9f}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2060}'..='\u{2064}'
            )
        })
        .collect();
    if czysty.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = czysty.chars().collect();
    if chars.len() < floor {
        return "***".to_owned();
    }
    let mut out = String::new();
    for c in &chars[..head] {
        out.push(*c);
    }
    out.push_str("...");
    for c in &chars[chars.len() - tail..] {
        out.push(*c);
    }
    out
}

// --------------------------------------------------------------------------- klucze prywatne

fn private_key_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"-----BEGIN[A-Z ]*PRIVATE KEY-----[\s\S]*?-----END[A-Z ]*PRIVATE KEY-----").expect("private key")
    });
    &RE
}

fn pgp_private_key_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"-----BEGIN PGP PRIVATE KEY BLOCK-----[\s\S]*?-----END PGP PRIVATE KEY BLOCK-----")
            .expect("pgp private key")
    });
    &RE
}

fn b64_pem_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"LS0tLS1CRUdJTi[A-Za-z0-9+/=]{60,}").expect("b64 pem"));
    &RE
}

fn age_secret_key_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"AGE-SECRET-KEY-1[0-9A-Z]{20,}").expect("age key"));
    &RE
}

fn private_key_armor_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"-----(BEGIN|END)[A-Z ]*PRIVATE KEY-----").expect("private key armor"));
    &RE
}

fn redact_private_key_blocks(text: &str) -> String {
    let mut text = text.to_owned();
    if text.contains("-----BEGIN") && text.contains("-----END") {
        text = private_key_re().replace_all(&text, REDACTED_KEY).into_owned();
    }
    if text.contains("PRIVATE KEY-----") {
        text = redact_partial_private_keys(&text);
    }
    if text.contains("LS0tLS1CRUdJTi") {
        text = b64_pem_re()
            .replace_all(&text, |caps: &Captures| {
                let m = caps.get(0).map(|m| m.as_str()).unwrap_or("");
                if is_b64_pem_key(m) {
                    REDACTED_KEY.to_owned()
                } else {
                    m.to_owned()
                }
            })
            .into_owned();
    }
    if text.contains("END PGP PRIVATE KEY BLOCK") {
        text = pgp_private_key_re().replace_all(&text, REDACTED_KEY).into_owned();
    }
    if text.contains("Private-Lines:") {
        text = redact_putty_private_lines(&text);
    }
    if text.contains("AGE-SECRET-KEY-1") {
        text = age_secret_key_re().replace_all(&text, REDACTED_KEY).into_owned();
    }
    text
}

fn pem_body_fullmatch(line: &str) -> bool {
    let core = line.trim_matches(|c| c == ' ' || c == '\t');
    if core.len() < 16 {
        return false;
    }
    if !core
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
    {
        return false;
    }
    !core.chars().all(|c| c.is_ascii_hexdigit())
}

fn pem_trailer_fullmatch(line: &str) -> bool {
    let core = line.trim_matches(|c| c == ' ' || c == '\t');
    if core == "=" || core == "==" {
        return true;
    }
    let mut base_len = 0usize;
    let mut pad_len = 0usize;
    let mut w_pad = false;
    for c in core.chars() {
        if c == '=' {
            w_pad = true;
            pad_len += 1;
        } else if w_pad {
            return false;
        } else {
            if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '/')) {
                return false;
            }
            base_len += 1;
        }
    }
    (1..=15).contains(&base_len) && pad_len <= 2
}

fn redact_partial_private_keys(text: &str) -> String {
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    let mut drop: HashSet<usize> = HashSet::new();
    for i in 0..lines.len() {
        let armor = {
            let line = lines[i].clone();
            private_key_armor_re()
                .captures(&line)
                .map(|caps| caps.get(1).map(|m| m.as_str().to_owned()).unwrap_or_default())
        };
        let Some(rodzaj) = armor else { continue };
        let step: i64 = if rodzaj == "BEGIN" { 1 } else { -1 };
        let mut j: i64 = i as i64 + step;
        if step < 0 && j > 0 {
            let ju = j as usize;
            if ju < lines.len()
                && pem_trailer_fullmatch(lines[ju].trim_end_matches('\r'))
                && ju > 0
                && pem_body_fullmatch(lines[ju - 1].trim_end_matches('\r'))
            {
                drop.insert(ju);
                j -= 1;
            }
        }
        while j >= 0 {
            let ju = j as usize;
            if ju >= lines.len() || drop.contains(&ju) || !pem_body_fullmatch(lines[ju].trim_end_matches('\r')) {
                break;
            }
            drop.insert(ju);
            j += step;
        }
        if step > 0 && (i as i64) + 1 < j && (j as usize) < lines.len() {
            let ju = j as usize;
            if pem_trailer_fullmatch(lines[ju].trim_end_matches('\r'))
                && lines[ju].trim_end_matches(py_is_space).ends_with('=')
            {
                drop.insert(ju);
            }
        }
        if j != i as i64 + step {
            lines[i] = REDACTED_KEY.to_owned();
        }
    }
    if drop.is_empty() {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut first = true;
    for (i, line) in lines.iter().enumerate() {
        if drop.contains(&i) {
            continue;
        }
        if !first {
            out.push('\n');
        }
        out.push_str(line);
        first = false;
    }
    out
}

fn b64_decode_bytes(s: &str, url_safe: bool) -> Option<Vec<u8>> {
    // base64.b64decode(s, validate=False) for an input already padded to a
    // multiple of four: data characters are decoded in order, '=' is ignored
    // inside the data stream, and the trailing padding must be long enough for
    // the data-character count (excess padding is accepted).
    let bytes = s.as_bytes();
    let mut end = bytes.len();
    let mut trailing_pad = 0usize;
    while end > 0 && bytes[end - 1] == b'=' {
        end -= 1;
        trailing_pad += 1;
    }
    let mut vals: Vec<u8> = Vec::new();
    for ch in s.chars() {
        let v = match ch {
            'A'..='Z' => ch as u8 - b'A',
            'a'..='z' => ch as u8 - b'a' + 26,
            '0'..='9' => ch as u8 - b'0' + 52,
            '+' => 62,
            '/' => 63,
            '-' if url_safe => 62,
            '_' if url_safe => 63,
            '=' => continue,
            _ => continue,
        };
        vals.push(v);
    }
    let n = vals.len();
    let rem = n % 4;
    if rem == 1 {
        return None;
    }
    let need = (4 - rem) % 4;
    if trailing_pad < need {
        return None;
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 4 <= n {
        let x = (vals[i] as u32) << 18 | (vals[i + 1] as u32) << 12 | (vals[i + 2] as u32) << 6 | vals[i + 3] as u32;
        out.push(((x >> 16) & 0xff) as u8);
        out.push(((x >> 8) & 0xff) as u8);
        out.push((x & 0xff) as u8);
        i += 4;
    }
    if rem == 2 {
        let x = (vals[i] as u32) << 18 | (vals[i + 1] as u32) << 12;
        out.push(((x >> 16) & 0xff) as u8);
    } else if rem == 3 {
        let x = (vals[i] as u32) << 18 | (vals[i + 1] as u32) << 12 | (vals[i + 2] as u32) << 6;
        out.push(((x >> 16) & 0xff) as u8);
        out.push(((x >> 8) & 0xff) as u8);
    }
    Some(out)
}

fn is_b64_pem_key(blob: &str) -> bool {
    let pad = (4 - blob.len() % 4) % 4;
    let padded = format!("{}{}", blob, "=".repeat(pad));
    let Some(decoded) = b64_decode_bytes(&padded, false) else {
        return false;
    };
    let krotki = &decoded[..decoded.len().min(64)];
    if !krotki.starts_with(b"-----BEGIN") {
        return false;
    }
    krotki.windows(b"PRIVATE KEY".len()).any(|w| w == &b"PRIVATE KEY"[..])
}

fn match_ppk_eol(s: &str, pos: usize) -> Option<(usize, &'static str)> {
    let rest = &s[pos..];
    if rest.starts_with("\r\n") {
        return Some((pos + 2, "\r\n"));
    }
    if rest.starts_with('\n') {
        return Some((pos + 1, "\n"));
    }
    if rest.starts_with("\\r\\n") {
        return Some((pos + 4, "\\r\\n"));
    }
    if rest.starts_with("\\n") {
        return Some((pos + 2, "\\n"));
    }
    None
}

fn redact_putty_private_lines(text: &str) -> String {
    replace_scanning(text, |s, start| {
        if !s[start..].starts_with("Private-Lines:") {
            return None;
        }
        if let Some(prev) = prev_char(s, start)
            && (py_is_word(prev) || prev == '-')
        {
            return None;
        }
        let mut pos = start + "Private-Lines:".len();
        while pos < s.len() {
            let c = s[pos..].chars().next().unwrap();
            if c == ' ' || c == '\t' {
                pos += c.len_utf8();
            } else {
                break;
            }
        }
        let digits_start = pos;
        while pos < s.len() && s[pos..].chars().next().unwrap().is_ascii_digit() {
            pos += 1;
        }
        if pos == digits_start {
            return None;
        }
        while pos < s.len() {
            let c = s[pos..].chars().next().unwrap();
            if c == ' ' || c == '\t' {
                pos += c.len_utf8();
            } else {
                break;
            }
        }
        let (header_end, eol) = match_ppk_eol(s, pos)?;
        let header = s[start..header_end].to_owned();
        let mut body_pos = header_end;
        let mut count = 0usize;
        loop {
            let iter_start = body_pos;
            let mut p = body_pos;
            while p < s.len() {
                let c = s[p..].chars().next().unwrap();
                if c == ' ' || c == '\t' {
                    p += c.len_utf8();
                } else {
                    break;
                }
            }
            let after_ws = p;
            let mut gutter_tried = false;
            let mut p_try = after_ws;
            // opcjonalny gutter [0-9]+[|:\t][ \t]*
            let mut gutter_ok = false;
            let g_start = p_try;
            while p_try < s.len() && s[p_try..].chars().next().unwrap().is_ascii_digit() {
                p_try += 1;
            }
            if p_try > g_start && p_try < s.len() {
                let c = s[p_try..].chars().next().unwrap();
                if c == '|' || c == ':' || c == '\t' {
                    p_try += c.len_utf8();
                    while p_try < s.len() {
                        let c2 = s[p_try..].chars().next().unwrap();
                        if c2 == ' ' || c2 == '\t' {
                            p_try += c2.len_utf8();
                        } else {
                            break;
                        }
                    }
                    gutter_ok = true;
                }
            }
            let mut body_ok = false;
            let mut candidate = after_ws;
            if gutter_ok {
                let body_start = p_try;
                let mut q = p_try;
                let mut len = 0usize;
                while q < s.len() {
                    let c = s[q..].chars().next().unwrap();
                    if c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=') {
                        len += 1;
                        q += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if len >= 16 {
                    candidate = q;
                    body_ok = true;
                } else {
                    let _ = body_start;
                }
            }
            if !body_ok {
                gutter_tried = true;
                let body_start = after_ws;
                let mut q = body_start;
                let mut len = 0usize;
                while q < s.len() {
                    let c = s[q..].chars().next().unwrap();
                    if c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=') {
                        len += 1;
                        q += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if len >= 16 {
                    candidate = q;
                    body_ok = true;
                }
            }
            let _ = gutter_tried;
            if !body_ok {
                body_pos = iter_start;
                break;
            }
            let mut q = candidate;
            while q < s.len() {
                let c = s[q..].chars().next().unwrap();
                if c == ' ' || c == '\t' {
                    q += c.len_utf8();
                } else {
                    break;
                }
            }
            if let Some((eol_end, _)) = match_ppk_eol(s, q) {
                q = eol_end;
            }
            body_pos = q;
            count += 1;
        }
        if count == 0 {
            return None;
        }
        Some((body_pos, format!("{header}{REDACTED_KEY}{eol}")))
    })
}

// --------------------------------------------------------------------------- prefiksy

const GENERIC_SK_PATTERN: &str = r"sk-[A-Za-z0-9_-](?:\.?[A-Za-z0-9_-]){9,}";
const SG_PATTERN_INDEX: usize = 24;

const PREFIX_PATTERNS: &[&str] = &[
    GENERIC_SK_PATTERN,
    r"ctx7sk-[A-Za-z0-9_-]{10,}",
    r"ghp_[A-Za-z0-9]{10,}",
    r"github_pat_[A-Za-z0-9_]{10,}",
    r"gho_[A-Za-z0-9]{10,}",
    r"ghu_[A-Za-z0-9]{10,}",
    r"ghs_[A-Za-z0-9]{10,}",
    r"ghr_[A-Za-z0-9]{10,}",
    r"xapp-\d+-[A-Za-z0-9-]{10,}",
    r"xox[baprs]-[A-Za-z0-9-]{10,}",
    r"AIza[A-Za-z0-9_-]{30,}",
    r"GOCSPX-[A-Za-z0-9_-]{8,}",
    r"ya29\.(?:[a-z]\.)?[A-Za-z0-9_-]{20,}",
    r"AQ\.[A-Za-z0-9_-]{40,}",
    r"1//0[A-Za-z0-9_-]{20,}",
    r"pplx-[A-Za-z0-9]{10,}",
    r"fal_[A-Za-z0-9_-]{10,}",
    r"fc-[A-Za-z0-9]{10,}",
    r"bb_live_[A-Za-z0-9_-]{10,}",
    r"gAAAA[A-Za-z0-9_=-]{20,}",
    r"AKIA[A-Z0-9]{16}",
    r"sk_live_[A-Za-z0-9]{10,}",
    r"sk_test_[A-Za-z0-9]{10,}",
    r"rk_live_[A-Za-z0-9]{10,}",
    r"SG\.(?:[A-Za-z0-9_-]{22,}\.[A-Za-z0-9_-]{10,}|(?![a-z0-9_]{22,}(?![A-Za-z0-9_-]))(?![A-Z0-9_]{22,}(?![A-Za-z0-9_-]))[A-Za-z0-9_-]{22,}(?!\())",
    r"hf_[A-Za-z0-9]{10,}",
    r"r8_[A-Za-z0-9]{10,}",
    r"npm_[A-Za-z0-9]{10,}",
    r"pypi-[A-Za-z0-9_-]{10,}",
    r"dop_v1_[A-Za-z0-9]{10,}",
    r"doo_v1_[A-Za-z0-9]{10,}",
    r"am_(?:org_)?[A-Za-z0-9]{20,}",
    r"sk_[A-Za-z0-9_]{10,}",
    r"tvly-(?:[A-Za-z0-9]{1,8}-){0,3}[A-Za-z0-9]{10,}",
    r"exa_[A-Za-z0-9]{10,}",
    r"gsk_[A-Za-z0-9]{10,}",
    r"syt_[A-Za-z0-9]{10,}",
    r"retaindb_[A-Za-z0-9]{10,}",
    r"hsk-[A-Za-z0-9]{10,}",
    r"mem0_[A-Za-z0-9]{10,}",
    r"brv_[A-Za-z0-9]{10,}",
    r"xai-[A-Za-z0-9]{30,}",
    r"ntn_[A-Za-z0-9]{10,}",
    r"fw-[A-Za-z0-9]{30,}",
    r"fw_[A-Za-z0-9]{30,}",
    r"fpk_[A-Za-z0-9]{30,}",
    r"glpat-[A-Za-z0-9_-]{10,}",
    r"gloas-[A-Za-z0-9_-]{10,}",
    r"gldt-[A-Za-z0-9_-]{10,}",
    r"glrt-[A-Za-z0-9_.-]{10,}",
    r"glrtr-[A-Za-z0-9_.-]{10,}",
    r"glcbt-[A-Za-z0-9_-]{10,}",
    r"glptt-[A-Za-z0-9_-]{10,}",
    r"glft-[A-Za-z0-9_-]{10,}",
    r"glimt-[A-Za-z0-9_-]{10,}",
    r"glagent-[A-Za-z0-9_-]{10,}",
    r"glsoat-[A-Za-z0-9_-]{10,}",
    r"glffct-[A-Za-z0-9_-]{10,}",
    r"glwt-[A-Za-z0-9_-]{10,}",
    r"GR1348941[A-Za-z0-9_-]{10,}",
    r"glsa_[A-Za-z0-9]{10,}(?:_[A-Fa-f0-9]{8})?",
    r"glc_eyJ[A-Za-z0-9+/]{29,}={0,3}",
    r"pk-lf-[A-Za-z0-9-]{8,}",
];

#[derive(Clone, Copy)]
enum PrefixVariant {
    Prefix,
    Sub,
}

struct PrefixMatch {
    start: usize,
    end: usize,
}

struct PrefixMatcher {
    re: Regex,
}

impl PrefixMatcher {
    fn new(order: &[usize]) -> Self {
        let mut branches = Vec::new();
        for &idx in order {
            if idx == SG_PATTERN_INDEX {
                continue;
            }
            let p = PREFIX_PATTERNS[idx];
            let guard = trailing_guard(p);
            branches.push(format!("((?:{p})){guard}"));
        }
        let wzor = format!("(?:{})", branches.join("|"));
        PrefixMatcher {
            re: Regex::new(&wzor).expect("wzorzec prefiksu"),
        }
    }
}

fn last_char_class(pattern: &str) -> Option<String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut last: Option<String> = None;
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '\\' {
            i += 2;
            continue;
        }
        if chars[i] == '[' {
            let mut j = i + 1;
            if j < chars.len() && chars[j] == '^' {
                j += 1;
            }
            if j < chars.len() && chars[j] == ']' {
                j += 1;
            }
            while j < chars.len() && chars[j] != ']' {
                if chars[j] == '\\' {
                    j += 2;
                } else {
                    j += 1;
                }
            }
            if j < chars.len() {
                j += 1;
            }
            last = Some(chars[i..j.min(chars.len())].iter().collect());
            i = j;
            continue;
        }
        i += 1;
    }
    last
}

fn trailing_guard(pattern: &str) -> String {
    let mut forbidden = String::from("A-Za-z0-9");
    if let Some(class) = last_char_class(pattern) {
        let mut seps = String::new();
        if let Ok(re) = Regex::new(&format!(r"\A(?:{class})\z")) {
            if re.is_match("_") {
                seps.push('_');
            }
            if re.is_match("-") {
                seps.push('-');
            }
        } else {
            seps.push_str("_-");
        }
        forbidden.push_str(&seps);
    } else {
        forbidden.push_str("_-");
    }
    format!(r"(?:[^{forbidden}]|\z)")
}

fn prefix_matcher_prefix() -> &'static PrefixMatcher {
    static M: LazyLock<PrefixMatcher> = LazyLock::new(|| {
        let order: Vec<usize> = (0..PREFIX_PATTERNS.len()).collect();
        PrefixMatcher::new(&order)
    });
    &M
}

fn prefix_matcher_sub() -> &'static PrefixMatcher {
    static M: LazyLock<PrefixMatcher> = LazyLock::new(|| {
        let mut order: Vec<usize> = Vec::new();
        let mut firsts: Vec<char> = Vec::new();
        for p in PREFIX_PATTERNS {
            let c = p.chars().next().unwrap();
            if !firsts.contains(&c) {
                firsts.push(c);
            }
        }
        for c in firsts {
            for (idx, p) in PREFIX_PATTERNS.iter().enumerate() {
                if p.starts_with(c) {
                    order.push(idx);
                }
            }
        }
        PrefixMatcher::new(&order)
    });
    &M
}

fn prefix_full_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let mut branches = Vec::new();
        for (idx, p) in PREFIX_PATTERNS.iter().enumerate() {
            if idx == SG_PATTERN_INDEX {
                continue;
            }
            branches.push(format!("(?:{p})"));
        }
        Regex::new(&format!(r"\A(?:{})\z", branches.join("|"))).expect("wzorzec pelny prefiksu")
    });
    &RE
}

fn prefix_substrings() -> &'static Vec<&'static str> {
    static SUB: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
        let meta = "[(\\.?*+|{^$";
        PREFIX_PATTERNS
            .iter()
            .map(|p| {
                let p: &'static str = p;
                let mut koniec = p.len();
                for (i, c) in p.char_indices() {
                    if meta.contains(c) {
                        koniec = i;
                        break;
                    }
                }
                &p[..koniec]
            })
            .collect()
    });
    &SUB
}

fn has_known_prefix_substring(text: &str) -> bool {
    prefix_substrings().iter().any(|p| !p.is_empty() && text.contains(*p))
}

fn left_forbidden(c: char, variant: PrefixVariant) -> bool {
    match variant {
        PrefixVariant::Prefix => c.is_ascii_alphanumeric() || c == '_' || c == '-',
        PrefixVariant::Sub => c.is_ascii_alphanumeric(),
    }
}

struct StrChars<'a> {
    s: &'a str,
    chars: Vec<char>,
    starts: Vec<usize>,
}

impl<'a> StrChars<'a> {
    fn new(s: &'a str) -> Self {
        let chars: Vec<char> = s.chars().collect();
        let mut starts = Vec::with_capacity(chars.len() + 1);
        let mut b = 0usize;
        for c in &chars {
            starts.push(b);
            b += c.len_utf8();
        }
        starts.push(s.len());
        StrChars { s, chars, starts }
    }
}

fn find_sg_next(info: &StrChars<'_>, from_char: usize, variant: PrefixVariant) -> Option<PrefixMatch> {
    let mut start = from_char;
    while start < info.chars.len() {
        if start + 2 < info.chars.len()
            && info.chars[start] == 'S'
            && info.chars[start + 1] == 'G'
            && info.chars[start + 2] == '.'
        {
            let lewa_ok = if start == 0 {
                true
            } else {
                !left_forbidden(info.chars[start - 1], variant)
            };
            if lewa_ok && let Some(end) = parse_sg_at(info, start) {
                return Some(PrefixMatch { start, end });
            }
        }
        start += 1;
    }
    None
}

fn sg_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn parse_sg_at(info: &StrChars<'_>, start: usize) -> Option<usize> {
    let chars = &info.chars;
    let mut pos = start + 3;
    let seg1_start = pos;
    while pos < chars.len() && sg_char(chars[pos]) {
        pos += 1;
    }
    let seg1_len = pos - seg1_start;
    if seg1_len >= 22 && pos < chars.len() && chars[pos] == '.' {
        let mut p2 = pos + 1;
        let seg2_start = p2;
        while p2 < chars.len() && sg_char(chars[p2]) {
            p2 += 1;
        }
        if p2 - seg2_start >= 10 {
            return Some(p2);
        }
    }
    // druga galaz: [A-Za-z0-9_-]{22,} bez "(" na koncu
    let body_start = start + 3;
    let mut p = body_start;
    while p < chars.len() && sg_char(chars[p]) {
        p += 1;
    }
    let body_len = p - body_start;
    if body_len < 22 {
        return None;
    }
    if p < chars.len() && chars[p] == '(' {
        return None;
    }
    let body = &chars[body_start..p];
    let all_lower_digit_us = body
        .iter()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_');
    let all_upper_digit_us = body
        .iter()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_');
    if all_lower_digit_us || all_upper_digit_us {
        return None;
    }
    Some(p)
}

fn find_prefix_next(info: &StrChars<'_>, from_char: usize, variant: PrefixVariant) -> Option<PrefixMatch> {
    let matcher = match variant {
        PrefixVariant::Prefix => prefix_matcher_prefix(),
        PrefixVariant::Sub => prefix_matcher_sub(),
    };
    let mut search = from_char;
    let mut non_sg: Option<PrefixMatch> = None;
    while search <= info.chars.len() {
        let byte_start = info.starts[search];
        let slice = &info.s[byte_start..];
        let Some(caps) = matcher.re.captures(slice) else { break };
        let mut tok: Option<(usize, usize)> = None;
        for i in 1..caps.len() {
            if let Some(m) = caps.get(i) {
                tok = Some((m.start(), m.end()));
                break;
            }
        }
        let Some((ts, te)) = tok else { break };
        let abs_start = byte_start + ts;
        let abs_end = byte_start + te;
        let start_char = byte_to_char_idx(&info.starts, abs_start);
        let end_char = byte_to_char_idx(&info.starts, abs_end);
        let lewa_ok = if start_char == 0 {
            true
        } else {
            !left_forbidden(info.chars[start_char - 1], variant)
        };
        if lewa_ok {
            non_sg = Some(PrefixMatch {
                start: start_char,
                end: end_char,
            });
            break;
        }
        search = start_char + 1;
    }
    let sg = find_sg_next(info, from_char, variant);
    match (non_sg, sg) {
        (None, None) => None,
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (Some(a), Some(b)) => {
            if b.start < a.start {
                Some(b)
            } else {
                Some(a)
            }
        }
    }
}

fn prefix_search(s: &str) -> bool {
    let info = StrChars::new(s);
    find_prefix_next(&info, 0, PrefixVariant::Prefix).is_some()
}

fn full_prefix_match(s: &str) -> bool {
    if prefix_full_re().is_match(s) {
        return true;
    }
    let info = StrChars::new(s);
    if info.chars.len() < 3 || info.chars[0] != 'S' || info.chars[1] != 'G' || info.chars[2] != '.' {
        return false;
    }
    parse_sg_at(&info, 0) == Some(info.chars.len())
}

fn is_opaque_prefixed_token(token: &str) -> bool {
    let chars: Vec<char> = token.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_ascii_alphanumeric() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                i += 1;
            }
            if i - start >= 16 {
                let run = &chars[start..i];
                let all_alpha = run.iter().all(|c| c.is_ascii_alphabetic());
                let all_lower = run.iter().all(|c| c.is_ascii_lowercase());
                let all_upper = run.iter().all(|c| c.is_ascii_uppercase());
                let all_digit = run.iter().all(|c| c.is_ascii_digit());
                if (all_alpha && (all_lower || all_upper)) || all_digit {
                    continue;
                }
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

fn is_glued_identifier(chars: &[char], start: usize, token: &str) -> bool {
    start > 0
        && matches!(chars[start - 1], '-' | '_')
        && !token.starts_with("GOCSPX-")
        && !token.starts_with("ya29.")
        && !token.starts_with("1//0")
        && !is_opaque_prefixed_token(token)
}

fn iter_with_swallowed(info: &StrChars<'_>, variant: PrefixVariant) -> Vec<PrefixMatch> {
    let mut wynik = Vec::new();
    let mut outer_pos = 0usize;
    while let Some(m) = find_prefix_next(info, outer_pos, variant) {
        wynik.push(PrefixMatch {
            start: m.start,
            end: m.end,
        });
        let mut inner_pos = m.start + 1;
        loop {
            match find_prefix_next(info, inner_pos, variant) {
                Some(inner) if inner.start < m.end => {
                    if inner.end > m.end {
                        wynik.push(inner);
                        break;
                    }
                    inner_pos = inner.end;
                }
                _ => break,
            }
        }
        outer_pos = m.end;
    }
    wynik
}

fn control_char(c: char) -> bool {
    matches!(
        c,
        '\u{0}'..='\u{1f}'
            | '\u{7f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202f}'
            | '\u{2060}'
            | '\u{feff}'
    )
}

fn csi_seq_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:\x1b\[|\x9b)[\x30-\x3f]*[\x20-\x2f]*[\x40-\x7e]|\x1b(?:[\x20-\x2f]+[\x30-\x7e]|[NO][^\x00-\x1f\x7f]|[78=>M])",
        )
        .expect("csi seq")
    });
    &RE
}

fn mask_control_split_tokens(text: &str) -> String {
    let ma_control = text.chars().any(|c| c == '\u{9b}' || control_char(c));
    if !ma_control {
        return text.to_owned();
    }
    let orig = StrChars::new(text);
    let mut shadow_chars: Vec<char> = Vec::new();
    let mut noise: Vec<bool> = vec![false; orig.chars.len()];
    let mut orig_idx: Vec<usize> = Vec::new();
    let mut i = 0usize;
    while i < orig.chars.len() {
        let c = orig.chars[i];
        if c == '\x1b' || c == '\u{9b}' {
            let rest = &text[orig.starts[i]..];
            if let Some(m) = csi_seq_re().find(rest)
                && m.start() == 0
            {
                let dl = m.as_str().chars().count();
                noise[i..(i + dl).min(orig.chars.len())].fill(true);
                i += dl;
                continue;
            }
        }
        if control_char(c) {
            noise[i] = true;
            i += 1;
            continue;
        }
        shadow_chars.push(c);
        orig_idx.push(i);
        i += 1;
    }
    if shadow_chars.len() == orig.chars.len() {
        return text.to_owned();
    }
    let shadow: String = shadow_chars.iter().collect();
    let shadow_info = StrChars::new(&shadow);
    let mut spans: Vec<(usize, usize, bool)> = Vec::new();

    // kandydaci z prefix_re
    for m in iter_with_swallowed(&shadow_info, PrefixVariant::Prefix) {
        candidate_spans(
            &orig,
            &shadow_info,
            &noise,
            &orig_idx,
            m,
            PrefixVariant::Prefix,
            None,
            &mut spans,
        );
    }
    // kandydaci z sub_re ze skip
    for m in iter_with_swallowed(&shadow_info, PrefixVariant::Sub) {
        candidate_spans(
            &orig,
            &shadow_info,
            &noise,
            &orig_idx,
            m,
            PrefixVariant::Sub,
            Some(()),
            &mut spans,
        );
    }
    // pochłonięte klucze z sub_re na oryginale
    for m in iter_with_swallowed(&orig, PrefixVariant::Sub) {
        let token: String = orig.chars[m.start..m.end].iter().collect();
        if !is_glued_identifier(&orig.chars, m.start, &token) {
            spans.push((m.start, m.end, true));
        }
    }
    let merged = union_spans(spans);
    let mut out = String::new();
    let mut pos = 0usize;
    for (start, end, plain) in merged {
        if !plain {
            push_chars(&mut out, &orig.chars[pos..start]);
            let live: String = orig.chars[start..end]
                .iter()
                .enumerate()
                .filter(|(k, _)| !noise[start + k])
                .map(|(_, c)| *c)
                .collect();
            out.push_str(&mask_token(&live));
            pos = end;
        }
    }
    push_chars(&mut out, &orig.chars[pos..]);
    out
}

#[allow(clippy::too_many_arguments)]
fn candidate_spans(
    orig: &StrChars<'_>,
    shadow: &StrChars<'_>,
    noise: &[bool],
    orig_idx: &[usize],
    m: PrefixMatch,
    _variant: PrefixVariant,
    skip: Option<()>,
    spans: &mut Vec<(usize, usize, bool)>,
) {
    let body_start = m.start;
    let start = orig_idx[body_start];
    let end = orig_idx[m.end - 1] + 1;
    let mut span: String = orig.chars[start..end].iter().collect();
    if skip.is_some() {
        let przed_tab = span
            .chars()
            .take_while(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect::<String>();
        let field: String = przed_tab
            .chars()
            .enumerate()
            .filter(|(k, _)| !noise[start + k])
            .map(|(_, c)| c)
            .collect();
        let token = field;
        if is_glued_identifier(&shadow.chars, m.start, &token) {
            return;
        }
    }
    if (span.contains('\n') || span.contains('\r')) && prefix_search(&span) {
        let offset = span.chars().position(|c| c == '\n' || c == '\r').unwrap_or(0);
        let target = start + offset;
        let line_end_shadow = orig_idx.partition_point(|&x| x < target);
        if line_end_shadow == 0 || line_end_shadow <= body_start {
            return;
        }
        let clip_len = line_end_shadow - body_start;
        let clipped: String = shadow.chars[body_start..body_start + clip_len].iter().collect();
        let nowy_end = orig_idx[line_end_shadow - 1] + 1;
        span = orig.chars[start..nowy_end].iter().collect();
        let glued_left = start > 0 && noise[start - 1];
        let ma_noise = noise[start..nowy_end].iter().any(|&b| b);
        if !(glued_left || ma_noise) || !full_prefix_match(&clipped) {
            return;
        }
        if all_token_body_chars(&span, noise, start) && (nowy_end >= orig.chars.len() || orig.chars[nowy_end] != '=') {
            spans.push((start, nowy_end, false));
        }
        return;
    }
    if all_token_body_chars(&span, noise, start) && (end >= orig.chars.len() || orig.chars[end] != '=') {
        spans.push((start, end, false));
    }
}

fn all_token_body_chars(span: &str, noise: &[bool], start: usize) -> bool {
    let stripped = span.trim_end_matches('=');
    for (k, c) in stripped.chars().enumerate() {
        if !noise[start + k] && !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/')) {
            return false;
        }
    }
    true
}

fn union_spans(mut spans: Vec<(usize, usize, bool)>) -> Vec<(usize, usize, bool)> {
    spans.sort_by_key(|&(s, e, f)| (s, e, f));
    let mut merged: Vec<(usize, usize, bool)> = Vec::new();
    for (start, end, flag) in spans {
        if let Some(last) = merged.last_mut()
            && start < last.1
        {
            last.1 = last.1.max(end);
            last.2 = last.2 && flag;
            continue;
        }
        merged.push((start, end, flag));
    }
    merged
}

fn mask_prefix_matches(text: &str) -> String {
    let info = StrChars::new(text);
    let mut spans: Vec<(usize, usize, bool)> = Vec::new();
    for m in iter_with_swallowed(&info, PrefixVariant::Sub) {
        let token: String = info.chars[m.start..m.end].iter().collect();
        if !is_glued_identifier(&info.chars, m.start, &token) {
            spans.push((m.start, m.end, true));
        }
    }
    let merged = union_spans(spans);
    let mut out = String::new();
    let mut pos = 0usize;
    for (start, end, _) in merged {
        push_chars(&mut out, &info.chars[pos..start]);
        let tok: String = info.chars[start..end].iter().collect();
        out.push_str(&mask_token(&tok));
        pos = end;
    }
    push_chars(&mut out, &info.chars[pos..]);
    out
}

// --------------------------------------------------------------------------- Zhipu i Discord

fn zhipu_core_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([0-9a-f]{32}\.[A-Za-z0-9]{16,})").expect("zhipu"));
    &RE
}

fn redact_zhipu(text: &str) -> String {
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut search = 0usize;
    while search < text.len() {
        let Some(m) = zhipu_core_re().find(&text[search..]) else {
            break;
        };
        let start = search + m.start();
        let end = search + m.end();
        if let Some(prev) = prev_char(text, start)
            && (prev.is_ascii_alphanumeric() || matches!(prev, '_' | '.' | '-'))
        {
            search = next_char_boundary(text, start);
            continue;
        }
        if let Some(next) = text[end..].chars().next()
            && (next.is_ascii_alphanumeric() || matches!(next, '_' | '.' | '-'))
        {
            search = next_char_boundary(text, start);
            continue;
        }
        out.push_str(&text[cursor..start]);
        out.push_str(&mask_token(&text[start..end]));
        cursor = end;
        search = end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn escape_tail_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:\\[nrtbf]|\\x[0-9A-Fa-f]{2}|%[0-9A-Fa-f]{2}|\\u[0-9A-Fa-f]{4}|(?:\x1b|\\x1b|\\033|\\e)\[[0-9;]*m)\z",
        )
        .expect("escape tail")
    });
    &RE
}

fn discord_sg(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn discord_tail_ok(chars: &[char], idx: usize) -> bool {
    if idx >= chars.len() {
        return true;
    }
    if discord_sg(chars[idx]) {
        return false;
    }
    if chars[idx] == '.' && idx + 1 < chars.len() && discord_sg(chars[idx + 1]) {
        return false;
    }
    true
}

fn mfa_left_ok(chars: &[char], start: usize) -> bool {
    if start == 0 || !(discord_sg(chars[start - 1]) || chars[start - 1] == '.') {
        return true;
    }
    let from = start.saturating_sub(12);
    let before: String = chars[from..start].iter().collect();
    escape_tail_re().is_match(&before)
}

fn is_discord_token(token: &str) -> bool {
    let head = token.split('.').next().unwrap_or("");
    let pad = (4 - head.len() % 4) % 4;
    let padded = format!("{}{}", head, "=".repeat(pad));
    let Some(decoded) = b64_decode_bytes(&padded, true) else {
        return false;
    };
    !decoded.is_empty() && decoded.iter().all(|b| b.is_ascii_digit()) && (17..=20).contains(&decoded.len())
}

fn redact_discord_tokens(text: &str) -> String {
    let info = StrChars::new(text);
    let chars = &info.chars;
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    let mut current_pos = 0usize;
    let mut pos = 0usize;
    while pos < chars.len() {
        let mut strukturalny = false;
        if pos + 4 <= chars.len()
            && chars[pos] == 'm'
            && chars[pos + 1] == 'f'
            && chars[pos + 2] == 'a'
            && chars[pos + 3] == '.'
        {
            let run_start = pos + 4;
            let mut p = run_start;
            while p < chars.len() && discord_sg(chars[p]) && p - run_start < 85 {
                p += 1;
            }
            if p - run_start == 84 && discord_tail_ok(chars, p) {
                strukturalny = true;
                if pos >= current_pos && mfa_left_ok(chars, pos) {
                    let token: String = chars[pos..p].iter().collect();
                    replacements.push((pos, p, mask_token(&token)));
                    current_pos = p;
                }
            }
        }
        if strukturalny {
            pos += 1;
            continue;
        }
        if matches!(chars[pos], 'M' | 'N' | 'O') {
            let mut p1 = pos + 1;
            while p1 < chars.len() && discord_sg(chars[p1]) && p1 - (pos + 1) < 28 {
                p1 += 1;
            }
            let len1 = p1 - (pos + 1);
            if (22..=27).contains(&len1) && p1 < chars.len() && chars[p1] == '.' {
                let p2_start = p1 + 1;
                let mut p2 = p2_start;
                while p2 < chars.len() && discord_sg(chars[p2]) && p2 - p2_start < 8 {
                    p2 += 1;
                }
                let len2 = p2 - p2_start;
                if (6..=7).contains(&len2) && p2 < chars.len() && chars[p2] == '.' {
                    let p3_start = p2 + 1;
                    let mut p3 = p3_start;
                    while p3 < chars.len() && discord_sg(chars[p3]) {
                        p3 += 1;
                    }
                    let len3 = p3 - p3_start;
                    if len3 >= 27 && discord_tail_ok(chars, p3) {
                        let token: String = chars[pos..p3].iter().collect();
                        if pos >= current_pos && is_discord_token(&token) {
                            replacements.push((pos, p3, mask_token(&token)));
                            current_pos = p3;
                        }
                    }
                }
            }
        }
        pos += 1;
    }
    if replacements.is_empty() {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut last = 0usize;
    for (start, end, repl) in replacements {
        push_chars(&mut out, &chars[last..start]);
        out.push_str(&repl);
        last = end;
    }
    push_chars(&mut out, &chars[last..]);
    out
}

// --------------------------------------------------------------------------- przypisania

fn may_have_assignment_key(text: &str) -> bool {
    if !text.is_ascii() {
        return true;
    }
    let low = text.to_ascii_lowercase();
    ["cookie", "key", "token", "secret", "pass", "pw", "credential", "auth"]
        .iter()
        .any(|w| low.contains(w))
}

fn redact_assignments(text: &str) -> String {
    let mut text = text.to_owned();
    if text.contains('=') && may_have_assignment_key(&text) {
        text = redact_cookie_assignments(&text);
        if !text.contains("://") && cfg_secret_word_re().is_match(&text) {
            text = redact_spaced_cfg_assignments(&text);
        }
        text = redact_env_assignments(&text, false);
        if !text.contains("://") {
            text = redact_env_assignments(&text, true);
        }
        if !text.contains("://") && cfg_secret_word_re().is_match(&text) {
            text = redact_cfg_dotted(&text);
            text = redact_cfg_anchored(&text);
            text = redact_spaced_cfg_assignments(&text);
        }
    }
    if text.contains(':') && text.contains('"') {
        text = redact_header_json(&text);
        text = redact_json_field(&text);
        if text.contains("\\\"") {
            text = redact_json_field_escaped(&text);
        }
        text = redact_json_any_key(&text);
        if text.contains("\\\"") {
            text = redact_json_any_key_escaped(&text);
        }
    }
    if text.contains(':') && text.contains('\'') {
        text = redact_python_repr_fields(&text);
    }
    if text.contains(':') {
        text = redact_numeric_fields(&text);
    }
    if text.contains(':') && !text.contains("://") {
        text = redact_yaml_assignments(&text);
    }
    text
}

fn cookie_value_is_credential(value: &str, qualified: bool) -> bool {
    if value.starts_with("«redacted") {
        return false;
    }
    let key = if qualified { "session_token" } else { "cookie" };
    (value.contains('=') && !value.starts_with('$')) || should_redact_assignment(key, value, false)
}

fn parse_cookie_tail(s: &str, pos: usize) -> usize {
    let mut p = pos;
    loop {
        if p >= s.len() {
            break;
        }
        let c = s[p..].chars().next().unwrap();
        if c == '\\' {
            let next_pos = p + 1;
            if next_pos < s.len() {
                let n = s[next_pos..].chars().next().unwrap();
                if n != '\n' {
                    p = next_pos + n.len_utf8();
                    continue;
                }
            }
            break;
        }
        if c == '\'' {
            let mut q = p + 1;
            while q < s.len() {
                let d = s[q..].chars().next().unwrap();
                if d == '\'' || d == '\r' || d == '\n' {
                    break;
                }
                q += d.len_utf8();
            }
            if q < s.len() && s[q..].starts_with('\'') {
                p = q + 1;
                continue;
            }
            break;
        }
        if c == '"' {
            let mut q = p + 1;
            let mut ok = true;
            while q < s.len() {
                let d = s[q..].chars().next().unwrap();
                if d == '"' {
                    break;
                }
                if py_is_space(d) || matches!(d, '\\' | ',' | ':' | '{' | '}' | '[' | ']') {
                    ok = false;
                    break;
                }
                q += d.len_utf8();
            }
            if ok && q < s.len() && s[q..].starts_with('\"') {
                p = q + 1;
                continue;
            }
            break;
        }
        if !py_is_space(c) && !matches!(c, '"' | '\'' | '\\' | ';' | '&' | '|' | '<' | '>' | '(' | ')' | ',') {
            p += c.len_utf8();
            continue;
        }
        break;
    }
    p
}

fn try_cookie_assign_at(s: &str, start: usize) -> Option<(usize, String)> {
    if let Some(prev) = prev_char(s, start)
        && (py_is_word(prev) || prev == '?' || prev == '&')
    {
        return None;
    }
    let mut reachable = vec![start];
    let mut p = start;
    loop {
        let mut q = p;
        while q < s.len() && s[q..].chars().next().unwrap().is_ascii_alphanumeric() {
            q += 1;
        }
        if q > p && q < s.len() && s[q..].starts_with('_') {
            p = q + 1;
            reachable.push(p);
        } else {
            break;
        }
    }
    let mut g1_end = None;
    for &p0 in reachable.iter().rev() {
        if starts_with_ignore_ascii_case(&s[p0..], "cookie") {
            let mut q = p0 + 6;
            while q < s.len() {
                let c = s[q..].chars().next().unwrap();
                if py_is_space(c) {
                    q += c.len_utf8();
                } else {
                    break;
                }
            }
            if q < s.len() && s[q..].starts_with('=') {
                q += 1;
                if q < s.len() && s[q..].starts_with('=') {
                    continue;
                }
                while q < s.len() {
                    let c = s[q..].chars().next().unwrap();
                    if py_is_space(c) {
                        q += c.len_utf8();
                    } else {
                        break;
                    }
                }
                g1_end = Some(q);
                break;
            }
        }
    }
    let g1_end = g1_end?;
    let value_start = g1_end;
    let mut quoted: Option<(usize, String, bool, char)> = None;
    if value_start < s.len() {
        let qchar = s[value_start..].chars().next().unwrap();
        if qchar == '\'' || qchar == '"' {
            let mut p = value_start + qchar.len_utf8();
            let content_start = p;
            let mut ok = true;
            while p < s.len() {
                let c = s[p..].chars().next().unwrap();
                if c == qchar {
                    break;
                }
                if c == '\\' {
                    let next_pos = p + 1;
                    if next_pos >= s.len() {
                        ok = false;
                        break;
                    }
                    let n = s[next_pos..].chars().next().unwrap();
                    if n == '\n' {
                        ok = false;
                        break;
                    }
                    p = next_pos + n.len_utf8();
                    continue;
                }
                if c == '\r' || c == '\n' {
                    ok = false;
                    break;
                }
                p += c.len_utf8();
            }
            if ok && p < s.len() && s[p..].chars().next().unwrap() == qchar {
                let content = s[content_start..p].to_owned();
                let after_q = p + qchar.len_utf8();
                let tail_end = parse_cookie_tail(s, after_q);
                let joined = tail_end > after_q;
                let value = if joined {
                    s[value_start..tail_end].to_owned()
                } else {
                    content
                };
                quoted = Some((tail_end, value, joined, qchar));
            }
        }
    }
    let (match_end, value, joined, quote) = if let Some(x) = quoted {
        x
    } else {
        let mut p = value_start;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if !py_is_space(c)
                && !matches!(
                    c,
                    '"' | '\'' | '`' | '\\' | ';' | ',' | '&' | '|' | '<' | '>' | '(' | ')'
                )
            {
                p += c.len_utf8();
            } else if c == '&' {
                let next = s[p + 1..].chars().next();
                if let Some(n) = next
                    && n != '&'
                    && !py_is_space(n)
                {
                    p += 1;
                    continue;
                }
                break;
            } else if c == ';' {
                let mut q = p + 1;
                let mut cnt = 0usize;
                while q < s.len() {
                    let d = s[q..].chars().next().unwrap();
                    if d.is_ascii_alphanumeric()
                        || matches!(
                            d,
                            '!' | '#' | '$' | '%' | '\'' | '*' | '+' | '-' | '.' | '^' | '_' | '|' | '~'
                        )
                    {
                        cnt += 1;
                        q += d.len_utf8();
                    } else {
                        break;
                    }
                }
                if cnt > 0 && q < s.len() && s[q..].starts_with('=') {
                    p += 1;
                    continue;
                }
                break;
            } else {
                break;
            }
        }
        if p == value_start {
            return None;
        }
        (p, s[value_start..p].to_owned(), true, '\0')
    };
    let qualified = s[start..g1_end].contains('_');
    if !cookie_value_is_credential(&value, qualified) {
        return Some((match_end, s[start..match_end].to_owned()));
    }
    let q = if joined { String::new() } else { quote.to_string() };
    let repl = format!("{}{}{}{}", &s[start..g1_end], q, mask_token(&value), q);
    Some((match_end, repl))
}

fn redact_cookie_assignments(text: &str) -> String {
    replace_scanning(text, try_cookie_assign_at)
}

fn parse_env_value(s: &str, pos: usize) -> Option<(usize, String, String)> {
    if pos >= s.len() {
        return None;
    }
    let run_end = {
        let mut p = pos;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if py_is_space(c) {
                break;
            }
            p += c.len_utf8();
        }
        p
    };
    if run_end == pos {
        return None;
    }
    let first = s[pos..].chars().next().unwrap();
    if first == '\'' || first == '"' {
        let remainder = &s[pos + 1..run_end];
        if let Some(last_q) = remainder.rfind(first)
            && last_q >= 1
        {
            let value = remainder[..last_q].to_owned();
            let match_end = pos + 1 + last_q + 1;
            return Some((match_end, first.to_string(), value));
        }
    }
    Some((run_end, String::new(), s[pos..run_end].to_owned()))
}

fn env_assign_prefix_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r"([A-Z0-9_]{0,50}(?:API_?KEY|KEY|TOKEN|SECRET|PASSWORD|PASSWD|PASS|PW|CREDENTIAL|AUTH)[A-Z0-9_]{0,50})\s*=\s*",
        ))
        .expect("env assign prefix")
    });
    &RE
}

fn env_assign_lower_prefix_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)([A-Za-z0-9_]+_(?:key|pass|pw|token|secret|password|passwd|credential|auth))(?:\z|[^A-Za-z0-9_])",
        )
        .expect("env assign lower prefix")
    });
    &RE
}

fn redact_env_assignments(text: &str, lower: bool) -> String {
    let re = if lower {
        env_assign_lower_prefix_re()
    } else {
        env_assign_prefix_re()
    };
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut search = 0usize;
    while search < text.len() {
        let Some(caps) = re.captures(&text[search..]) else {
            break;
        };
        let m0 = match caps.get(0) {
            Some(m) => m,
            None => break,
        };
        let start = search + m0.start();
        let g1 = match caps.get(1) {
            Some(m) => m,
            None => break,
        };
        let key_end = search + g1.end();
        let mut ok = true;
        if lower
            && let Some(prev) = prev_char(text, start)
            && (prev.is_ascii_alphanumeric() || prev == '_')
        {
            ok = false;
        }
        let mut value_pos = key_end;
        if ok {
            if lower {
                let mut p = key_end;
                while p < text.len() {
                    let c = text[p..].chars().next().unwrap();
                    if py_is_space(c) {
                        p += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if p >= text.len() || !text[p..].starts_with('=') {
                    ok = false;
                } else {
                    p += 1;
                    while p < text.len() {
                        let c = text[p..].chars().next().unwrap();
                        if py_is_space(c) {
                            p += c.len_utf8();
                        } else {
                            break;
                        }
                    }
                    value_pos = p;
                }
            } else {
                value_pos = search + m0.end();
            }
        }
        if ok && let Some((match_end, quote, value)) = parse_env_value(text, value_pos) {
            let key = &text[start..key_end];
            let repl = if should_redact_assignment(key, &value, true) {
                format!("{key}={quote}{}{quote}", mask_token(&value))
            } else {
                text[start..match_end].to_owned()
            };
            out.push_str(&text[cursor..start]);
            out.push_str(&repl);
            cursor = match_end;
            search = match_end;
            continue;
        }
        search = next_char_boundary(text, start);
    }
    out.push_str(&text[cursor..]);
    out
}

fn parse_cfg_value(s: &str, pos: usize) -> Option<(usize, String, String)> {
    if pos >= s.len() {
        return None;
    }
    let first = s[pos..].chars().next().unwrap();
    if first == '\'' || first == '"' {
        let q = first;
        let qlen = q.len_utf8();
        let mut j = pos + qlen;
        while j < s.len() {
            let c = s[j..].chars().next().unwrap();
            if py_is_space(c) || c == '&' {
                break;
            }
            if c == q && j > pos + qlen {
                let after = j + qlen;
                let next = if after < s.len() {
                    s[after..].chars().next()
                } else {
                    None
                };
                if next.is_none_or(|n| py_is_space(n) || n == '&') {
                    let value = s[pos + qlen..j].to_owned();
                    return Some((after, q.to_string(), value));
                }
            }
            j += c.len_utf8();
        }
    }
    if py_is_space(first) || first == '&' {
        return None;
    }
    let mut j = pos;
    while j < s.len() {
        let c = s[j..].chars().next().unwrap();
        if py_is_space(c) || c == '&' {
            break;
        }
        j += c.len_utf8();
    }
    if j == pos {
        return None;
    }
    Some((j, String::new(), s[pos..j].to_owned()))
}

fn cfg_dotted_key_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let secret = secret_cfg_names();
        let wzor = format!(
            r"(?i)([A-Za-z0-9_-]+\.[A-Za-z0-9_.-]*{secret}[A-Za-z0-9_.-]*|[A-Za-z0-9_.-]*{secret}[A-Za-z0-9_.-]*\.[A-Za-z0-9_.-]+)="
        );
        Regex::new(&wzor).expect("cfg dotted key")
    });
    &RE
}

fn cfg_anchored_key_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let secret = secret_cfg_names();
        let wzor = format!(
            r"(?im)^([ \t]*{}(?:export[ \t]+)?[A-Za-z0-9_-]*{secret}[A-Za-z0-9_-]*)=",
            line_number_gutter()
        );
        Regex::new(&wzor).expect("cfg anchored key")
    });
    &RE
}

fn redact_cfg_dotted(text: &str) -> String {
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut search = 0usize;
    while search < text.len() {
        let Some(caps) = cfg_dotted_key_re().captures(&text[search..]) else {
            break;
        };
        let m0 = match caps.get(0) {
            Some(m) => m,
            None => break,
        };
        let start = search + m0.start();
        if let Some(prev) = prev_char(text, start)
            && (prev.is_ascii_alphanumeric() || matches!(prev, '_' | '.' | '-'))
        {
            search = next_char_boundary(text, start);
            continue;
        }
        let key = match caps.get(1) {
            Some(m) => m.as_str(),
            None => break,
        };
        let value_pos = search + m0.end();
        if let Some((match_end, quote, value)) = parse_cfg_value(text, value_pos) {
            let repl = if should_redact_assignment(key, &value, true) {
                format!("{key}={quote}{}{quote}", mask_token(&value))
            } else {
                text[start..match_end].to_owned()
            };
            out.push_str(&text[cursor..start]);
            out.push_str(&repl);
            cursor = match_end;
            search = match_end;
            continue;
        }
        search = next_char_boundary(text, start);
    }
    out.push_str(&text[cursor..]);
    out
}

fn redact_cfg_anchored(text: &str) -> String {
    let mut out = String::new();
    let mut line_start = 0usize;
    while line_start <= text.len() {
        let line_end = text[line_start..]
            .find('\n')
            .map(|i| line_start + i)
            .unwrap_or(text.len());
        let line = &text[line_start..line_end];
        let mut zastapiona: Option<String> = None;
        if let Some(caps) = cfg_anchored_key_re().captures(line)
            && let Some(m) = caps.get(0)
            && m.start() == 0
        {
            let key = caps.get(1).map(|x| x.as_str()).unwrap_or("");
            let value_pos = line_start + m.end();
            if let Some((match_end, quote, value)) = parse_cfg_value(text, value_pos)
                && match_end <= line_end
            {
                let nowa = if should_redact_assignment(key, &value, true) {
                    format!(
                        "{key}={quote}{}{quote}{}",
                        mask_token(&value),
                        &text[match_end..line_end]
                    )
                } else {
                    line.to_owned()
                };
                zastapiona = Some(nowa);
            }
        }
        match zastapiona {
            Some(l) => out.push_str(&l),
            None => out.push_str(line),
        }
        if line_end < text.len() {
            out.push('\n');
            line_start = line_end + 1;
        } else {
            break;
        }
    }
    out
}

fn line_number_gutter() -> &'static str {
    r"(?:[0-9]+(?:[|:\-]|\t)[ \t]*)?"
}

fn parse_spaced_sep(s: &str, pos: usize) -> Option<usize> {
    if pos >= s.len() {
        return None;
    }
    let c = s[pos..].chars().next().unwrap();
    if c == ' ' || c == '\t' {
        let mut p = pos;
        while p < s.len() {
            let d = s[p..].chars().next().unwrap();
            if d == ' ' || d == '\t' {
                p += 1;
            } else {
                break;
            }
        }
        if p >= s.len() || !s[p..].starts_with('=') {
            return None;
        }
        p += 1;
        if p < s.len() && matches!(s[p..].chars().next().unwrap(), '=' | '>' | '~') {
            return None;
        }
        while p < s.len() {
            let d = s[p..].chars().next().unwrap();
            if d == ' ' || d == '\t' {
                p += 1;
            } else {
                break;
            }
        }
        Some(p)
    } else if c == '=' {
        let mut p = pos + 1;
        if p < s.len() && matches!(s[p..].chars().next().unwrap(), '=' | '>' | '~') {
            return None;
        }
        let start_sp = p;
        while p < s.len() {
            let d = s[p..].chars().next().unwrap();
            if d == ' ' || d == '\t' {
                p += 1;
            } else {
                break;
            }
        }
        if p == start_sp {
            return None;
        }
        Some(p)
    } else {
        None
    }
}

fn parse_spaced_value(s: &str, pos: usize) -> Option<(usize, usize, usize, String, bool)> {
    if pos >= s.len() {
        return None;
    }
    let c = s[pos..].chars().next().unwrap();
    if c == '\'' || c == '"' {
        let q = c;
        let qlen = q.len_utf8();
        let content_start = pos + qlen;
        let mut p = content_start;
        let mut count = 0usize;
        while p < s.len() {
            let d = s[p..].chars().next().unwrap();
            if d == '\\' {
                let np = p + 1;
                if np < s.len() {
                    let n = s[np..].chars().next().unwrap();
                    if n != '\n' {
                        p = np + n.len_utf8();
                        count += 1;
                        continue;
                    }
                }
                break;
            }
            if d == q || d == '\n' {
                break;
            }
            p += d.len_utf8();
            count += 1;
        }
        if count > 0 && p < s.len() && s[p..].chars().next().unwrap() == q {
            let close_end = p + qlen;
            let mut r = close_end;
            while r < s.len() {
                let d = s[r..].chars().next().unwrap();
                if d == ' ' || d == '\t' {
                    r += 1;
                } else {
                    break;
                }
            }
            let ok = if r >= s.len() {
                true
            } else {
                let d = s[r..].chars().next().unwrap();
                if matches!(d, ';' | ',' | '#' | '\n') || (d == '/' && s[r + 1..].starts_with('/')) {
                    true
                } else if d == '\r' {
                    let next = s[r + 1..].chars().next();
                    next.is_none() || next == Some('\n')
                } else {
                    false
                }
            };
            if ok {
                let value = s[content_start..p].to_owned();
                return Some((close_end, content_start, p, value, true));
            }
        }
    }
    let mut p = pos;
    while p < s.len() {
        let d = s[p..].chars().next().unwrap();
        if py_is_space(d) || d == '\'' || d == '"' {
            break;
        }
        p += d.len_utf8();
    }
    if p == pos {
        return None;
    }
    let value_end = p;
    let mut r = value_end;
    while r < s.len() {
        let d = s[r..].chars().next().unwrap();
        if d == ' ' || d == '\t' {
            r += 1;
        } else {
            break;
        }
    }
    let ok = if r >= s.len() {
        true
    } else {
        let d = s[r..].chars().next().unwrap();
        if d == '#' || d == ';' || d == '\n' {
            true
        } else if d == '\r' {
            let next = s[r + 1..].chars().next();
            next.is_none() || next == Some('\n')
        } else {
            false
        }
    };
    if ok {
        Some((value_end, pos, value_end, s[pos..value_end].to_owned(), false))
    } else {
        None
    }
}

fn is_api_key_space(s: &str, pos: usize) -> bool {
    if pos == 0 || pos >= s.len() || !s[pos..].starts_with(' ') {
        return false;
    }
    let before: String = s[..pos]
        .chars()
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let after: String = s[pos + 1..].chars().take(3).collect();
    before.eq_ignore_ascii_case("api") && after.eq_ignore_ascii_case("key")
}

fn key_names_secret(name: &str, dotted: bool) -> bool {
    if !dotted {
        let chars: Vec<char> = name.chars().collect();
        let seps: Vec<usize> = chars
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == '.' || **c == ' ')
            .map(|(i, _)| i)
            .collect();
        if !seps.is_empty() {
            let s0 = seps[0];
            let before: String = chars[s0.saturating_sub(3)..s0].iter().collect();
            let after_end = (s0 + 4).min(chars.len());
            let after: String = chars[(s0 + 1).min(chars.len())..after_end].iter().collect();
            if seps.len() > 1 || before.to_lowercase() != "api" || after.to_lowercase() != "key" {
                return false;
            }
        }
        return cfg_secret_word_re().is_match(name);
    }
    let first_dot = name.find('.');
    let last_dot = name[..name.len().saturating_sub(1)].rfind('.');
    (first_dot.is_some_and(|d| d > 0 && cfg_secret_word_re().is_match(&name[d + 1..])))
        || (last_dot.is_some_and(|d| d > 0 && cfg_secret_word_re().is_match(&name[..d])))
}

fn identifier_path_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(r"\A[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*\z")).expect("identifier path")
    });
    &RE
}

fn split_last_by<F: Fn(char) -> bool>(key: &str, separator: F) -> String {
    let mut cur = String::new();
    for c in key.chars() {
        if separator(c) {
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    cur
}

fn is_code_expression(key: &str, value: &str) -> bool {
    let folded = casefold(value);
    if value.contains('(')
        || value.contains('[')
        || value.contains('{')
        || value.ends_with(';')
        || matches!(
            folded.as_str(),
            "none" | "null" | "true" | "false" | "nil" | "undefined"
        )
    {
        return true;
    }
    let last = split_last_by(key, |c| !(py_is_word(c) || c == '$' || c == '-'));
    if folded == casefold(&last) {
        return true;
    }
    if !looks_like_opaque_credential(value) {
        return true;
    }
    identifier_path_re().is_match(value) && (value.contains('.') || !value.chars().any(|c| wartosc_cyfry(c).is_some()))
}

fn quoted_value_is_secret(key: &str, value: &str) -> bool {
    let last = split_last_by(key, |c| !(py_is_word(c) || c == '-'));
    let name = last.replace('-', "_");
    if casefold(value) == casefold(&name) {
        return false;
    }
    is_python_repr_secret_key(&name) || (!value.chars().any(py_is_space) && looks_like_opaque_credential(value))
}

fn try_spaced_dotted_at(s: &str, pos: usize) -> Option<(usize, String)> {
    if let Some(prev) = prev_char(s, pos)
        && (prev.is_ascii_alphanumeric() || matches!(prev, '_' | '.' | '-'))
    {
        return None;
    }
    let before: String = s[..pos]
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let after: String = s[pos..].chars().take(3).collect();
    if before.eq_ignore_ascii_case("api ") && after.eq_ignore_ascii_case("key") {
        return None;
    }
    let mut p = pos;
    loop {
        if p >= s.len() {
            break;
        }
        let c = s[p..].chars().next().unwrap();
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
            p += c.len_utf8();
            continue;
        }
        if c == ' ' && is_api_key_space(s, p) {
            p += 1;
            continue;
        }
        break;
    }
    let name = &s[pos..p];
    if !name.contains('.') {
        return None;
    }
    let sep_end = parse_spaced_sep(s, p)?;
    let (match_end, value_start, value_end, value, quoted) = parse_spaced_value(s, sep_end)?;
    let key = name;
    if !key_names_secret(name, true) {
        return Some((match_end, s[pos..match_end].to_owned()));
    }
    let ok_value = if quoted {
        quoted_value_is_secret(key, &value)
    } else {
        !is_code_expression(key, &value)
    };
    if ok_value && should_redact_assignment(key, &value, true) {
        let repl = format!(
            "{}{}{}",
            &s[pos..value_start],
            mask_token(&value),
            &s[value_end..match_end]
        );
        Some((match_end, repl))
    } else {
        Some((match_end, s[pos..match_end].to_owned()))
    }
}

fn redact_spaced_cfg_dotted(text: &str) -> String {
    replace_scanning(text, try_spaced_dotted_at)
}

fn try_spaced_anchored_line(s: &str, line_start: usize, line_end: usize) -> Option<String> {
    let mut pos = line_start;
    while pos < s.len() {
        let c = s[pos..].chars().next().unwrap();
        if c == ' ' || c == '\t' {
            pos += 1;
        } else {
            break;
        }
    }
    // opcjonalny gutter
    let g_start = pos;
    let mut p = pos;
    while p < s.len() && s[p..].chars().next().unwrap().is_ascii_digit() {
        p += 1;
    }
    if p > g_start && p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if c == '|' || c == ':' || c == '-' || c == '\t' {
            p += c.len_utf8();
            while p < s.len() {
                let d = s[p..].chars().next().unwrap();
                if d == ' ' || d == '\t' {
                    p += 1;
                } else {
                    break;
                }
            }
            pos = p;
        }
    }
    // opcjonalny export
    if starts_with_ignore_ascii_case(&s[pos..], "export") {
        let after = pos + 6;
        if after < s.len() && matches!(s[after..].chars().next().unwrap(), ' ' | '\t') {
            let mut q = after;
            while q < s.len() {
                let d = s[q..].chars().next().unwrap();
                if d == ' ' || d == '\t' {
                    q += 1;
                } else {
                    break;
                }
            }
            pos = q;
        }
    }
    let name_start = pos;
    let mut p = pos;
    loop {
        if p >= s.len() {
            break;
        }
        let c = s[p..].chars().next().unwrap();
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
            p += c.len_utf8();
            continue;
        }
        if c == ' ' && is_api_key_space(s, p) {
            p += 1;
            continue;
        }
        break;
    }
    if p == name_start {
        return None;
    }
    let name_end = p;
    let name = &s[name_start..name_end];
    let sep_end = parse_spaced_sep(s, name_end)?;
    let (match_end, value_start, value_end, value, quoted) = parse_spaced_value(s, sep_end)?;
    if match_end > line_end {
        return None;
    }
    let key = &s[line_start..name_end];
    if !key_names_secret(name, false) {
        return Some(s[line_start..line_end].to_owned());
    }
    let ok_value = if quoted {
        quoted_value_is_secret(key, &value)
    } else {
        !is_code_expression(key, &value)
    };
    if ok_value && should_redact_assignment_safe(key, &value) {
        Some(format!(
            "{}{}{}",
            &s[line_start..value_start],
            mask_token(&value),
            &s[value_end..line_end]
        ))
    } else {
        Some(s[line_start..line_end].to_owned())
    }
}

fn should_redact_assignment_safe(key: &str, value: &str) -> bool {
    should_redact_assignment(key, value, true)
}

fn redact_spaced_cfg_anchored(text: &str) -> String {
    let mut out = String::new();
    let mut line_start = 0usize;
    while line_start <= text.len() {
        let line_end = text[line_start..]
            .find('\n')
            .map(|i| line_start + i)
            .unwrap_or(text.len());
        match try_spaced_anchored_line(text, line_start, line_end) {
            Some(line) => out.push_str(&line),
            None => out.push_str(&text[line_start..line_end]),
        }
        if line_end < text.len() {
            out.push('\n');
            line_start = line_end + 1;
        } else {
            break;
        }
    }
    out
}

fn redact_spaced_cfg_assignments(text: &str) -> String {
    let gate = {
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]=|=[ \t]").expect("spaced eq"));
        RE.is_match(text)
    };
    if !gate {
        return text.to_owned();
    }
    let t = redact_spaced_cfg_dotted(text);
    redact_spaced_cfg_anchored(&t)
}

// --------------------------------------------------------------------------- JSON i YAML

fn json_decode_content(encoded: &str) -> String {
    let s = format!("\"{encoded}\"");
    serde_json::from_str::<String>(&s).unwrap_or_else(|_| encoded.to_owned())
}

fn json_dumps_content(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn secret_header_names() -> &'static str {
    r"(?:x-api-key|x-goog-api-key|api-key|apikey|x-api-token|x-auth-token|x-access-token)"
}

fn json_header_value_is_credential(key: &str, value: &str) -> bool {
    if key.to_lowercase().contains("cookie") {
        return cookie_value_is_credential(value, false);
    }
    !(value == "***"
        || value.starts_with("«redacted")
        || env_lookup_value(value)
        || shell_var_ref_full_re().is_match(value))
}

fn redact_json_string_value(caps: &Captures<'_>) -> String {
    let calosc = caps.get(0).map(|m| m.as_str()).unwrap_or("");
    let g1 = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let encoded = caps.get(2).map(|m| m.as_str()).unwrap_or("");
    let g3 = caps.get(3).map(|m| m.as_str()).unwrap_or("");
    let value = json_decode_content(encoded);
    if !json_header_value_is_credential(g1, &value) {
        return calosc.to_owned();
    }
    let masked = json_dumps_content(&mask_token(&value));
    format!("{g1}{masked}{g3}")
}

fn redact_json_unterminated_value(caps: &Captures<'_>) -> String {
    let g1 = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let encoded = caps.get(2).map(|m| m.as_str()).unwrap_or("");
    let value = json_decode_content(encoded);
    let masked = json_dumps_content(&mask_token(&value));
    format!("{g1}{masked}")
}

fn secret_header_json_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let names = secret_header_names();
        Regex::new(&wzor_py(&format!(
            r#"(?i)("{names}"\s*:\s*")((?:\\[^\r\n]|[^"\\\r\n])+)(")"#
        )))
        .expect("secret header json")
    });
    &RE
}

fn cookie_header_json_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r#"(?i)("(?:Set-)?Cookie"\s*:\s*")((?:\\[^\r\n]|[^"\\\r\n])*)(")"#,
        ))
        .expect("cookie header json")
    });
    &RE
}

fn secret_header_json_un_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let names = secret_header_names();
        Regex::new(&wzor_py(&format!(
            r#"(?i)("{names}"\s*:\s*")((?:\\[^\r\n]|[^"\\\r\n])*(?:\\)?)"#
        )))
        .expect("secret header json unterm")
    });
    &RE
}

fn cookie_header_json_un_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r#"(?i)("(?:Set-)?Cookie"\s*:\s*")((?:\\[^\r\n]|[^"\\\r\n])*(?:\\)?)"#,
        ))
        .expect("cookie header json unterm")
    });
    &RE
}

fn redact_header_json(text: &str) -> String {
    let re_secret = secret_header_json_re();
    let re_cookie = cookie_header_json_re();
    let re_secret_un = secret_header_json_un_re();
    let re_cookie_un = cookie_header_json_un_re();
    let mut t = re_secret
        .replace_all(text, |caps: &Captures| redact_json_string_value(caps))
        .into_owned();
    t = re_cookie
        .replace_all(&t, |caps: &Captures| redact_json_string_value(caps))
        .into_owned();
    t = redact_unterminated_json_pattern(&t, re_secret_un);
    t = redact_unterminated_json_pattern(&t, re_cookie_un);
    t
}

fn redact_unterminated_json_pattern(text: &str, re: &Regex) -> String {
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut search = 0usize;
    while search < text.len() {
        let Some(caps) = re.captures(&text[search..]) else {
            break;
        };
        let Some(m0) = caps.get(0) else { break };
        let start = search + m0.start();
        let end = search + m0.end();
        let ok = end == text.len() || text[end..].starts_with("\r\n") || text[end..].starts_with('\n');
        if ok {
            out.push_str(&text[cursor..start]);
            out.push_str(&redact_json_unterminated_value(&caps));
            cursor = end;
            search = end;
        } else {
            search = next_char_boundary(text, start);
        }
    }
    out.push_str(&text[cursor..]);
    out
}

fn json_field_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let wzor = format!(r#"(?i)("(?:{})")\s*:\s*"([^"]+)""#, json_key_names());
        Regex::new(&wzor_py(&wzor)).expect("json field")
    });
    &RE
}

fn redact_json_field(text: &str) -> String {
    json_field_re()
        .replace_all(text, |caps: &Captures| {
            let calosc = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let key_q = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let value = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let inner = if key_q.len() >= 2 {
                &key_q[1..key_q.len() - 1]
            } else {
                key_q
            };
            if inner.to_lowercase() == "apikey" {
                return calosc.to_owned();
            }
            if should_redact_assignment(key_q, value, false) {
                format!("{key_q}: \"{}\"", mask_token(value))
            } else {
                calosc.to_owned()
            }
        })
        .into_owned()
}

fn redact_json_field_escaped(text: &str) -> String {
    replace_scanning(text, |s, pos| {
        if !s[pos..].starts_with('\\') {
            return None;
        }
        let mut n = 0usize;
        let mut p = pos;
        while p < s.len() && s[p..].starts_with('\\') {
            n += 1;
            p += 1;
        }
        if p >= s.len() || !s[p..].starts_with('"') {
            return None;
        }
        let key_start = p + 1;
        let key_re = {
            static RE: LazyLock<Regex> = LazyLock::new(|| {
                let wzor = format!(r"(?i)^(?:{})\\", json_key_names());
                Regex::new(&wzor).expect("json escaped key")
            });
            &*RE
        };
        let caps = key_re.captures(&s[key_start..])?;
        let km = caps.get(0)?;
        if km.start() != 0 {
            return None;
        }
        let key_end = key_start + km.end() - 1;
        let expected = format!("{}{}", "\\".repeat(n), "\"");
        if !s[key_end..].starts_with(&expected) {
            return None;
        }
        let key_close_end = key_end + n + 1;
        let group1 = &s[pos..key_close_end];
        let mut q = key_close_end;
        while q < s.len() {
            let c = s[q..].chars().next().unwrap();
            if py_is_space(c) {
                q += c.len_utf8();
            } else {
                break;
            }
        }
        if q >= s.len() || !s[q..].starts_with(':') {
            return None;
        }
        q += 1;
        while q < s.len() {
            let c = s[q..].chars().next().unwrap();
            if py_is_space(c) {
                q += c.len_utf8();
            } else {
                break;
            }
        }
        if !s[q..].starts_with(&expected) {
            return None;
        }
        let value_start = q + n + 1;
        let mut value_end = value_start;
        while value_end < s.len() {
            let c = s[value_end..].chars().next().unwrap();
            if c == '"' || c == '\\' {
                break;
            }
            value_end += c.len_utf8();
        }
        if value_end == value_start {
            return None;
        }
        if !s[value_end..].starts_with(&expected) {
            return None;
        }
        let match_end = value_end + n + 1;
        let value = &s[value_start..value_end];
        let repl = if should_redact_assignment(group1, value, false) {
            let bs = "\\".repeat(n);
            format!("{group1}: {bs}\"{}{bs}\"", mask_token(value))
        } else {
            s[pos..match_end].to_owned()
        };
        Some((match_end, repl))
    })
}

fn json_any_key_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(r#"("([A-Za-z0-9_.\-]{1,128})")\s*:\s*"((?:[^"\\\n]|\\.)+)""#)).expect("json any key")
    });
    &RE
}

fn json_affixed_key_secret(key: &str, value: &str) -> bool {
    if json_key_names_full_re().is_match(key) {
        return false;
    }
    if !(has_word_bounded_keyword(key, yaml_cfg_word_re()) || has_password_keyword(key)) {
        return false;
    }
    if dsn_placeholder_fullmatch(value) || !should_redact_assignment(key, value, true) {
        return false;
    }
    is_python_repr_secret_key(&strip_json_value_suffix(key))
}

fn redact_json_any_key(text: &str) -> String {
    json_any_key_re()
        .replace_all(text, |caps: &Captures| {
            let calosc = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let group1 = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let key = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let value = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            if json_affixed_key_secret(key, value) {
                format!("{group1}: \"{}\"", mask_token(value))
            } else {
                calosc.to_owned()
            }
        })
        .into_owned()
}

fn redact_json_any_key_escaped(text: &str) -> String {
    replace_scanning(text, |s, pos| {
        if !s[pos..].starts_with('\\') {
            return None;
        }
        let mut n = 0usize;
        let mut p = pos;
        while p < s.len() && s[p..].starts_with('\\') {
            n += 1;
            p += 1;
        }
        if p >= s.len() || !s[p..].starts_with('"') {
            return None;
        }
        let key_start = p + 1;
        let mut key_end = key_start;
        while key_end < s.len() {
            let c = s[key_end..].chars().next().unwrap();
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                key_end += c.len_utf8();
            } else {
                break;
            }
        }
        let key_len = key_end - key_start;
        if !(1..=128).contains(&key_len) {
            return None;
        }
        let expected = format!("{}{}", "\\".repeat(n), "\"");
        if !s[key_end..].starts_with(&expected) {
            return None;
        }
        let key = &s[key_start..key_end];
        let key_close_end = key_end + n + 1;
        let group1 = &s[pos..key_close_end];
        let mut q = key_close_end;
        while q < s.len() {
            let c = s[q..].chars().next().unwrap();
            if py_is_space(c) {
                q += c.len_utf8();
            } else {
                break;
            }
        }
        if q >= s.len() || !s[q..].starts_with(':') {
            return None;
        }
        q += 1;
        while q < s.len() {
            let c = s[q..].chars().next().unwrap();
            if py_is_space(c) {
                q += c.len_utf8();
            } else {
                break;
            }
        }
        if !s[q..].starts_with(&expected) {
            return None;
        }
        let value_start = q + n + 1;
        let mut value_end = value_start;
        while value_end < s.len() {
            let c = s[value_end..].chars().next().unwrap();
            if c == '"' || c == '\\' || c == '\n' {
                break;
            }
            value_end += c.len_utf8();
        }
        if value_end == value_start {
            return None;
        }
        if !s[value_end..].starts_with(&expected) {
            return None;
        }
        let match_end = value_end + n + 1;
        let value = &s[value_start..value_end];
        let repl = if json_affixed_key_secret(key, value) {
            let bs = "\\".repeat(n);
            format!("{group1}: {bs}\"{}{bs}\"", mask_token(value))
        } else {
            s[pos..match_end].to_owned()
        };
        Some((match_end, repl))
    })
}

fn python_repr_field_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r#"'(?P<key>[A-Za-z_][A-Za-z0-9_]*)'(?P<sep>\s*:\s*)(?:(?P<single_prefix>[bB]?)'(?P<single_value>(?:\\.|[^'\\])+)'|(?P<double_prefix>[bB]?)"(?P<double_value>(?:\\.|[^"\\])+)")"#,
        ))
        .expect("python repr field")
    });
    &RE
}

fn redact_python_repr_fields(text: &str) -> String {
    python_repr_field_re()
        .replace_all(text, |caps: &Captures| {
            let calosc = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let key = caps.name("key").map(|m| m.as_str()).unwrap_or("");
            if !is_python_repr_secret_key(key) {
                return calosc.to_owned();
            }
            let sep = caps.name("sep").map(|m| m.as_str()).unwrap_or("");
            let (prefix, quote, value) = if let Some(sv) = caps.name("single_value") {
                (
                    caps.name("single_prefix").map(|m| m.as_str()).unwrap_or(""),
                    '\'',
                    sv.as_str(),
                )
            } else {
                (
                    caps.name("double_prefix").map(|m| m.as_str()).unwrap_or(""),
                    '"',
                    caps.name("double_value").map(|m| m.as_str()).unwrap_or(""),
                )
            };
            if env_lookup_value(value) || value.contains("***") || value.starts_with("«redacted:") {
                return calosc.to_owned();
            }
            format!("'{key}'{sep}{prefix}{quote}***{quote}")
        })
        .into_owned()
}

fn redact_numeric_fields(text: &str) -> String {
    replace_scanning(text, |s, pos| {
        let first = s[pos..].chars().next().unwrap();
        if first != '\\' && first != '\'' && first != '"' {
            return None;
        }
        if first == '\\' {
            if let Some(prev) = prev_char(s, pos)
                && prev == '\\'
            {
                return None;
            }
        } else if let Some(prev) = prev_char(s, pos)
            && prev == '\\'
        {
            return None;
        }
        let mut p = pos;
        let opening_start = p;
        if first == '\\' {
            while p < s.len() && s[p..].starts_with('\\') {
                p += 1;
            }
        }
        let opening = &s[opening_start..p];
        if p >= s.len() {
            return None;
        }
        let quote = s[p..].chars().next().unwrap();
        if quote != '\'' && quote != '"' {
            return None;
        }
        p += quote.len_utf8();
        let key_start = p;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        let key_len = p - key_start;
        if !(1..=128).contains(&key_len) {
            return None;
        }
        let key = &s[key_start..p];
        let esc_start = p;
        while p < s.len() && s[p..].starts_with('\\') {
            p += 1;
        }
        let esc = &s[esc_start..p];
        if p >= s.len() || s[p..].chars().next().unwrap() != quote {
            return None;
        }
        p += quote.len_utf8();
        let sep_start = p;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if py_is_space(c) {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        if p >= s.len() || !s[p..].starts_with(':') {
            return None;
        }
        p += 1;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if py_is_space(c) {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        let sep = &s[sep_start..p];
        if p < s.len() && s[p..].starts_with('-') {
            p += 1;
        }
        if p >= s.len() || wartosc_cyfry(s[p..].chars().next().unwrap()).is_none() {
            return None;
        }
        p += s[p..].chars().next().unwrap().len_utf8();
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if wartosc_cyfry(c).is_some() || matches!(c, '.' | 'e' | 'E' | '+' | '-') {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        if let Some(next) = s[p..].chars().next()
            && (py_is_word(next) || next == '.')
        {
            return None;
        }
        let match_end = p;
        let repl = if esc.chars().count() > opening.chars().count() || !is_numeric_secret_key(key) {
            s[pos..match_end].to_owned()
        } else {
            format!("{opening}{quote}{key}{esc}{quote}{sep}{esc}{quote}***{esc}{quote}")
        };
        Some((match_end, repl))
    })
}

fn yaml_assign_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let mut wzor = String::from(r"(?im)^([ \t]*");
        wzor.push_str(line_number_gutter());
        wzor.push_str(r"[A-Za-z0-9_.\-]*");
        wzor.push_str(yaml_cfg_names());
        wzor.push_str(
            r#"[A-Za-z0-9_.\-]*)(:[ \t]*)(\"(?:\\[^\r\n]|[^\"\\\r\n])*\"|'(?:''|[^'\r\n])*'|['\"][^\r\n]*|[^\s&]+)"#,
        );
        Regex::new(&wzor_py(&wzor)).expect("yaml assign")
    });
    &RE
}

fn redact_yaml_assignments(text: &str) -> String {
    yaml_assign_re()
        .replace_all(text, |caps: &Captures| {
            let calosc = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let key = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let sep = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let value = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            let vchars: Vec<char> = value.chars().collect();
            let quote = if vchars.len() >= 2
                && (vchars[0] == '"' || vchars[0] == '\'')
                && vchars[vchars.len() - 1] == vchars[0]
            {
                vchars[0].to_string()
            } else {
                String::new()
            };
            let inner = if !quote.is_empty() {
                value[1..value.len() - 1].to_owned()
            } else {
                value.to_owned()
            };
            let val_start = caps.get(3).map(|m| m.start()).unwrap_or(0);
            let eol = text[val_start..]
                .find('\n')
                .map(|i| val_start + i)
                .unwrap_or(text.len());
            let rest = if !quote.is_empty() {
                inner.clone()
            } else {
                text[val_start..eol]
                    .trim_end_matches(|c: char| py_is_space(c))
                    .to_owned()
            };
            let named = !quote.is_empty() || (!rest.contains('-') && is_reference_value(&rest));
            if (!quote.is_empty() && inner.is_empty())
                || (named && (dsn_placeholder_fullmatch(&rest) || (rest.starts_with("{{") && rest.ends_with("}}"))))
            {
                return calosc.to_owned();
            }
            if !should_redact_assignment(key, &inner, true) {
                return calosc.to_owned();
            }
            format!("{key}{sep}{quote}{}{quote}", mask_token(&inner))
        })
        .into_owned()
}

fn labelled_prefix_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let wzor = format!(
            r#"(?i)^([ \t]{{0,64}}{}(?:db[ \t]{{1,8}})?field[ \t]{{1,8}}[A-Za-z0-9_.\-]{{0,64}}{}[A-Za-z0-9_.\-]{{0,64}})(:[ \t]{{0,16}}(?:[A-Za-z][A-Za-z0-9_\[\],.]{{0,63}}[ \t]{{0,16}}=[ \t]{{0,16}})?)"#,
            line_number_gutter(),
            yaml_cfg_names()
        );
        Regex::new(&wzor).expect("labelled prefix")
    });
    &RE
}

fn parse_labelled_value(line: &str, pos: usize) -> Option<(String, usize)> {
    if pos >= line.len() {
        return None;
    }
    let first = line[pos..].chars().next().unwrap();
    if first == '"' {
        let mut p = pos + 1;
        loop {
            if p >= line.len() {
                break;
            }
            let c = line[p..].chars().next().unwrap();
            if c == '\\' {
                let np = p + 1;
                if np < line.len() {
                    let n = line[np..].chars().next().unwrap();
                    if n != '\r' && n != '\n' {
                        p = np + n.len_utf8();
                        continue;
                    }
                }
                break;
            }
            if c == '"' {
                return Some((line[pos..p + 1].to_owned(), p + 1));
            }
            if c == '\r' || c == '\n' {
                break;
            }
            p += c.len_utf8();
        }
    }
    if first == '\'' {
        let mut p = pos + 1;
        loop {
            if p >= line.len() {
                break;
            }
            let c = line[p..].chars().next().unwrap();
            if c == '\r' || c == '\n' {
                break;
            }
            if c == '\'' {
                if p + 1 < line.len() && line[p + 1..].starts_with('\'') {
                    p += 2;
                    continue;
                }
                return Some((line[pos..p + 1].to_owned(), p + 1));
            }
            p += c.len_utf8();
        }
    }
    if first == '"' || first == '\'' {
        let mut p = pos + 1;
        while p < line.len() {
            let c = line[p..].chars().next().unwrap();
            if c == '\r' || c == '\n' {
                break;
            }
            p += c.len_utf8();
        }
        return Some((line[pos..p].to_owned(), p));
    }
    if first == '<' {
        let mut p = pos + 1;
        let mut count = 0usize;
        while p < line.len() {
            let c = line[p..].chars().next().unwrap();
            if c == '<' || c == '\r' || c == '\n' {
                break;
            }
            if c == '>' {
                if (1..=128).contains(&count) {
                    return Some((line[pos..p + 1].to_owned(), p + 1));
                }
                break;
            }
            count += 1;
            if count > 128 {
                break;
            }
            p += c.len_utf8();
        }
    }
    if first == '$' && line[pos..].starts_with("${") {
        let mut p = pos + 2;
        let mut count = 0usize;
        while p < line.len() {
            let c = line[p..].chars().next().unwrap();
            if c == '\r' || c == '\n' {
                break;
            }
            if c == '}' {
                if (1..=128).contains(&count) {
                    return Some((line[pos..p + 1].to_owned(), p + 1));
                }
                break;
            }
            count += 1;
            if count > 128 {
                break;
            }
            p += c.len_utf8();
        }
    }
    if !py_is_space(first) && first != '&' {
        let mut p = pos;
        while p < line.len() {
            let c = line[p..].chars().next().unwrap();
            if py_is_space(c) || c == '&' {
                break;
            }
            p += c.len_utf8();
        }
        if p > pos {
            return Some((line[pos..p].to_owned(), p));
        }
    }
    None
}

fn try_labelled_line(line: &str) -> Option<String> {
    let caps = labelled_prefix_re().captures(line)?;
    let m0 = caps.get(0)?;
    if m0.start() != 0 {
        return None;
    }
    let key = caps.get(1)?.as_str();
    let sep = caps.get(2)?.as_str();
    let value_start = m0.end();
    if !sep.contains('=') {
        let next = line[value_start..].chars().next()?;
        if next != '"' && next != '\'' {
            return None;
        }
    }
    let (value, value_end) = parse_labelled_value(line, value_start)?;
    let vchars: Vec<char> = value.chars().collect();
    let quote = if vchars.len() >= 2 && (vchars[0] == '"' || vchars[0] == '\'') && vchars[vchars.len() - 1] == vchars[0]
    {
        vchars[0].to_string()
    } else {
        String::new()
    };
    let inner = if !quote.is_empty() {
        value[1..value.len() - 1].to_owned()
    } else {
        value.clone()
    };
    if inner.is_empty() || dsn_placeholder_fullmatch(&inner) || (inner.starts_with("{{") && inner.ends_with("}}")) {
        return Some(line.to_owned());
    }
    if !key_has_secret_keyword(key) {
        return Some(line.to_owned());
    }
    let policy_key = if sep.contains('=') && !has_password_keyword(key) {
        "api_token"
    } else {
        key
    };
    if !should_redact_assignment(policy_key, &inner, true) {
        return Some(line.to_owned());
    }
    let mut out = String::new();
    out.push_str(&format!("{key}{sep}{quote}{}{quote}", mask_token(&inner)));
    out.push_str(&line[value_end..]);
    Some(out)
}

fn redact_labelled_fields(text: &str) -> String {
    if !text.contains(':') || find_ignore_ascii_case(text, "field").is_none() {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut line_start = 0usize;
    while line_start <= text.len() {
        let line_end = text[line_start..]
            .find('\n')
            .map(|i| line_start + i)
            .unwrap_or(text.len());
        let line = &text[line_start..line_end];
        match try_labelled_line(line) {
            Some(l) => out.push_str(&l),
            None => out.push_str(line),
        }
        if line_end < text.len() {
            out.push('\n');
            line_start = line_end + 1;
        } else {
            break;
        }
    }
    out
}

// --------------------------------------------------------------------------- referencje w nagłówkach

fn ref_name_arm_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r#"(?:\\?\$\{(?:env:)?[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*\}|\$[A-Z_][A-Z0-9_]*|\$env:[A-Za-z_]\w*|\{[A-Za-z_][\w.]*\}|%(?:\([A-Za-z_]\w*\))?s|%[A-Z_][A-Z0-9_]*%|(?:\$env|process\.env|import\.meta\.env)\.[A-Za-z_]\w*)"#,
        ))
        .expect("ref name arm")
    });
    &RE
}

fn ref_template_arm_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r#"\{\{(?:\s*\.?[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*(?:\[\s*(?:'[\w.-]+'|"[\w.-]+"|\d+)\s*\])*(?:\s*\|\s*[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*)*\s*\}\}|\.?(?:[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*)?)"#,
        ))
        .expect("ref template arm")
    });
    &RE
}

fn ref_angle_arm_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"<[A-Za-z][\w.-]*>")).expect("ref angle arm"));
    &RE
}

fn ref_closers_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[`)\]},;]*").expect("ref closers"));
    &RE
}

const SECRET_READ_OPERATIONS: &[&str] = &[
    "cat",
    "printenv",
    "op read",
    "op item get",
    "pass show",
    "gopass show",
    "gcloud secrets versions access",
    "gcloud auth print-access-token",
    "gcloud auth print-identity-token",
    "gcloud auth application-default print-access-token",
    "gh auth token",
    "vault kv get",
    "vault read",
    "vault print token",
    "security find-generic-password",
    "security find-internet-password",
    "secret-tool lookup",
];

fn match_op_at(s: &str, pos: usize, op: &str) -> Option<usize> {
    let mut p = pos;
    let mut first = true;
    for word in op.split(' ') {
        if !first {
            let start_sp = p;
            while p < s.len() {
                let c = s[p..].chars().next().unwrap();
                if c == ' ' || c == '\t' {
                    p += 1;
                } else {
                    break;
                }
            }
            if p == start_sp {
                return None;
            }
        }
        if !s[p..].starts_with(word) {
            return None;
        }
        p += word.len();
        first = false;
    }
    Some(p)
}

fn match_secret_reader(s: &str, pos: usize) -> Option<usize> {
    for op in SECRET_READ_OPERATIONS {
        if let Some(end) = match_op_at(s, pos, op) {
            let next_ok = match s[end..].chars().next() {
                None => true,
                Some(c) => !(py_is_word(c) || c == '.' || c == '-'),
            };
            if next_ok {
                return Some(end);
            }
        }
    }
    None
}

fn parse_reader_arg_char(s: &str, pos: usize) -> Option<usize> {
    if pos >= s.len() {
        return None;
    }
    let c = s[pos..].chars().next().unwrap();
    if c == '$' {
        let p = pos + 1;
        if p >= s.len() {
            return None;
        }
        let n = s[p..].chars().next().unwrap();
        if n == '{' {
            let mut mutp = p + 1;
            if mutp >= s.len() {
                return None;
            }
            let f = s[mutp..].chars().next().unwrap();
            if !(f.is_ascii_alphabetic() || f == '_') {
                return None;
            }
            mutp += f.len_utf8();
            while mutp < s.len() {
                let w = s[mutp..].chars().next().unwrap();
                if py_is_word(w) {
                    mutp += w.len_utf8();
                } else {
                    break;
                }
            }
            if mutp < s.len() && s[mutp..].starts_with('}') {
                return Some(mutp + 1);
            }
            return None;
        }
        if n.is_ascii_alphabetic() || n == '_' {
            let mut p2 = p + n.len_utf8();
            while p2 < s.len() {
                let w = s[p2..].chars().next().unwrap();
                if py_is_word(w) {
                    p2 += w.len_utf8();
                } else {
                    break;
                }
            }
            return Some(p2);
        }
        return None;
    }
    if !py_is_space(c) && !matches!(c, '(' | ')' | '<' | '>' | '|' | '&' | ';' | '$' | '`' | '=') {
        return Some(pos + c.len_utf8());
    }
    None
}

fn parse_reader_args(s: &str, pos: usize) -> usize {
    let mut p = pos;
    let mut count = 0usize;
    while count < 24 {
        let save = p;
        let mut q = p;
        while q < s.len() {
            let c = s[q..].chars().next().unwrap();
            if c == ' ' || c == '\t' {
                q += 1;
            } else {
                break;
            }
        }
        if q == p {
            break;
        }
        let mut r = q;
        if r < s.len() && s[r..].starts_with('-') {
            r += 1;
            while let Some(np) = parse_reader_arg_char(s, r) {
                r = np;
            }
            if r < s.len() && s[r..].starts_with('=') {
                r += 1;
                while let Some(np) = parse_reader_arg_char(s, r) {
                    r = np;
                }
            }
            p = r;
            count += 1;
            continue;
        }
        if r < s.len() && s[r..].starts_with('-') {
            p = save;
            break;
        }
        let mut any = false;
        while let Some(np) = parse_reader_arg_char(s, r) {
            r = np;
            any = true;
        }
        if any {
            p = r;
            count += 1;
            continue;
        }
        p = save;
        break;
    }
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if c == ' ' || c == '\t' {
            p += 1;
        } else {
            break;
        }
    }
    p
}

fn consume_ref_closers(s: &str, pos: usize) -> usize {
    let rest = &s[pos..];
    if let Some(m) = ref_closers_re().find(rest)
        && m.start() == 0
    {
        return pos + m.end();
    }
    pos
}

fn reference_match_at(text: &str, pos: usize) -> Option<(usize, bool)> {
    if pos > text.len() {
        return None;
    }
    // 1. nazwa zmiennej / f-string
    if let Some(m) = ref_name_arm_re().find(&text[pos..])
        && m.start() == 0
    {
        let end = consume_ref_closers(text, pos + m.end());
        return Some((end, true));
    }
    // 2. podstawienie polecenia $(...)
    if text[pos..].starts_with("$(")
        && let Some(op_end) = match_secret_reader(text, pos + 2)
    {
        let args_end = parse_reader_args(text, op_end);
        if args_end < text.len() && text[args_end..].starts_with(')') {
            let end = consume_ref_closers(text, args_end + 1);
            return Some((end, false));
        }
    }
    // 3. szablon {{ ... }}
    if let Some(m) = ref_template_arm_re().find(&text[pos..])
        && m.start() == 0
    {
        let end = consume_ref_closers(text, pos + m.end());
        return Some((end, false));
    }
    // 4. <token>
    if let Some(m) = ref_angle_arm_re().find(&text[pos..])
        && m.start() == 0
    {
        let end = consume_ref_closers(text, pos + m.end());
        return Some((end, false));
    }
    None
}

fn is_reference_match(matched: &str, has_name: bool) -> bool {
    if has_name {
        return true;
    }
    let chars: Vec<char> = matched.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_ascii_alphanumeric() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                i += 1;
            }
            let len = i - start;
            if len >= 8 && (len >= 16 || !chars[start..i].iter().all(|c| c.is_ascii_alphabetic())) {
                return false;
            }
        } else {
            i += 1;
        }
    }
    true
}

fn is_reference_value(value: &str) -> bool {
    let v = value
        .trim_matches(|c: char| py_is_space(c))
        .trim_matches(|c| c == '"' || c == '\'');
    if let Some((end, has_name)) = reference_match_at(v, 0)
        && end == v.len()
    {
        return is_reference_match(v, has_name);
    }
    false
}

fn reference_at(text: &str, pos: usize) -> bool {
    if let Some((end, has_name)) = reference_match_at(text, pos) {
        if !is_reference_match(&text[pos..end], has_name) {
            return false;
        }
        if end == text.len() {
            return true;
        }
        return matches!(text[end..].chars().next(), Some(' ' | '\t' | '\r' | '\n' | '"' | '\''));
    }
    false
}

// --------------------------------------------------------------------------- argumenty poleceń

#[derive(Clone, Copy, PartialEq, Eq)]
enum FlagKind {
    CliFlag,
    CliArgv,
    Login,
    ConnStr,
}

fn flag_placeholder_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r#"\A(?:(?:[A-Z][A-Z_]*|[a-z]{1,8}|[a-z]{1,8}_[a-z]{1,8}|[a-z]{1,8}[A-Z][a-z]{1,8})[\]).,:;]*|[-\[(<].*|[a-z][\w-]*=.*|\S*(?:xxx|XXX|\.\.\.))\z"#,
        ))
        .expect("flag placeholder")
    });
    &RE
}

fn is_flag_placeholder(value: &str) -> bool {
    let first = match value.chars().next() {
        Some(c) => c,
        None => return false,
    };
    if first == '\'' || first == '"' {
        return false;
    }
    flag_placeholder_re().is_match(value)
}

fn is_flag_path_reference(flag: &str, value: &str) -> bool {
    if password_key_re().is_match(flag)
        || !(value.starts_with('/') || value.starts_with('~') || value.starts_with("./") || value.starts_with("../"))
    {
        return false;
    }
    !value.split('/').any(opaque_path_segment)
}

fn mask_flag_value(
    full: &str,
    match_span: (usize, usize),
    flag: &str,
    sep: &str,
    value_span: (usize, usize),
    kind: FlagKind,
) -> String {
    let (match_start, match_end) = match_span;
    let (value_start, value_end) = value_span;
    let calosc = &full[match_start..match_end];
    let value = &full[value_start..value_end];
    let stripped = value.trim_matches(|c| c == '"' || c == '\'');
    if stripped.is_empty() || is_redaction_marker(full, value_end, stripped.trim_matches(|c: char| py_is_space(c))) {
        return calosc.to_owned();
    }
    let first = stripped.chars().next().unwrap();
    if matches!(first, '$' | '<' | '{' | '%') {
        return calosc.to_owned();
    }
    if is_py_digit_str(stripped) {
        return calosc.to_owned();
    }
    if matches!(kind, FlagKind::CliFlag | FlagKind::CliArgv) {
        let word = if kind == FlagKind::CliArgv { stripped } else { value };
        if !sep.contains('=') && is_flag_placeholder(word) {
            return calosc.to_owned();
        }
        if is_flag_path_reference(flag, stripped) {
            return calosc.to_owned();
        }
    }
    let masked = mask_token(stripped);
    format!(
        "{}{masked}{}",
        &full[match_start..value_start],
        &full[value_end..match_end]
    )
}

fn cli_flag_gate_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-{1,2}[A-Za-z]").expect("cli flag gate"));
    &RE
}

/// Szybkie sito przed `cli_login_gate_re`: bez słowa `login` tamten wzór nie ma czego znaleźć.
fn login_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)login").expect("login"));
    &RE
}

fn cli_login_gate_re() -> &'static FancyRegex {
    static RE: LazyLock<FancyRegex> = LazyLock::new(|| {
        FancyRegexBuilder::new(&wzor_py_granice(r"(?:docker|podman|nerdctl)\s+login\b"))
            .case_insensitive(true)
            .build()
            .expect("cli login gate")
    });
    &RE
}

fn connstr_gate_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:AccountKey|SharedAccessKey|SharedAccessSignature)").expect("connstr gate")
    });
    &RE
}

fn cli_secret_flag_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    fn base(n: &str) -> bool {
        matches!(
            n,
            "password"
                | "passwd"
                | "passphrase"
                | "pass"
                | "token"
                | "secret"
                | "bearer"
                | "credential"
                | "apikey"
                | "api-key"
                | "api_key"
                | "clientsecret"
                | "client-secret"
                | "client_secret"
                | "accesskey"
                | "access-key"
                | "access_key"
                | "accountkey"
                | "account-key"
                | "account_key"
                | "authtoken"
                | "auth-token"
                | "auth_token"
                | "sessiontoken"
                | "session-token"
                | "session_token"
        )
    }
    if base(&low) {
        return true;
    }
    if let Some(bez) = low.strip_suffix('s') {
        return base(bez);
    }
    false
}

fn parse_quoted_flag_value(s: &str, pos: usize) -> Option<usize> {
    if pos >= s.len() {
        return None;
    }
    let first = s[pos..].chars().next().unwrap();
    if first == '"' {
        let mut p = pos + 1;
        let mut count = 0usize;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if c == '"' {
                if count >= 1 {
                    return Some(p + 1);
                }
                break;
            }
            if count >= 512 {
                break;
            }
            if c == '\\' {
                let np = p + 1;
                if np >= s.len() {
                    break;
                }
                let n = s[np..].chars().next().unwrap();
                p = np + n.len_utf8();
                count += 1;
                continue;
            }
            p += c.len_utf8();
            count += 1;
        }
        let mut q = pos;
        while q < s.len() && !s[q..].starts_with('\n') {
            q += s[q..].chars().next().unwrap().len_utf8();
        }
        return Some(q);
    }
    if first == '\'' {
        let mut p = pos + 1;
        let mut count = 0usize;
        loop {
            if p >= s.len() {
                break;
            }
            if count >= 512 {
                if s[p..].starts_with('\'') {
                    return Some(p + 1);
                }
                break;
            }
            let c = s[p..].chars().next().unwrap();
            if c == '\'' {
                let rest = &s[p..];
                if rest.starts_with("'\\''") {
                    p += 4;
                    count += 1;
                    continue;
                }
                if count >= 1 {
                    return Some(p + 1);
                }
                break;
            }
            p += c.len_utf8();
            count += 1;
        }
        let mut q = pos;
        while q < s.len() && !s[q..].starts_with('\n') {
            q += s[q..].chars().next().unwrap().len_utf8();
        }
        return Some(q);
    }
    let mut p = pos;
    while p < s.len() && !py_is_space(s[p..].chars().next().unwrap()) {
        p += s[p..].chars().next().unwrap().len_utf8();
    }
    if p == pos { None } else { Some(p) }
}

fn try_cli_flag_at(s: &str, pos: usize) -> Option<(usize, String)> {
    if !s[pos..].starts_with('-') {
        return None;
    }
    let (dashes, name_start) = if s[pos..].starts_with("--") {
        if let Some(prev) = prev_char(s, pos)
            && (py_is_word(prev) || prev == '-')
        {
            return None;
        }
        (2usize, pos + 2)
    } else {
        if let Some(prev) = prev_char(s, pos)
            && (py_is_word(prev) || matches!(prev, '-' | ')' | '}' | ']'))
        {
            return None;
        }
        (1usize, pos + 1)
    };
    let _ = dashes;
    let mut p = name_start;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
            p += c.len_utf8();
        } else {
            break;
        }
    }
    if p == name_start {
        return None;
    }
    let name = &s[name_start..p];
    if !cli_secret_flag_name(name) {
        return None;
    }
    let name_end = p;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if py_is_space(c) {
            p += c.len_utf8();
        } else {
            break;
        }
    }
    let ws_end = p;
    let mut wybrany: Option<(usize, usize)> = None;
    // Pierwsza gałąź separatora: \s*=
    if ws_end < s.len() && s[ws_end..].starts_with('=') {
        let sep_end = ws_end + 1;
        if let Some(value_end) = parse_quoted_flag_value(s, sep_end) {
            wybrany = Some((sep_end, value_end));
        }
    }
    // Druga gałąź separatora: \s+ (po nieudanym dopasowaniu wartości pierwszej)
    if wybrany.is_none()
        && ws_end > name_end
        && let Some(value_end) = parse_quoted_flag_value(s, ws_end)
    {
        wybrany = Some((ws_end, value_end));
    }
    let (sep_end, value_end) = wybrany?;
    let sep = &s[name_end..sep_end];
    let flag = &s[pos..name_end];
    let value_start = sep_end;
    let repl = mask_flag_value(
        s,
        (pos, value_end),
        flag,
        sep,
        (value_start, value_end),
        FlagKind::CliFlag,
    );
    Some((value_end, repl))
}

fn redact_cli_login_p(text: &str) -> String {
    replace_scanning(text, |s, pos| {
        let first = s[pos..].chars().next()?;
        if first.is_ascii_alphabetic() {
            if let Some(prev) = prev_char(s, pos)
                && py_is_word(prev)
            {
                return None;
            }
        } else {
            return None;
        }
        let mut program_len = 0usize;
        for program in ["docker", "podman", "nerdctl"] {
            if s[pos..].starts_with(program) {
                program_len = program.len();
                break;
            }
        }
        if program_len == 0 {
            return None;
        }
        let mut p = pos + program_len;
        let mut ws = 0usize;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if py_is_space(c) {
                p += c.len_utf8();
                ws += 1;
            } else {
                break;
            }
        }
        if ws == 0 || !s[p..].starts_with("login") {
            return None;
        }
        p += 5;
        if let Some(next) = s[p..].chars().next()
            && py_is_word(next)
        {
            return None;
        }
        let mut found: Option<(usize, usize)> = None;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            let clen = c.len_utf8();
            if py_is_space(c) && s[p + clen..].starts_with("-p") {
                found = Some((p, clen));
                break;
            }
            if matches!(c, '\n' | ';' | '|' | '&') {
                break;
            }
            p += clen;
        }
        let (dash_pos, ws_len) = found?;
        let mut value_start = dash_pos + ws_len + 2;
        while value_start < s.len() {
            let c = s[value_start..].chars().next().unwrap();
            if py_is_space(c) {
                value_start += c.len_utf8();
            } else {
                break;
            }
        }
        let value_end = parse_quoted_flag_value(s, value_start)?;
        let flag = &s[pos..value_start];
        let repl = mask_flag_value(s, (pos, value_end), flag, "", (value_start, value_end), FlagKind::Login);
        Some((value_end, repl))
    })
}

fn try_cli_argv_at(s: &str, pos: usize) -> Option<(usize, String)> {
    if pos >= s.len() {
        return None;
    }
    let q = s[pos..].chars().next().unwrap();
    if q != '\'' && q != '"' {
        return None;
    }
    let qlen = q.len_utf8();
    let p0 = pos + qlen;
    let mut flag_end: Option<usize> = None;
    // alternatywa 1: --?NAMES
    if p0 < s.len() && s[p0..].starts_with('-') {
        let mut p = p0 + 1;
        if p < s.len() && s[p..].starts_with('-') {
            p += 1;
        }
        let name_start = p;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        if p > name_start
            && cli_secret_flag_name(&s[name_start..p])
            && p < s.len()
            && s[p..].chars().next().unwrap() == q
        {
            flag_end = Some(p + qlen);
        }
    }
    // alternatywa 2: docker/podman/nerdctl , login -p
    if flag_end.is_none() {
        for prog in ["docker", "podman", "nerdctl"] {
            if starts_with_ignore_ascii_case(&s[p0..], prog) {
                let mut p = p0 + prog.len();
                if p >= s.len() || s[p..].chars().next().unwrap() != q {
                    continue;
                }
                p += qlen;
                while p < s.len() {
                    let c = s[p..].chars().next().unwrap();
                    if py_is_space(c) {
                        p += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if p >= s.len() || !s[p..].starts_with(',') {
                    continue;
                }
                p += 1;
                while p < s.len() {
                    let c = s[p..].chars().next().unwrap();
                    if py_is_space(c) {
                        p += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if p >= s.len() || s[p..].chars().next().unwrap() != q {
                    continue;
                }
                p += qlen;
                if !starts_with_ignore_ascii_case(&s[p..], "login") {
                    continue;
                }
                p += 5;
                if p >= s.len() || s[p..].chars().next().unwrap() != q {
                    continue;
                }
                p += qlen;
                let mut found = None;
                while p < s.len() {
                    let c = s[p..].chars().next().unwrap();
                    if c == '\n' || c == ']' || c == ')' {
                        break;
                    }
                    if c == q
                        && p + 2 < s.len()
                        && s[p + qlen..].starts_with('-')
                        && s[p + qlen + 1..].chars().next().is_some_and(|x| x == 'p' || x == 'P')
                        && s[p + qlen + 2..].starts_with(q)
                    {
                        found = Some(p + qlen + 3);
                        break;
                    }
                    p += c.len_utf8();
                }
                if let Some(fe) = found {
                    flag_end = Some(fe);
                    break;
                }
            }
        }
    }
    let flag_end = flag_end?;
    let flag = &s[pos..flag_end];
    let mut p = flag_end;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if py_is_space(c) {
            p += c.len_utf8();
        } else {
            break;
        }
    }
    if p >= s.len() || !s[p..].starts_with(',') {
        return None;
    }
    p += 1;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if py_is_space(c) {
            p += c.len_utf8();
        } else {
            break;
        }
    }
    let sep_end = p;
    let sep = &s[flag_end..sep_end];
    if sep_end >= s.len() {
        return None;
    }
    let vq = s[sep_end..].chars().next().unwrap();
    if vq != '\'' && vq != '"' {
        return None;
    }
    let vqlen = vq.len_utf8();
    let after_open = sep_end + vqlen;
    if after_open < s.len() && s[after_open..].starts_with('-') {
        return None;
    }
    let mut vp = after_open;
    let mut count = 0usize;
    let mut value_end = None;
    while vp < s.len() {
        let c = s[vp..].chars().next().unwrap();
        if c == vq {
            if count >= 1 {
                value_end = Some(vp + vqlen);
            }
            break;
        }
        if count >= 512 {
            break;
        }
        if c == '\\' {
            let np = vp + 1;
            if np >= s.len() {
                break;
            }
            let n = s[np..].chars().next().unwrap();
            if n == '\n' {
                break;
            }
            vp = np + n.len_utf8();
            count += 1;
            continue;
        }
        if py_is_space(c) {
            break;
        }
        vp += c.len_utf8();
        count += 1;
    }
    let value_end = value_end?;
    let mut look = value_end;
    while look < s.len() {
        let c = s[look..].chars().next().unwrap();
        if py_is_space(c) {
            look += c.len_utf8();
        } else {
            break;
        }
    }
    if look < s.len() && s[look..].starts_with(':') {
        return None;
    }
    let repl = mask_flag_value(s, (pos, value_end), flag, sep, (sep_end, value_end), FlagKind::CliArgv);
    Some((value_end, repl))
}

fn redact_cli_argv(text: &str) -> String {
    replace_scanning(text, try_cli_argv_at)
}

fn connstr_value_excluded(c: char) -> bool {
    c == ';' || py_is_space(c) || c == '\'' || c == '"' || c == '&' || c == ')' || c == ',' || c == '`' || c == '|'
}

fn parse_connstr_value(s: &str, value_start: usize, sas: bool) -> Option<usize> {
    if !sas {
        let mut p = value_start;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if c == ';' || py_is_space(c) || c == '\'' || c == '"' || c == '&' {
                break;
            }
            p += c.len_utf8();
        }
        if p == value_start {
            return None;
        }
        return Some(p);
    }
    let mut p = value_start;
    loop {
        if starts_with_ignore_ascii_case(&s[p..], "sig=") {
            break;
        }
        let run_start = p;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if connstr_value_excluded(c) {
                break;
            }
            p += c.len_utf8();
        }
        if p == run_start {
            break;
        }
        if p < s.len() && s[p..].starts_with('&') {
            p += 1;
            continue;
        }
        p = run_start;
        break;
    }
    if starts_with_ignore_ascii_case(&s[p..], "sig=") {
        p += 4;
    }
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if connstr_value_excluded(c) {
            break;
        }
        p += c.len_utf8();
    }
    Some(p)
}

fn lookahead_has_digit_after_plus(s: &str, pos: usize) -> bool {
    let mut p = pos;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if c.is_ascii_alphabetic() || c == '+' || c == '/' {
            p += c.len_utf8();
        } else {
            break;
        }
    }
    p < s.len() && s[p..].chars().next().unwrap().is_ascii_digit()
}

fn lookahead_base64_boundary(s: &str, pos: usize) -> bool {
    let mut p = pos;
    let mut idx = 0usize;
    let mut has_plus_slash_after_16 = false;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if c.is_ascii_alphanumeric() || c == '+' || c == '/' {
            if idx >= 16 && (c == '+' || c == '/') {
                has_plus_slash_after_16 = true;
            }
            p += c.len_utf8();
            idx += 1;
        } else {
            break;
        }
    }
    if idx < 16 {
        return false;
    }
    if has_plus_slash_after_16 {
        return true;
    }
    if p >= s.len() {
        return true;
    }
    let c = s[p..].chars().next().unwrap();
    if c == '=' {
        return true;
    }
    !(py_is_word(c) || c == '.' || c == '(')
}

fn try_connstr_secret_at(s: &str, pos: usize) -> Option<(usize, String)> {
    if let Some(prev) = prev_char(s, pos)
        && !(matches!(prev, ';' | ',' | '?' | '&' | '\'' | '"') || py_is_space(prev))
    {
        return None;
    }
    let mut key_end = None;
    let mut sas = false;
    for key in ["AccountKey", "SharedAccessKey", "SharedAccessSignature"] {
        if starts_with_ignore_ascii_case(&s[pos..], key) {
            key_end = Some(pos + key.len());
            sas = key == "SharedAccessSignature";
            break;
        }
    }
    let key_end = key_end?;
    let mut wybrany: Option<(usize, usize)> = None; // value_start, value_end
    // A: znak = bezposrednio
    if key_end < s.len() && s[key_end..].starts_with('=') {
        let value_start = key_end + 1;
        if let Some(value_end) = parse_connstr_value(s, value_start, sas) {
            wybrany = Some((value_start, value_end));
        }
    }
    // B: [ \t]*=[ \t]* z lookaheadami
    if wybrany.is_none() {
        let mut p = key_end;
        while p < s.len() && matches!(s[p..].chars().next().unwrap(), ' ' | '\t') {
            p += 1;
        }
        if p < s.len() && s[p..].starts_with('=') {
            p += 1;
            while p < s.len() && matches!(s[p..].chars().next().unwrap(), ' ' | '\t') {
                p += 1;
            }
            let value_start = p;
            if lookahead_has_digit_after_plus(s, value_start)
                && lookahead_base64_boundary(s, value_start)
                && let Some(value_end) = parse_connstr_value(s, value_start, sas)
            {
                wybrany = Some((value_start, value_end));
            }
        }
    }
    let (value_start, value_end) = wybrany?;
    let flag = &s[pos..value_start];
    let repl = mask_flag_value(
        s,
        (pos, value_end),
        flag,
        "",
        (value_start, value_end),
        FlagKind::ConnStr,
    );
    Some((value_end, repl))
}

fn redact_connstr_secret_keys(text: &str) -> String {
    replace_scanning(text, try_connstr_secret_at)
}

fn redact_cli_secrets(text: &str) -> String {
    let mut text = text.to_owned();
    if text.contains('=') || text.contains(' ') {
        if cli_flag_gate_re().is_match(&text) {
            text = replace_scanning(&text, try_cli_flag_at);
        }
        if login_re().is_match(&text) && cli_login_gate_re().is_match(&text).unwrap_or(true) {
            text = redact_cli_login_p(&text);
        }
    }
    if text.contains(',') && cli_flag_gate_re().is_match(&text) {
        text = redact_cli_argv(&text);
    }
    if connstr_gate_re().is_match(&text) {
        text = redact_connstr_secret_keys(&text);
    }
    text
}

// --------------------------------------------------------------------------- pary Basic i nagłówki

fn version_tag_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[vV]?\d+(?:\.\d+)+").expect("version tag"));
    &RE
}

fn word_tag_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[a-z]+(?:[.\-][a-z]+)*\z").expect("word tag"));
    &RE
}

fn basic_pair_name_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)auth|basic|cred|login|proxy|userpass|userinfo").expect("basic pair name"));
    &RE
}

fn is_basic_pair_password(password: &str) -> bool {
    if version_tag_re().is_match(password) || word_tag_re().is_match(password) {
        return false;
    }
    password.chars().count() >= 8 && password.chars().any(py_is_alpha)
}

fn try_basic_pair_at(s: &str, pos: usize) -> Option<(usize, String)> {
    if let Some(prev) = prev_char(s, pos)
        && (prev.is_ascii_alphanumeric() || matches!(prev, '_' | '.' | '-'))
    {
        return None;
    }
    let first = s[pos..].chars().next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let mut p = pos;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
            p += c.len_utf8();
        } else {
            break;
        }
    }
    let run_len = p - pos;
    if run_len == 0 || run_len > 64 || p >= s.len() || !s[p..].starts_with('=') {
        return None;
    }
    let name = &s[pos..p];
    let after_eq = p + 1;
    let quote_c = if after_eq < s.len() {
        let c = s[after_eq..].chars().next().unwrap();
        if c == '\'' || c == '"' { Some(c) } else { None }
    } else {
        None
    };
    let try_parse = |quote: Option<char>| -> Option<(usize, String, String)> {
        let mut q = after_eq;
        if let Some(qc) = quote {
            if q >= s.len() || s[q..].chars().next().unwrap() != qc {
                return None;
            }
            q += qc.len_utf8();
        }
        let user_start = q;
        while q < s.len() {
            let c = s[q..].chars().next().unwrap();
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '~' | '-') {
                q += c.len_utf8();
            } else {
                break;
            }
        }
        let user_len = q - user_start;
        if user_len < 2 || q >= s.len() || !s[q..].starts_with(':') {
            return None;
        }
        let user = s[user_start..q].to_owned();
        let colon = q;
        if s[colon + 1..].starts_with("//") {
            return None;
        }
        let mut r = colon + 1;
        let pw_start = r;
        while r < s.len() {
            let c = s[r..].chars().next().unwrap();
            if py_is_space(c) || matches!(c, '\'' | '"' | '/' | ':' | '@') {
                break;
            }
            r += c.len_utf8();
        }
        if r == pw_start {
            return None;
        }
        let pw = s[pw_start..r].to_owned();
        if let Some(qc) = quote {
            if r >= s.len() || s[r..].chars().next().unwrap() != qc {
                return None;
            }
            r += qc.len_utf8();
        }
        if let Some(next) = s[r..].chars().next()
            && !(py_is_space(next) || matches!(next, ';' | ',' | '&' | '|' | ')' | ']' | '}' | '"' | '\'' | '`'))
        {
            return None;
        }
        Some((r, user, pw))
    };
    let (match_end, user, password, quote_str) = if let Some(qc) = quote_c {
        if let Some((r, user, pw)) = try_parse(Some(qc)) {
            (r, user, pw, qc.to_string())
        } else if let Some((r, user, pw)) = try_parse(None) {
            (r, user, pw, String::new())
        } else {
            return None;
        }
    } else if let Some((r, user, pw)) = try_parse(None) {
        (r, user, pw, String::new())
    } else {
        return None;
    };
    let repl = if !basic_pair_name_re().is_match(name)
        || !is_basic_pair_password(&password)
        || [
            "md5",
            "sha1",
            "sha224",
            "sha256",
            "sha384",
            "sha512",
            "sha3-224",
            "sha3-256",
            "sha3-384",
            "sha3-512",
            "blake2b",
            "blake2s",
            "ripemd160",
            "crc32",
            "crc32c",
        ]
        .contains(&user.to_lowercase().as_str())
        || is_userinfo_placeholder(&password)
    {
        s[pos..match_end].to_owned()
    } else {
        format!("{name}={quote_str}{user}:***{quote_str}")
    };
    Some((match_end, repl))
}

fn redact_basic_pairs(text: &str) -> String {
    replace_scanning(text, try_basic_pair_at)
}

fn auth_scheme_word_at(s: &str, pos: usize) -> bool {
    for word in [
        "bearer",
        "basic",
        "bot",
        "token",
        "digest",
        "negotiate",
        "ntlm",
        "oauth",
    ] {
        if starts_with_ignore_ascii_case(&s[pos..], word) {
            let mut p = pos + word.len();
            while p < s.len() {
                let c = s[p..].chars().next().unwrap();
                if matches!(c, '`' | ')' | ']' | ',' | '.' | ';' | ':' | '!' | '?') {
                    p += c.len_utf8();
                } else {
                    break;
                }
            }
            if p >= s.len() {
                return true;
            }
            let c = s[p..].chars().next().unwrap();
            if py_is_space(c) || c == '"' || c == '\'' {
                return true;
            }
        }
    }
    false
}

fn parse_auth_group2(s: &str, pos: usize) -> Option<usize> {
    let mut p = pos;
    if p < s.len() && s[p..].starts_with('`') {
        p += 1;
    }
    if p >= s.len() {
        return None;
    }
    let c = s[p..].chars().next().unwrap();
    if !c.is_ascii_alphabetic() {
        return None;
    }
    p += c.len_utf8();
    while p < s.len() {
        let d = s[p..].chars().next().unwrap();
        if py_is_word(d) || matches!(d, '.' | '+' | '-') {
            p += d.len_utf8();
        } else {
            break;
        }
    }
    let sp_start = p;
    while p < s.len() {
        let d = s[p..].chars().next().unwrap();
        if py_is_space(d) {
            p += d.len_utf8();
        } else {
            break;
        }
    }
    if p == sp_start {
        return None;
    }
    Some(p)
}

fn parse_auth_group3(s: &str, pos: usize) -> Option<usize> {
    let mut p = pos;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if py_is_space(c) || c == '"' || c == '\'' {
            break;
        }
        p += c.len_utf8();
    }
    if p == pos { None } else { Some(p) }
}

fn try_auth_at(s: &str, pos: usize) -> Option<(usize, String)> {
    let mut p = if starts_with_ignore_ascii_case(&s[pos..], "proxy-authorization:") {
        pos + "proxy-authorization:".len()
    } else if starts_with_ignore_ascii_case(&s[pos..], "authorization:") {
        pos + "authorization:".len()
    } else {
        return None;
    };
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if py_is_space(c) {
            p += c.len_utf8();
        } else {
            break;
        }
    }
    let g1_end = p;
    if s[g1_end..].starts_with("\\s")
        && let Some(c) = s[g1_end + 2..].chars().next()
        && matches!(c, '*' | '+' | '?')
    {
        return None;
    }
    let mut wybrany: Option<(Option<usize>, usize)> = None;
    if let Some(g2_end) = parse_auth_group2(s, g1_end)
        && !auth_scheme_word_at(s, g2_end)
        && let Some(g3_end) = parse_auth_group3(s, g2_end)
    {
        wybrany = Some((Some(g2_end), g3_end));
    }
    if wybrany.is_none()
        && !auth_scheme_word_at(s, g1_end)
        && let Some(g3_end) = parse_auth_group3(s, g1_end)
    {
        wybrany = Some((None, g3_end));
    }
    let (g2_end, g3_end) = wybrany?;
    let g3_start = g2_end.unwrap_or(g1_end);
    let g3 = &s[g3_start..g3_end];
    let g1 = &s[pos..g1_end];
    let g2 = g2_end.map(|e| &s[g1_end..e]).unwrap_or("");
    let repl = if is_reference_value(g3) || (g3.starts_with("$(") && reference_at(s, g3_start)) {
        s[pos..g3_end].to_owned()
    } else {
        format!("{g1}{g2}{}", mask_token(g3))
    };
    Some((g3_end, repl))
}

fn redact_authorization_headers(text: &str) -> String {
    let gate = {
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)uthorization").expect("auth gate"));
        RE.is_match(text)
    };
    if !gate {
        return text.to_owned();
    }
    replace_scanning(text, try_auth_at)
}

fn header_continue_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:^|[ \t])(?:-H|--header)(?:[ \t]+|=).*\\[ \t]*\z").expect("header continue")
    });
    &RE
}

fn masked_value_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r"^(?:\*{3}|«redacted(?::[^»\s]*|-secret)»|\[REDACTED\])(?:\s|$)",
        ))
        .expect("masked value")
    });
    &RE
}

fn redact_header_line_value(full: &str, caps: &Captures<'_>) -> String {
    let calosc = caps.get(0).map(|m| m.as_str()).unwrap_or("");
    let prefix = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let value = caps.get(2).map(|m| m.as_str()).unwrap_or("");
    let match_start = caps.get(0).map(|m| m.start()).unwrap_or(0);
    let line_start = full[..match_start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    if line_start > 0 {
        let previous_end = line_start - 1;
        let previous_start = full[..previous_end].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let previous = full[previous_start..previous_end].trim_end_matches('\r');
        if previous.trim_end_matches(|c: char| py_is_space(c)).ends_with('\\')
            && header_continue_re().is_match(previous)
        {
            return calosc.to_owned();
        }
    }
    if masked_value_re().is_match(value) || is_reference_value(value) {
        return calosc.to_owned();
    }
    format!("{prefix}***")
}

fn secret_header_line_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let wzor = format!(
            r"(?im)^([ \t]*(?:[<>][ \t]+)?{}[ \t]*:[ \t]*)([^\r\n]+)",
            secret_header_names()
        );
        Regex::new(&wzor).expect("secret header line")
    });
    &RE
}

fn cookie_header_line_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?im)^([ \t]*(?:[<>][ \t]+)?(?:Set-)?Cookie:[ \t]*)([!#$%&'*+\-.^_`|~0-9A-Za-z]+=[^\r\n]*)")
            .expect("cookie header line")
    });
    &RE
}

fn secret_header_double_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let names = secret_header_names();
        let wzor = format!(
            r#"(?i)((?:^|[ \t])(?:-H(?:(?:[ \t]|\\\r?\n)*|=)|--header(?:(?:[ \t]|\\\r?\n)+|=))")({names}:[ \t]*)((?:\\\r?\n|\\.|[^"\\\r\n])+)(")"#
        );
        Regex::new(&wzor).expect("secret header double")
    });
    &RE
}

fn secret_header_single_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let names = secret_header_names();
        let wzor = format!(
            r#"(?i)((?:^|[ \t])(?:-H(?:(?:[ \t]|\\\r?\n)*|=)|--header(?:(?:[ \t]|\\\r?\n)+|=))')({names}:[ \t]*)([^'\r\n]+)(')"#
        );
        Regex::new(&wzor).expect("secret header single")
    });
    &RE
}

fn secret_header_unquoted_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let names = secret_header_names();
        let wzor = format!(
            r#"(?im)((?:^|[ \t])(?:-H(?:(?:[ \t]|\\\r?\n)*|=)|--header(?:(?:[ \t]|\\\r?\n)+|=)){names}:)((?:\\[^\r\n]|[^ \t\r\n;&|<>()$`\\])+)"#
        );
        Regex::new(&wzor).expect("secret header unquoted")
    });
    &RE
}

fn cookie_header_double_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?i)((?:^|[ \t])(?:-H(?:(?:[ \t]|\\\r?\n)*|=)|--header(?:(?:[ \t]|\\\r?\n)+|=))")((?:Set-)?Cookie:[ \t]*)([!#$%&'*+\-.^_`|~0-9A-Za-z]+=(?:\\\r?\n|\\.|[^"\\\r\n])*)(")"#,
        )
        .expect("cookie header double")
    });
    &RE
}

fn cookie_header_single_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)((?:^|[ \t])(?:-H(?:(?:[ \t]|\\\r?\n)*|=)|--header(?:(?:[ \t]|\\\r?\n)+|=))')((?:Set-)?Cookie:[ \t]*)([!#$%&'*+\-.^_`|~0-9A-Za-z]+=[^'\r\n]*)(')",
        )
        .expect("cookie header single")
    });
    &RE
}

fn cookie_header_unquoted_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?im)((?:^|[ \t])(?:-H(?:(?:[ \t]|\\\r?\n)*|=)|--header(?:(?:[ \t]|\\\r?\n)+|=))(?:Set-)?Cookie:[ \t]*)([!#$%&'*+\-.^_`|~0-9A-Za-z]+=(?:\\[^\r\n]|[^ \t\r\n;&|<>()$`\\])*)",
        )
        .expect("cookie header unquoted")
    });
    &RE
}

fn secret_header_inline_sep(c: char) -> bool {
    py_is_space(c) || matches!(c, ';' | '&' | '|' | '<' | '>' | '(' | ')')
}

fn inline_value_excluded(c: char) -> bool {
    py_is_space(c) || matches!(c, '"' | '\'' | ';' | '&' | '|' | '<' | '>' | '(' | ')' | '`' | '\\')
}

fn py_end_match(re: &Regex, s: &str) -> bool {
    if re.is_match(s) {
        return true;
    }
    if let Some(bez) = s.strip_suffix('\n') {
        return re.is_match(bez);
    }
    false
}

fn before_last_chars(s: &str, count: usize) -> String {
    s.chars()
        .rev()
        .take(count)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

fn inline_secret_value_end(s: &str, start: usize) -> Option<usize> {
    let mut v = start;
    while v < s.len() {
        let c = s[v..].chars().next().unwrap();
        if !inline_value_excluded(c) {
            v += c.len_utf8();
            continue;
        }
        if matches!(c, ';' | '&' | '|') {
            let next = s[v + c.len_utf8()..].chars().next();
            if next.is_none_or(secret_header_inline_sep) {
                break;
            }
            v += c.len_utf8();
            continue;
        }
        break;
    }
    if v == start { None } else { Some(v) }
}

fn redact_secret_header_inline(text: &str) -> String {
    let names = [
        "x-api-key",
        "x-goog-api-key",
        "api-key",
        "apikey",
        "x-api-token",
        "x-auth-token",
        "x-access-token",
    ];
    replace_scanning(text, |s, pos| {
        let mut matched_name = None;
        for name in names {
            if starts_with_ignore_ascii_case(&s[pos..], name) {
                matched_name = Some(name);
                break;
            }
        }
        let name = matched_name?;
        let mut p = pos + name.len();
        while p < s.len() && matches!(s[p..].chars().next().unwrap(), ' ' | '\t') {
            p += 1;
        }
        if p >= s.len() || !s[p..].starts_with(':') {
            return None;
        }
        p += 1;
        while p < s.len() && matches!(s[p..].chars().next().unwrap(), ' ' | '\t') {
            p += 1;
        }
        let header_end = p;
        let mut run_end = header_end;
        while run_end < s.len() && matches!(s[run_end..].chars().next().unwrap(), '<' | '(' | '&' | ';' | '|') {
            run_end += s[run_end..].chars().next().unwrap().len_utf8();
        }
        let mut koniec: Option<usize> = None;
        if run_end > header_end {
            let next_ok = run_end < s.len() && !secret_header_inline_sep(s[run_end..].chars().next().unwrap());
            if next_ok {
                koniec = inline_secret_value_end(s, run_end);
            }
        }
        if koniec.is_none() {
            koniec = inline_secret_value_end(s, header_end);
        }
        let match_end = koniec?;
        let group1 = &s[pos..header_end];
        let value = &s[header_end..match_end];
        let before = before_last_chars(&s[..pos], 32);
        let curl_empty = {
            static RE: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r#"(?i)(?:-H|--header)(?:[ \t]*|=)["']?\z"#).expect("curl empty"));
            py_end_match(&RE, &before)
        };
        let repl = if curl_empty || is_reference_value(value) || reference_at(s, header_end) {
            s[pos..match_end].to_owned()
        } else {
            format!("{group1}***")
        };
        Some((match_end, repl))
    })
}

fn cookie_pair_inline_end(s: &str, pos: usize) -> Option<usize> {
    let mut p = pos;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if c.is_ascii_alphanumeric()
            || matches!(
                c,
                '!' | '#' | '$' | '%' | '&' | '\'' | '*' | '+' | '-' | '.' | '^' | '_' | '`' | '|' | '~'
            )
        {
            p += c.len_utf8();
        } else {
            break;
        }
    }
    if p == pos || p >= s.len() || !s[p..].starts_with('=') {
        return None;
    }
    p += 1;
    if p < s.len() && s[p..].starts_with('\"') {
        let mut q = p + 1;
        while q < s.len() {
            let c = s[q..].chars().next().unwrap();
            if c == '"' {
                return Some(q + 1);
            }
            if c == '\r' || c == '\n' {
                break;
            }
            q += c.len_utf8();
        }
        return Some(p);
    }
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if !py_is_space(c) && !matches!(c, ';' | '\\' | '"' | '\'' | '`') {
            p += c.len_utf8();
            continue;
        }
        if c == '\'' {
            let next = s[p + 1..].chars().next();
            if let Some(n) = next
                && !(py_is_space(n) || matches!(n, '\'' | '"' | '`' | ';' | '&' | '|' | '<' | '>' | '(' | ')'))
            {
                p += 1;
                continue;
            }
        }
        break;
    }
    Some(p)
}

fn redact_cookie_header_inline(text: &str) -> String {
    replace_scanning(text, |s, pos| {
        if pos > 0
            && let Some(prev) = prev_char(s, pos)
            && py_is_word(prev)
        {
            return None;
        }
        let (set_matched, after_cookie) = if starts_with_ignore_ascii_case(&s[pos..], "Set-") {
            (true, pos + 4)
        } else {
            (false, pos)
        };
        if !starts_with_ignore_ascii_case(&s[after_cookie..], "Cookie:") {
            return None;
        }
        let mut p = after_cookie + 7;
        while p < s.len() && matches!(s[p..].chars().next().unwrap(), ' ' | '\t') {
            p += 1;
        }
        let header_end = p;
        let group1 = &s[pos..header_end];
        if let Some(mut p_end) = cookie_pair_inline_end(s, p) {
            loop {
                let save = p_end;
                if p_end < s.len() && s[p_end..].starts_with(';') {
                    let mut q = p_end + 1;
                    while q < s.len() && matches!(s[q..].chars().next().unwrap(), ' ' | '\t') {
                        q += 1;
                    }
                    if let Some(next_end) = cookie_pair_inline_end(s, q) {
                        p_end = next_end;
                        continue;
                    }
                }
                p_end = save;
                break;
            }
            let repl = format!("{group1}***");
            return Some((p_end, repl));
        }
        if set_matched {
            let mut q = p;
            while q < s.len() {
                let c = s[q..].chars().next().unwrap();
                if py_is_space(c)
                    || matches!(
                        c,
                        '\\' | '"' | '\'' | ';' | '&' | '|' | '<' | '>' | '(' | ')' | '$' | '`' | '*' | '='
                    )
                {
                    break;
                }
                q += c.len_utf8();
            }
            let len = s[p..q].chars().count();
            if len >= 16 {
                let next = s[q..].chars().next();
                let ok = next.is_none_or(|n| py_is_space(n) || n == ';');
                if ok {
                    let repl = format!("{group1}***");
                    return Some((q, repl));
                }
            }
        }
        None
    })
}

fn redact_header_credentials(text: &str) -> String {
    let mut t = secret_header_line_re()
        .replace_all(text, |caps: &Captures| redact_header_line_value(text, caps))
        .into_owned();
    t = secret_header_double_re()
        .replace_all(&t, |caps: &Captures| {
            let calosc = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let g3 = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            if is_reference_value(g3) {
                calosc.to_owned()
            } else {
                format!(
                    "{}{}***{}",
                    caps.get(1).map(|m| m.as_str()).unwrap_or(""),
                    caps.get(2).map(|m| m.as_str()).unwrap_or(""),
                    caps.get(4).map(|m| m.as_str()).unwrap_or("")
                )
            }
        })
        .into_owned();
    t = secret_header_single_re()
        .replace_all(&t, |caps: &Captures| {
            let calosc = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let g3 = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            if is_reference_value(g3) {
                calosc.to_owned()
            } else {
                format!(
                    "{}{}***{}",
                    caps.get(1).map(|m| m.as_str()).unwrap_or(""),
                    caps.get(2).map(|m| m.as_str()).unwrap_or(""),
                    caps.get(4).map(|m| m.as_str()).unwrap_or("")
                )
            }
        })
        .into_owned();
    t = secret_header_unquoted_re()
        .replace_all(&t, |caps: &Captures| {
            let calosc = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let g2 = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            if is_reference_value(g2) {
                calosc.to_owned()
            } else {
                format!("{}***", caps.get(1).map(|m| m.as_str()).unwrap_or(""))
            }
        })
        .into_owned();
    t = redact_secret_header_inline(&t);
    let snapshot = t.clone();
    t = cookie_header_line_re()
        .replace_all(&snapshot, |caps: &Captures| redact_header_line_value(&snapshot, caps))
        .into_owned();
    t = cookie_header_double_re()
        .replace_all(&t, |caps: &Captures| {
            format!(
                "{}{}***{}",
                caps.get(1).map(|m| m.as_str()).unwrap_or(""),
                caps.get(2).map(|m| m.as_str()).unwrap_or(""),
                caps.get(4).map(|m| m.as_str()).unwrap_or("")
            )
        })
        .into_owned();
    t = cookie_header_single_re()
        .replace_all(&t, |caps: &Captures| {
            format!(
                "{}{}***{}",
                caps.get(1).map(|m| m.as_str()).unwrap_or(""),
                caps.get(2).map(|m| m.as_str()).unwrap_or(""),
                caps.get(4).map(|m| m.as_str()).unwrap_or("")
            )
        })
        .into_owned();
    t = cookie_header_unquoted_re()
        .replace_all(&t, |caps: &Captures| {
            format!("{}***", caps.get(1).map(|m| m.as_str()).unwrap_or(""))
        })
        .into_owned();
    t = redact_cookie_header_inline(&t);
    t
}

// --------------------------------------------------------------------------- Telegram i URL

fn take_ascii_hex_chars(rest: &str, skip: usize, count: usize) -> Option<(usize, String)> {
    let mut it = rest.char_indices();
    for _ in 0..skip {
        it.next()?;
    }
    let mut byte_end = 0usize;
    for _ in 0..count {
        let (i, c) = it.next()?;
        if !c.is_ascii_hexdigit() {
            return None;
        }
        byte_end = i + c.len_utf8();
    }
    Some((byte_end, rest[..byte_end].to_owned()))
}

fn telegram_csi_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:\x1b|\\x1b|\\u001[bB]|\\033)\[[0-?]*[ -/]*[@-~]").expect("telegram csi"));
    &RE
}

fn telegram_boundary_candidates(s: &str, pos: usize) -> Vec<(usize, String, bool)> {
    let mut wynik = Vec::new();
    let rest = &s[pos..];
    // \\[nrtbfv]
    if rest.starts_with('\\')
        && let Some(c) = rest[1..].chars().next()
        && matches!(c, 'n' | 'r' | 't' | 'b' | 'f' | 'v')
    {
        wynik.push((pos + 1 + c.len_utf8(), rest[..1 + c.len_utf8()].to_owned(), false));
    }
    // \\xHH
    if rest.starts_with("\\x")
        && let Some((end, boundary)) = take_ascii_hex_chars(rest, 2, 2)
    {
        wynik.push((pos + end, boundary, false));
    }
    // \\uHHHH
    if rest.starts_with("\\u")
        && let Some((end, boundary)) = take_ascii_hex_chars(rest, 2, 4)
    {
        wynik.push((pos + end, boundary, false));
    }
    // \\UHHHHHHHH
    if rest.starts_with("\\U")
        && let Some((end, boundary)) = take_ascii_hex_chars(rest, 2, 8)
    {
        wynik.push((pos + end, boundary, false));
    }
    // %HH
    if rest.starts_with('%')
        && let Some((end, boundary)) = take_ascii_hex_chars(rest, 1, 2)
    {
        wynik.push((pos + end, boundary, false));
    }
    // CSI
    let moze_csi = rest.starts_with('\x1b')
        || rest.starts_with("\\x1b")
        || rest.starts_with("\\u001b")
        || rest.starts_with("\\u001B")
        || rest.starts_with("\\033");
    if moze_csi
        && let Some(m) = telegram_csi_re().find(rest)
        && m.start() == 0
    {
        wynik.push((pos + m.end(), m.as_str().to_owned(), true));
    }
    // zero-width boundary
    let lewa_ok = if pos == 0 {
        true
    } else {
        let prev = prev_char(s, pos).unwrap();
        !(prev.is_ascii_alphabetic() || prev == '_' || wartosc_cyfry(prev).is_some())
    };
    if lewa_ok {
        wynik.push((pos, String::new(), false));
    }
    wynik
}

fn try_telegram_at(s: &str, pos: usize) -> Option<(usize, String)> {
    let first = s[pos..].chars().next()?;
    let moze = first == '\\' || first == '%' || first == '\x1b' || first == 'b' || wartosc_cyfry(first).is_some();
    if !moze {
        return None;
    }
    let boundaries = telegram_boundary_candidates(s, pos);
    for (after_boundary, boundary, csi) in boundaries {
        let mut p = after_boundary;
        let bot = if s[p..].starts_with("bot") {
            p += 3;
            true
        } else {
            false
        };
        let id_start = p;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if wartosc_cyfry(c).is_some() {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        let id_len = s[id_start..p].chars().count();
        if id_len < 8 || p >= s.len() || !s[p..].starts_with(':') {
            continue;
        }
        let id = &s[id_start..p];
        p += 1;
        let body_start = p;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                p += c.len_utf8();
            } else {
                break;
            }
        }
        let body_len = s[body_start..p].chars().count();
        if body_len < 30 {
            continue;
        }
        let match_end = p;
        let boundary_len = boundary.chars().count();
        let zakaz = if boundary_len > 2 && !csi {
            let hex = match boundary.strip_prefix('%') {
                Some(rest) => rest,
                None => &boundary[2..],
            };
            match u32::from_str_radix(hex, 16) {
                Ok(v) if v > 0x10FFFF => true,
                Ok(v) => match char::from_u32(v) {
                    Some(c) => c.is_ascii_alphabetic() || c == '_' || wartosc_cyfry(c).is_some(),
                    None => false,
                },
                Err(_) => false,
            }
        } else {
            false
        };
        if zakaz {
            return Some((match_end, s[pos..match_end].to_owned()));
        }
        let repl = format!("{}{}{}:***", boundary, if bot { "bot" } else { "" }, id);
        return Some((match_end, repl));
    }
    None
}

fn redact_telegram_tokens(text: &str) -> String {
    replace_scanning(text, try_telegram_at)
}

fn db_connstr_scheme_at(s: &str, pos: usize) -> Option<usize> {
    let rest = &s[pos..];
    let mut end = None;
    for base in ["postgres", "mysql", "mongodb", "redis", "amqp"] {
        if starts_with_ignore_ascii_case(rest, base) {
            let mut p = pos + base.len();
            if base == "postgres" && starts_with_ignore_ascii_case(&s[p..], "ql") {
                p += 2;
            } else if base == "mongodb" && starts_with_ignore_ascii_case(&s[p..], "+srv") {
                p += 4;
            } else if (base == "redis" || base == "amqp") && starts_with_ignore_ascii_case(&s[p..], "s") {
                p += 1;
            }
            if s[p..].starts_with("://") {
                end = Some(p + 3);
                break;
            }
        }
    }
    end
}

fn try_db_connstr_at(s: &str, pos: usize) -> Option<(usize, String)> {
    let after_scheme = db_connstr_scheme_at(s, pos)?;
    let mut p = after_scheme;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if c == ':' || py_is_space(c) {
            break;
        }
        p += c.len_utf8();
    }
    if p >= s.len() || !s[p..].starts_with(':') {
        return None;
    }
    p += 1;
    let pw_start = p;
    let mut units = 0usize;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if c == '@' || py_is_space(c) {
            break;
        }
        if c == ':' {
            if s[p + 1..].starts_with("//") {
                break;
            }
            p += 1;
            units += 1;
            continue;
        }
        p += c.len_utf8();
        units += 1;
    }
    if units == 0 || p >= s.len() || !s[p..].starts_with('@') {
        return None;
    }
    let pw_end = p;
    let match_end = pw_end + 1;
    let group1 = &s[pos..pw_start];
    let pw = &s[pw_start..pw_end];
    let repl = if group1.ends_with("://:") && dsn_placeholder_fullmatch(pw) {
        s[pos..match_end].to_owned()
    } else {
        format!("{group1}***@")
    };
    Some((match_end, repl))
}

fn db_url_query_scheme_at(s: &str, pos: usize) -> Option<usize> {
    let rest = &s[pos..];
    let mut p_opt = None;
    for base in ["postgres", "mysql", "mariadb", "mongodb", "redis", "amqp"] {
        if starts_with_ignore_ascii_case(rest, base) {
            let mut p = pos + base.len();
            if base == "postgres" && starts_with_ignore_ascii_case(&s[p..], "ql") {
                p += 2;
            } else if (base == "redis" || base == "amqp") && starts_with_ignore_ascii_case(&s[p..], "s") {
                p += 1;
            }
            p_opt = Some(p);
            break;
        }
    }
    let mut p = p_opt?;
    if p < s.len() && s[p..].starts_with('+') {
        let mut q = p + 1;
        while q < s.len() {
            let c = s[q..].chars().next().unwrap();
            if c.is_ascii_alphanumeric() {
                q += c.len_utf8();
            } else {
                break;
            }
        }
        if q > p + 1 {
            p = q;
        }
    }
    if s[p..].starts_with("://") { Some(p + 3) } else { None }
}

fn query_pw_key_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)[?&;](?:(?:ssl)?password|passwd|pwd)=").expect("query pw key"));
    &RE
}

fn is_query_template_value(value: &str) -> bool {
    value.starts_with('{') || value.starts_with("${") || is_userinfo_placeholder(value)
}

fn sibling_key_at(s: &str, pos: usize) -> bool {
    if pos >= s.len() || !s[pos..].starts_with(';') {
        return false;
    }
    let mut p = pos + 1;
    if p >= s.len() {
        return false;
    }
    let c = s[p..].chars().next().unwrap();
    if !(c.is_ascii_alphabetic() || c == '_') {
        return false;
    }
    p += c.len_utf8();
    while p < s.len() {
        let d = s[p..].chars().next().unwrap();
        if d.is_ascii_alphanumeric() || matches!(d, '_' | '.' | '-') {
            p += d.len_utf8();
        } else {
            break;
        }
    }
    p < s.len() && s[p..].starts_with('=')
}

fn mask_query_params(query: &str) -> String {
    let mut out = String::new();
    let mut pos = 0usize;
    while let Some(m) = query_pw_key_re().find(&query[pos..]) {
        let key_end = pos + m.end();
        let mut head_end = key_end;
        while head_end < query.len() {
            let c = query[head_end..].chars().next().unwrap();
            if matches!(c, ';' | '&' | '#') || py_is_space(c) || matches!(c, '"' | '\'' | '<' | '>') {
                break;
            }
            head_end += c.len_utf8();
        }
        let head = &query[key_end..head_end];
        out.push_str(&query[pos..key_end]);
        if is_query_template_value(head) && sibling_key_at(query, head_end) {
            out.push_str(head);
            pos = head_end;
            continue;
        }
        let mut rest_end = head_end;
        while rest_end < query.len() {
            let c = query[rest_end..].chars().next().unwrap();
            if matches!(c, '&' | '#') || py_is_space(c) || matches!(c, '"' | '\'' | '<' | '>') {
                break;
            }
            rest_end += c.len_utf8();
        }
        if rest_end == head_end && is_query_template_value(head) {
            out.push_str(head);
        } else if rest_end > key_end {
            out.push_str("***");
        }
        pos = rest_end;
        if pos >= query.len() {
            break;
        }
    }
    out.push_str(&query[pos.min(query.len())..]);
    out
}

fn try_db_url_query_at(s: &str, pos: usize) -> Option<(usize, String)> {
    let after_scheme = db_url_query_scheme_at(s, pos)?;
    let mut p = after_scheme;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if py_is_space(c) || c == '?' || c == '#' {
            break;
        }
        if c == ':' {
            if s[p + 1..].starts_with("//") {
                break;
            }
            p += 1;
            continue;
        }
        p += c.len_utf8();
    }
    if p >= s.len() || !s[p..].starts_with('?') {
        return None;
    }
    p += 1;
    let query_start = p;
    while p < s.len() {
        let c = s[p..].chars().next().unwrap();
        if py_is_space(c) || matches!(c, '#' | '"' | '<' | '>') {
            break;
        }
        p += c.len_utf8();
    }
    if p == query_start {
        return None;
    }
    let match_end = p;
    let repl = mask_query_params(&s[pos..match_end]);
    Some((match_end, repl))
}

const KONIEC_HOSTA: &str = r"\.?(?::\d+)?/";

fn webhook_branch_res() -> &'static [Regex] {
    static RE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        let host_end = KONIEC_HOSTA;
        let p1 = format!(
            r#"(?i)\A(https?://hooks\.slack(?:-gov)?\.com{host_end}workflows/[A-Z0-9]+/[A-Z0-9]+/\d+/)([A-Za-z0-9]{{8,}})"#
        );
        let p2 = format!(
            r#"(?i)\A(https?://hooks\.slack(?:-gov)?\.com{host_end}(?:services|workflows|triggers)/[A-Z0-9]+/[A-Z0-9]+/)([A-Za-z0-9]{{8,}})"#
        );
        let p3 = format!(
            r#"(?i)\A(https?://(?:canary\.|ptb\.|www\.)?discord(?:app)?\.com{host_end}api/(?:v\d+/)?webhooks/\d+/)([\w-]{{8,}})"#
        );
        let p4 = format!(
            r#"(?i)\A(https?://[A-Za-z0-9.-]*\.?(?:webhook\.office\.com{host_end}webhookb2|outlook\.office\.com{host_end}webhook)/)([\w@/%+=-]{{8,}})"#
        );
        vec![
            Regex::new(&p1).expect("webhook 1"),
            Regex::new(&p2).expect("webhook 2"),
            Regex::new(&wzor_py(&p3)).expect("webhook 3"),
            Regex::new(&wzor_py(&p4)).expect("webhook 4"),
        ]
    });
    RE.as_slice()
}

/// Podpisany adres przepływu Azure. Wzorzec z wieloma długimi powtórzeniami zajmuje z pamięciami wątków kilkadziesiąt
/// MB, więc powstaje dopiero dla takiego hosta.
fn webhook_azure_re(adres: &str) -> Option<&'static Regex> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        let host_end = KONIEC_HOSTA;
        let wzor = format!(
            r#"(?i)\A(https?://[A-Za-z0-9.-]+\.(?:logic\.azure\.com|api\.powerplatform\.com){host_end}(?:[^\s?#"'<>/]{{1,128}}/){{0,8}}workflows/[^\s?#"'<>]{{1,512}}?\?(?:[^\s#"'<>]{{0,1024}}?&)?sig=)([A-Za-z0-9_%-]{{8,}})"#
        );
        Regex::new(&wzor_py(&wzor)).expect("webhook azure")
    });
    let host = adres.split_once("://")?.1.split('/').next()?.to_ascii_lowercase();
    (host.contains(".logic.azure.com") || host.contains(".api.powerplatform.com")).then(|| &*RE)
}

fn try_webhook_at(s: &str, pos: usize) -> Option<(usize, String)> {
    if !(starts_with_ignore_ascii_case(&s[pos..], "http://") || starts_with_ignore_ascii_case(&s[pos..], "https://")) {
        return None;
    }
    for (idx, re) in (webhook_branch_res().iter())
        .chain(webhook_azure_re(&s[pos..]))
        .enumerate()
    {
        let Some(caps) = re.captures(&s[pos..]) else { continue };
        let m0 = caps.get(0)?;
        let prefix = caps.get(1)?.as_str();
        let secret = caps.get(2)?.as_str();
        if idx == 1 {
            let after_prefix = &s[pos + prefix.len()..];
            let mut q = 0usize;
            let mut count = 0usize;
            while q < after_prefix.len() {
                let c = after_prefix[q..].chars().next().unwrap();
                if wartosc_cyfry(c).is_some() {
                    q += c.len_utf8();
                    count += 1;
                } else {
                    break;
                }
            }
            if count > 0 && after_prefix[q..].starts_with('/') {
                continue;
            }
        }
        let match_end = pos + m0.end();
        let repl = format!("{prefix}{}", mask_token(secret));
        return Some((match_end, repl));
    }
    None
}

fn redact_db_url_query_passwords(text: &str) -> String {
    replace_scanning(text, try_db_url_query_at)
}

fn url_bare_token_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r#"(?i)((?:https?|wss?|git|ssh|ftp|ftps|sftp)://)([^\s:@/"]{8,})(@[^\s]+)"#,
        ))
        .expect("url bare token")
    });
    &RE
}

fn url_userinfo_pair_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&wzor_py(r#"(//)([^/\s?#@"]+)@"#)).expect("url userinfo pair"));
    &RE
}

fn redact_userinfo_passwords(text: &str) -> String {
    url_userinfo_pair_re()
        .replace_all(text, |caps: &Captures| {
            let calosc = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let g1 = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let g2 = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let (user, sep, password) = match g2.split_once(':') {
                Some((u, p)) => (u, true, p),
                None => (g2, false, ""),
            };
            if !sep || password.is_empty() || is_userinfo_placeholder(password) {
                return calosc.to_owned();
            }
            format!("{g1}{user}:***@")
        })
        .into_owned()
}

fn redact_url_credentials(text: &str) -> String {
    let mut t = replace_scanning(text, try_db_connstr_at);
    t = redact_db_url_query_passwords(&t);
    t = replace_scanning(&t, try_webhook_at);
    t = url_bare_token_re()
        .replace_all(&t, |caps: &Captures| {
            let g1 = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let g2 = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let g3 = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            format!("{g1}{}{g3}", mask_token(g2))
        })
        .into_owned();
    redact_userinfo_passwords(&t)
}

fn network_path_userinfo_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(r#"(//)([^/\s?#@:"]+):([^/\s?#@"]{8,})@"#)).expect("network path userinfo")
    });
    &RE
}

fn redact_network_path_userinfo(text: &str) -> String {
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut search = 0usize;
    while search < text.len() {
        let Some(rel) = text[search..].find("//") else { break };
        let start = search + rel;
        let lewa_ok = match prev_char(text, start) {
            None => true,
            Some(prev) => py_is_space(prev) || matches!(prev, '"' | '\'' | '=' | '(' | '`' | ',' | '['),
        };
        if !lewa_ok {
            search = next_char_boundary(text, start);
            continue;
        }
        let Some(caps) = network_path_userinfo_re().captures(&text[start..]) else {
            search = next_char_boundary(text, start);
            continue;
        };
        let m = match caps.get(0) {
            Some(m) if m.start() == 0 => m,
            _ => {
                search = next_char_boundary(text, start);
                continue;
            }
        };
        let g1 = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let g2 = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let g3 = caps.get(3).map(|m| m.as_str()).unwrap_or("");
        let match_end = start + m.end();
        let repl = if is_userinfo_placeholder(g3) {
            text[start..match_end].to_owned()
        } else {
            format!("{g1}{g2}:***@")
        };
        out.push_str(&text[cursor..start]);
        out.push_str(&repl);
        cursor = match_end;
        search = match_end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn jwt_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"eyJ[A-Za-z0-9_-]{10,}(?:\.[A-Za-z0-9_=-]{4,}){0,2}").expect("jwt"));
    &RE
}

fn redact_webapp_links(text: &str) -> String {
    replace_scanning(text, |s, pos| {
        let rest = &s[pos..];
        if rest.starts_with("hermes-session=") {
            if let Some(prev) = prev_char(s, pos)
                && (prev.is_ascii_alphanumeric() || matches!(prev, '_' | '-'))
            {
                return None;
            }
            let token_start = pos + "hermes-session=".len();
            let mut p = token_start;
            while p < s.len() {
                let c = s[p..].chars().next().unwrap();
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                    p += c.len_utf8();
                } else {
                    break;
                }
            }
            if s[token_start..p].chars().count() >= 20 {
                return Some((p, "hermes-session=***".to_owned()));
            }
            return None;
        }
        if rest.starts_with("/webapp/launch#") {
            let after_hash = pos + "/webapp/launch#".len();
            let mut prefiks_koniec = None;
            // (?:[^\s#]*?&)?ticket= jest zachłanne: najpierw szuka &ticket=
            // z tokenem >= 20, a dopiero potem ticket= na początku.
            let mut q = after_hash;
            while q < s.len() {
                let c = s[q..].chars().next().unwrap();
                if py_is_space(c) || c == '#' {
                    break;
                }
                if c == '&' && s[q + 1..].starts_with("ticket=") {
                    let token_start = q + 1 + "ticket=".len();
                    let mut t = token_start;
                    while t < s.len() {
                        let d = s[t..].chars().next().unwrap();
                        if d.is_ascii_alphanumeric() || matches!(d, '_' | '-') {
                            t += d.len_utf8();
                        } else {
                            break;
                        }
                    }
                    if s[token_start..t].chars().count() >= 20 {
                        prefiks_koniec = Some((token_start, t));
                        break;
                    }
                }
                q += c.len_utf8();
            }
            if prefiks_koniec.is_none() && s[after_hash..].starts_with("ticket=") {
                let token_start = after_hash + "ticket=".len();
                let mut t = token_start;
                while t < s.len() {
                    let d = s[t..].chars().next().unwrap();
                    if d.is_ascii_alphanumeric() || matches!(d, '_' | '-') {
                        t += d.len_utf8();
                    } else {
                        break;
                    }
                }
                if s[token_start..t].chars().count() >= 20 {
                    prefiks_koniec = Some((token_start, t));
                }
            }
            let (token_start, t) = prefiks_koniec?;
            let prefix = &s[pos..token_start];
            return Some((t, format!("{prefix}***")));
        }
        None
    })
}

fn form_body_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r"\A[A-Za-z_][A-Za-z0-9_.-]*=[^&\s]*(?:&[A-Za-z_][A-Za-z0-9_.-]*=[^&\s]*)+\z",
        ))
        .expect("form body")
    });
    &RE
}

const SENSITIVE_QUERY_PARAMS: &[&str] = &[
    "access_token",
    "refresh_token",
    "id_token",
    "token",
    "api_key",
    "apikey",
    "client_secret",
    "password",
    "auth",
    "jwt",
    "session",
    "secret",
    "key",
    "code",
    "signature",
    "x-amz-signature",
    "x-goog-signature",
    "sig",
    "usertoken",
];

fn redact_query_string(query: &str) -> String {
    if query.is_empty() {
        return String::new();
    }
    let mut out: Vec<String> = Vec::new();
    for pair in query.split('&') {
        if let Some(pos) = pair.find('=') {
            let key = &pair[..pos];
            let lower = key.to_lowercase();
            if SENSITIVE_QUERY_PARAMS.contains(&lower.as_str()) {
                out.push(format!("{key}=***"));
                continue;
            }
        }
        out.push(pair.to_owned());
    }
    out.join("&")
}

fn redact_form_body(text: &str) -> String {
    if text.is_empty() || text.contains('\n') || !text.contains('&') {
        return text.to_owned();
    }
    let stripped = text.trim_matches(|c: char| py_is_space(c));
    if !form_body_re().is_match(stripped) {
        return text.to_owned();
    }
    redact_query_string(stripped)
}

fn redact_phone_numbers(text: &str) -> String {
    replace_scanning(text, |s, pos| {
        if !s[pos..].starts_with('+') {
            return None;
        }
        if let Some(prev) = prev_char(s, pos)
            && (prev.is_ascii_alphanumeric() || prev == '_' || prev == '.')
        {
            return None;
        }
        let after_plus = pos + 1;
        if after_plus >= s.len() {
            return None;
        }
        let first = s[after_plus..].chars().next().unwrap();
        if !matches!(first, '1'..='9') {
            return None;
        }
        let digits_start = after_plus + first.len_utf8();
        let mut digits = Vec::new();
        let mut p = digits_start;
        while p < s.len() {
            let c = s[p..].chars().next().unwrap();
            if wartosc_cyfry(c).is_some() {
                digits.push((p, c));
                p += c.len_utf8();
            } else {
                break;
            }
        }
        if digits.len() < 6 {
            return None;
        }
        let max_k = digits.len().min(14);
        let mut wybrany = None;
        for k in (6..=max_k).rev() {
            let end_pos = digits[k - 1].0 + digits[k - 1].1.len_utf8();
            let next = s[end_pos..].chars().next();
            let ok = next.is_none_or(|n| !n.is_ascii_alphanumeric());
            if ok {
                wybrany = Some(end_pos);
                break;
            }
        }
        let end_pos = wybrany?;
        let phone_chars: Vec<char> = s[pos..end_pos].chars().collect();
        let keep = if phone_chars.len() <= 8 { 2 } else { 4 };
        let mut repl = String::new();
        for c in &phone_chars[..keep] {
            repl.push(*c);
        }
        repl.push_str("****");
        for c in &phone_chars[phone_chars.len() - keep..] {
            repl.push(*c);
        }
        Some((end_pos, repl))
    })
}

fn kv_connstr_gate_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&wzor_py(r"(?i)(?:password|pwd)\s*=")).expect("kv connstr gate"));
    &RE
}

fn kv_connstr_companion_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r#"(?i)(?:^|[\s;"'])(?:host|server|data\s+source|address|addr|network\s+address|user\s*id|uid|user(?:name)?|database|dbname|hostaddr|initial\s+catalog|port)[ \t]*="#,
        ))
        .expect("kv companion")
    });
    &RE
}

fn kv_semicolon_field_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&wzor_py(
            r"(?i);[ \t]*(?:host|server|data\s+source|address|addr|network\s+address|user\s*id|uid|user(?:name)?|database|dbname|hostaddr|initial\s+catalog|port|password|pwd|driver|encrypt|pooling|integrated\s+security|trusted_connection|trustservercertificate|sslmode|ssl\s+mode|timeout|connect(?:ion)?\s+timeout|application\s+name|search\s+path)[ \t]*=",
        ))
        .expect("kv semicolon")
    });
    &RE
}

fn kv_closes_wrapper(line: &[char], j: usize) -> bool {
    j + 1 >= line.len() || " \t\r\n,;)]}>/.+&|".contains(line[j + 1])
}

fn kv_value_end(line: &[char], i: usize, semicolon: bool) -> usize {
    let n = line.len();
    if i >= n {
        return i;
    }
    let c = line[i];
    if semicolon {
        if c == '{' {
            let mut j = i + 1;
            while j < n {
                if line[j] == '}' {
                    if j + 1 < n && line[j + 1] == '}' {
                        j += 2;
                        continue;
                    }
                    return j + 1;
                }
                j += 1;
            }
            return n;
        }
        if c == '"' || c == '\'' {
            let mut j = i + 1;
            while j < n {
                if line[j] == c {
                    if j + 1 < n && line[j + 1] == c {
                        j += 2;
                        continue;
                    }
                    return j + 1;
                }
                j += 1;
            }
            return n;
        }
        let mut j = i;
        while j < n
            && line[j] != ';'
            && line[j] != '\r'
            && line[j] != '\n'
            && !((line[j] == '"' || line[j] == '\'') && kv_closes_wrapper(line, j))
        {
            j += 1;
        }
        while j > i && (line[j - 1] == ' ' || line[j - 1] == '\t') {
            j -= 1;
        }
        return j;
    }
    if c == '"' || c == '\'' {
        let mut j = i + 1;
        while j < n {
            if line[j] == '\\' {
                j += 2;
                continue;
            }
            if line[j] == c {
                return j + 1;
            }
            j += 1;
        }
        return n;
    }
    let mut j = i;
    while j < n {
        if line[j] == '\\' {
            j += 2;
            continue;
        }
        if matches!(line[j], ' ' | '\t' | '\r' | '\n')
            || ((line[j] == '"' || line[j] == '\'') && kv_closes_wrapper(line, j))
        {
            break;
        }
        j += 1;
    }
    j.min(n)
}

fn splitlines_keepends(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        cur.push(c);
        let is_break = matches!(
            c,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if is_break {
            if c == '\r' && i + 1 < chars.len() && chars[i + 1] == '\n' {
                cur.push('\n');
                i += 2;
            } else {
                i += 1;
            }
            out.push(std::mem::take(&mut cur));
        } else {
            i += 1;
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn find_kv_pw_match(chars: &[char], from: usize) -> Option<(usize, usize, usize)> {
    let mut i = from;
    while i < chars.len() {
        let lewa_ok = i == 0 || py_is_space(chars[i - 1]) || matches!(chars[i - 1], ';' | '"' | '\'');
        if !lewa_ok {
            i += 1;
            continue;
        }
        let mut key_len = 0usize;
        if i + 8 <= chars.len() {
            let cand: String = chars[i..i + 8].iter().collect();
            if cand.eq_ignore_ascii_case("password") {
                key_len = 8;
            }
        }
        if key_len == 0 && i + 3 <= chars.len() {
            let cand: String = chars[i..i + 3].iter().collect();
            if cand.eq_ignore_ascii_case("pwd") {
                key_len = 3;
            }
        }
        if key_len == 0 {
            i += 1;
            continue;
        }
        let mut p = i + key_len;
        while p < chars.len() && (chars[p] == ' ' || chars[p] == '\t') {
            p += 1;
        }
        if p >= chars.len() || chars[p] != '=' {
            i += 1;
            continue;
        }
        let eq_pos = p;
        p += 1;
        while p < chars.len() && (chars[p] == ' ' || chars[p] == '\t') {
            p += 1;
        }
        return Some((i, p, eq_pos));
    }
    None
}

fn redact_kv_connection_line(line: &str) -> String {
    if !kv_connstr_gate_re().is_match(line) || !kv_connstr_companion_re().is_match(line) {
        return line.to_owned();
    }
    let semicolon = kv_semicolon_field_re().is_match(line);
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut pos = 0usize;
    let mut scanned = 0usize;
    let mut search_from = 0usize;
    while let Some((m_start, m_end, eq_pos)) = find_kv_pw_match(&chars, search_from) {
        search_from = m_end;
        if m_start < scanned {
            continue;
        }
        let vstart = m_end;
        let vend = kv_value_end(&chars, vstart, semicolon);
        let value: String = chars[vstart..vend].iter().collect();
        if value.is_empty()
            || (!semicolon && matches!(chars[m_end - 1], ' ' | '\t') && !matches!(chars[eq_pos - 1], ' ' | '\t'))
        {
            continue;
        }
        scanned = vend;
        let masked = if chars[vstart] == '{' && semicolon {
            "{***}".to_owned()
        } else if matches!(chars[vstart], '"' | '\'') && vend > vstart + 1 && chars[vend - 1] == chars[vstart] {
            let q = chars[vstart];
            format!("{q}***{q}")
        } else {
            "***".to_owned()
        };
        push_chars(&mut out, &chars[pos..vstart]);
        out.push_str(&masked);
        pos = vend;
    }
    if out.is_empty() {
        return line.to_owned();
    }
    push_chars(&mut out, &chars[pos..]);
    out
}

fn redact_kv_connection_strings(text: &str) -> String {
    let mut out = String::new();
    for line in splitlines_keepends(text) {
        out.push_str(&redact_kv_connection_line(&line));
    }
    out
}

#[cfg(test)]
mod testy {
    use super::*;

    /// Wzorce kluczy są przepisane z tego commitu Hermesa: po jego podbiciu trzeba je porównać z nowym wydaniem.
    #[test]
    fn pin_hermesa() {
        let manifest = include_str!("../../../vendor/natywne.yaml");
        let commit = manifest
            .lines()
            .skip_while(|l| l.trim_end() != "hermes:")
            .skip(1)
            .take_while(|l| l.is_empty() || l.starts_with(char::is_whitespace))
            .find_map(|l| l.trim_start().strip_prefix("commit:"));
        assert_eq!(commit.map(str::trim), Some("a6a705983d77be85fa50121eb5f7768f4f6c321d"));
    }

    #[test]
    fn utajnij_chowa_klucze_i_karty_a_zwykle_liczby_zostawia() {
        for (tekst, wynik) in [
            ("", ""),
            ("Cześć, żółć! 😀 e\u{0301}", "Cześć, żółć! 😀 e\u{0301}"),
            (
                concat!("-----BEGIN ", "PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----"),
                "[REDACTED PRIVATE KEY]",
            ),
            ("klucz pk_live_AAAAAAAAAAAAAAAAAAAAAAAA", "klucz [ukryte]"),
            ("karta 4111 1111 1111 1111 koniec", "karta [ukryte] koniec"),
            ("numer 4111 1111 1111 1112", "numer 4111 1111 1111 1112"),
            ("numer 12345678901234567890", "numer 12345678901234567890"),
        ] {
            assert_eq!(utajnij(tekst), wynik);
        }
    }

    #[test]
    fn utajnij_krok_chowa_hasla_a_licznik_tokenow_zostawia() {
        for (tekst, wynik) in [
            ("Bearer abcdefgh1234", "Bearer [ukryte]"),
            ("https://user:haslo123@example.com", "https://user:[ukryte]@example.com"),
            ("max_tokens: 4096", "max_tokens: 4096"),
        ] {
            assert_eq!(utajnij_krok(tekst), wynik);
        }
    }

    #[test]
    fn dluga_odpowiedz_bez_sekretow_zostaje_cala_a_sekret_na_koncu_znika() {
        // 27.12: raport pomocnika (96 kB ścieżek i zdań) wracał jako sam `[redaction-unavailable]`
        let wiersz = "- [utrzymanie.rs](file:///home/jaro/praca/audyt-kodu/rust/jarvo-panel/src/utrzymanie.rs#L20-L32): funkcja `sprzataj_stare` powtarza pętlę z `rejestr.rs`\n";
        let mut tekst = wiersz.repeat(1500);
        assert!(tekst.len() > 200_000);
        tekst.push_str("api_key = abcd1234efgh\n");
        let wynik = utajnij_krok(&tekst);
        assert!(wynik.starts_with(wiersz));
        assert_eq!(wynik.matches(wiersz).count(), 1500);
        assert!(
            wynik.ends_with("api_key = [ukryte]\n"),
            "{}",
            &wynik[wynik.len() - 60..]
        );
    }

    #[test]
    fn ciag_z_kreskami_i_kropkami_bez_sekretu_zostaje_caly() {
        // krótki tekst (jeden długi adres albo lista nazw) i długi: oba bez sekretu, oba mają wrócić bez zmian
        let ciag = "raport-2026.12.27-os-floty.wersja-319.".repeat(60);
        assert_eq!(utajnij_krok(&ciag), ciag);
        let dlugi = format!("{}\n", ciag).repeat(40);
        assert!(dlugi.len() > 64 * 1024);
        assert_eq!(utajnij_krok(&dlugi), dlugi);
    }

    #[test]
    fn wzorce_kroku_zaczynaja_sie_na_granicy_slowa() {
        for (tekst, wynik) in [
            // początek trafienia w środku słowa nie jest granicą, więc nic nie znika
            ("żtoken=abcd1234", "żtoken=abcd1234"),
            ("xbearer abcdefgh12345678", "xbearer abcdefgh12345678"),
            // po odrzuconym trafieniu następne na granicy dalej znika
            (
                "żtoken=abcd1234 moj-token=abcd1234",
                "żtoken=abcd1234 moj-token=[ukryte]",
            ),
            ("Bearer abcdefgh12345678", "Bearer [ukryte]"),
            (
                "https://jan:tajnehaslo@example.com/x",
                "https://jan:[ukryte]@example.com/x",
            ),
        ] {
            assert_eq!(utajnij_krok(tekst), wynik, "{tekst}");
        }
    }

    #[test]
    fn poufny_krok_tylko_dla_plikow_z_sekretami() {
        for (tekst, poufny) in [
            ("cat ~/.ssh/id_rsa", true),
            ("open /home/test/.env", true),
            ("state.db-wal", true),
            ("/proc/123/environ", true),
            ("cat ~/.ssh/config", false),
            ("cat ~/.ssh/id_ed25519.pub", false),
            ("echo Cześć", false),
        ] {
            assert_eq!(poufny_krok(tekst), poufny, "{tekst}");
        }
    }
}

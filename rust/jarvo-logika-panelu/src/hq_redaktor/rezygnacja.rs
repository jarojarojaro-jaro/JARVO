//! Czy właściciel odpuścił sprawę, którą nazwał. Kod zamyka ją tylko wtedy, gdy cała wypowiedź mówi o rezygnacji:
//! każde słowo spoza list niżej może być poleceniem („Drop the logo into the OOBE form and send it”), a wtedy decyduje
//! model, który i tak dostaje tę wiadomość. Niesłusznie zamknięte pytanie znika bez śladu, niezamknięte tylko czeka.

use std::sync::LazyLock;

use regex::Regex;

use super::{Dopisek, KONIEC_ZDANIA, bez_ogonkow, ta_sama_nazwa, zaprzeczone};

/// Właściciel machnął ręką na sprawę, którą nazwał.
static ODPUSCIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)\b(?:
            jeba[cć]\b|wyjeban\w*(?:\ na)?\b|w\ dup(?:ie|e)\b|odpu(?:szcz|ś)\w*|olać\b|olej(?:my)?\b|olewa\w*|daruj\w*
            |rezygn\w*(?:\ ze?)?\b|nie\ (?:robi|bierze|wchodzi)(?:my|ę)(?:\ w)?\b|od[łl]o[żz]on\w*|wstrzyman\w*
            |niczego\ w\ tej\ sprawie|daj(?:my)?\ spok[óo]j(?:\ ze?)?\b
            |drop(?:p(?:ing|ed))?\b|skip(?:p(?:ing|ed))?\b|forget(?:ting)?(?:\ about)?\b|cancel\w*|postpon\w*
            |let['’]?s\ not(?:\ (?:do|enter|submit|join|fund|bother(?:\ with)?|apply(?:\ (?:for|to))?|pay(?:\ for)?))?\b
            |(?:we|i)(?:['’]?re|['’]?m|\ are|\ am)\ not\ (?:doing|entering|joining|submitting|funding|interested(?:\ in)?
                |applying(?:\ (?:for|to))?|paying(?:\ for)?|going(?:\ (?:for|(?:ahead\ )?with|to\ (?:do|enter|join|submit|fund)))?)\b
            |not\ interested(?:\ in)?\b|never\ ?mind\b|giv(?:e|ing)\ up(?:\ on)?\b|not\ worth\b|on\ hold\b|off\b
        )",
    )
    .expect("stały wzorzec")
});
/// „Takie sprawy odpuszczamy”: mówi o wszystkim, co wymienił wyżej.
static TAKIE_SPRAWY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:takie|te|obie|wszystkie) (?:\w+ )?(?:sprawy|rzeczy|tematy) (?:odpuszcz|odkład|odklad|olewa|wstrzym)|\b(?:drop|skip|cancel|forget|postpone) (?:(?:both|all) of (?:them|these|those)|(?:these|those|such|both) (?:things|matters|topics|cases|projects))\b",
    )
    .expect("stały wzorzec")
});
/// Praca, którą właściciel zleca albo sam prowadzi, w zdaniu obok „takie sprawy odpuszczamy”.
static ROBOTA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:(?:z|do)?r[oó]b(?:i\w*|my|cie)?|dzia[łl]a(?:my|j\w*)|wy(?:[śs]lij|sy[łl]a\w*)\w*|fundu\w*|p[łl]a[ćc]\w*|zap[łl]a[ćc]\w*|op[łl]a[ćc]\w*|startuj\w*|sk[łl]ada(?:my|j\w*)|(?:do)?ko[ńn]cz\w*|let['’]?s \w+|keep\w*|send|submit|finish|fund|pay|build)\b")
        .expect("stały wzorzec")
});
/// Rzecz idzie dokądś, a nie do kosza: „skip to OOBE”, „drop it to OOBE”, „drop OOBE off”.
static PRZENOSI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:skip|drop|cancel)\w*(?: (?:it|this|that|them))? to\b|\bdrop\b.*\boff\b")
        .expect("stały wzorzec")
});
/// Powód rezygnacji po spójniku: „bo za drogo”.
static POWOD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:bo|poniewa[żz]|gdy[żz]|because|cuz)\b[^,;.!\n]*").expect("stały wzorzec"));
static KONIEC_CZLONU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[,;:!?()\[\]„”“"\n]+|\.+(?:\s|$)|\s[-–—]\s"#).expect("stały wzorzec"));
static WYRAZ: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{N}](?:[\p{L}\p{N}.'’_-]*[\p{L}\p{N}])?").expect("stały wzorzec"));
/// Człon obok rezygnacji, który niczego nie zleca: powód, zakaz albo skupienie się na czym innym.
static NIC_NIE_ZLECA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)^(?:(?:i|a|and|so|to)\ )?(?:nie|nic|nigdy|not?|nothing|never|(?:do|ca|wo)n['’]?t|(?:i|we)\ (?:do|ca|wo)n['’]?t
            |szkoda|za\ (?:drog|du[żz]|p[óo][źz]n)\w*|bez\ sensu|skupi\w*\ si[ęe]\ na|too\ \w+$|(?:it['’]?s\ )?a?\ ?waste\ of|focus(?:ing)?\ on)\b",
    )
    .expect("stały wzorzec")
});
/// Zakaz, który jednak popędza albo coś zleca: „nie czekaj”, „nic więcej, tylko wyślij”.
static JEDNAK_ZLECA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:zapom\w*|czeka\w*|zwleka\w*|tylko|ale|lecz|i|a|wait|hesitate|delay|only|just|but|and|then|until|before|without)\b")
        .expect("stały wzorzec")
});
/// Kilka słów, które razem niczego nie zlecają, a osobno mogłyby: „do odwołania”, „zgłoszenie do”.
static ZWROT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)\b(?:na\ razie|na\ dobre|do\ (?:odwo[łl]ania|jego\ s[łl]owa)|for\ (?:now|good|the\ moment)|szkoda\ czasu(?:\ na)?
            |(?:zg[łl]oszeni|udzia[łl]|wynik|publikacj|konkurs|start|prac)\w*\ (?:do|na|w|we|z|przy|nad)
            |(?:contest|application|submission|entry|results?)\ (?:for|to|on|of|in))\b",
    )
    .expect("stały wzorzec")
});
/// Pojedyncze słowa (bez ogonków), które przy rezygnacji nic nie znaczą: zaimki, przysłówki i nazwy rodzaju sprawy.
static OBOJETNE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)^(?:
            to|ten|ta|te|tego|tej|tym|ta|tych|temu|cal[aeiy]\w*|sobie|se|mi|z|ze|o|juz|narazie|razie|jednak|dobra|ok|okej|no|prosze|dzieki
            |total\w*|calk\w*|zupeln\w*|definitywn\w*|teraz|dzis|dzisiaj|jest|sa|zostaje|zostaja|ich|je|go|nim|nimi|ja|my|mam|mamy|kurwa
            |i|a|oraz|ani|tez|takze|przekazuje|decyzj\w+|wlasciciel\w*
            |spraw[aey]?|temat\w*|konkurs\w*|projekt\w*|hackathon\w*|hakaton\w*|start(?:u|em|y)?|wynik\w*|publikacj\w*|zgloszeni\w*|pomysl\w*
            |the|an|this|that|these|those|it|them|all|whole|entire|our|my|your|we|i['’]?m|we['’]?re|it['’]?s|that['’]?s|is|are|was|be|being
            |just|okay|yeah|yes|please|now|today|anymore|completely|totally|entirely|altogether|too|also|and|or|put|call|calling
            |thing|things|stuff|contest|competition|project|application|submission|idea|grant|buildathon|entry|results?
        )$",
    )
    .expect("stały wzorzec")
});
static SPOJNIK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:i|a|oraz|ani|and|or|the)$").expect("stały wzorzec"));

/// Czy w tej wiadomości właściciel w ogóle coś odpuszcza: sito na tysiące wiadomości przed porównywaniem nazw.
pub fn cos_odpuszcza(d: &Dopisek) -> bool {
    ODPUSCIL.is_match(&d.tekst) || TAKIE_SPRAWY.is_match(&d.tekst)
}

fn wymienia(tekst: &str, nazwy: &[String]) -> bool {
    super::SLOWO.find_iter(tekst).any(|m| {
        let s = bez_ogonkow(m.as_str());
        nazwy.iter().any(|n| ta_sama_nazwa(n, &s))
    })
}

/// Wiadomość mówi o rezygnacji i wymienia sprawę: model musi ją zobaczyć, choć kod sam niczego z niej nie zamyka.
pub(super) fn moze_odpuszcza(d: &Dopisek, nazwy: &[String]) -> bool {
    cos_odpuszcza(d) && wymienia(&d.tekst, nazwy)
}

/// Właściciel odpuścił sprawę o jednej z tych nazw.
pub(super) fn odpuszcza(d: &Dopisek, nazwy: &[String]) -> bool {
    if !cos_odpuszcza(d) || !wymienia(&d.tekst, nazwy) {
        return false;
    }
    if let Some(m) = TAKIE_SPRAWY.find(&d.tekst) {
        return !zaprzeczone(&d.tekst[..m.start()]) && wymienione_wyzej(&d.tekst, m.start(), nazwy);
    }
    if d.tekst.chars().count() <= 120 && !d.tekst.contains('?') {
        return rezygnuje(&d.tekst, nazwy);
    }
    // „jebać to” w długiej wiadomości mówi o tym, co stoi w tym samym zdaniu, a pytanie niczego nie rozstrzyga
    let mut od = 0;
    let granice = super::KONCE_ZDAN.find_iter(&d.tekst).map(|m| (m.start(), m.end()));
    granice.chain([(d.tekst.len(), d.tekst.len())]).any(|(koniec, dalej)| {
        let zdanie = &d.tekst[od..koniec];
        let pytanie = d.tekst[koniec..dalej].contains('?') || zdanie.contains('?');
        od = dalej;
        !pytanie && rezygnuje(zdanie, nazwy)
    })
}

/// Sprawy stoją przed „takie sprawy odpuszczamy” albo na liście pod spodem, w zdaniu, które niczego nie zleca.
fn wymienione_wyzej(tekst: &str, gdzie: usize, nazwy: &[String]) -> bool {
    let punkt = |l: &str| {
        l.trim_start()
            .starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '*' | '•'))
    };
    super::KONCE_ZDAN
        .split(&tekst[..gdzie])
        .chain(tekst[gdzie..].lines().skip(1).filter(|l| punkt(l)))
        .flat_map(|z| z.split([',', ';']))
        .any(|z| wymienia(z, nazwy) && !ROBOTA.is_match(z))
}

/// Co mówi jeden człon wypowiedzi.
#[derive(Debug, PartialEq)]
enum Czlon {
    /// Powód, zakaz, grzeczność albo inna sprawa z nazwy.
    Obojetny,
    /// Sama nazwa sprawy: „OOBE”, „start Jarodeva”.
    Temat,
    /// Rezygnacja z tej sprawy.
    Odpuszczona,
    /// Rezygnacja z „tego”, czyli z tematu, który padł wcześniej.
    OdpuszczoneTo,
    /// Cokolwiek innego, na przykład polecenie.
    Inny,
}

/// Zdanie mówi, że sprawa jest odpuszczona, i nic poza tym. Gdy choć raz temu przeczy („nie odpuszczamy”) albo coś
/// zleca, rozstrzyga model.
fn rezygnuje(zdanie: &str, nazwy: &[String]) -> bool {
    // decyzję właściciela przekazuje czasem Operator: „[Operator] Konkurs…”
    let zdanie = match zdanie
        .trim_start()
        .strip_prefix("[Operator")
        .and_then(|z| z.split_once(']'))
    {
        Some((_, dalej)) => dalej,
        None => zdanie,
    };
    let zdanie = &*POWOD.replace_all(zdanie, "");
    if PRZENOSI.is_match(zdanie) || ODPUSCIL.find_iter(zdanie).any(|m| zaprzeczone(&zdanie[..m.start()])) {
        return false;
    }
    let (mut temat, mut odpuszczona, mut od) = (false, false, 0);
    let granice = KONIEC_CZLONU.find_iter(zdanie).map(|m| (m.start(), m.end()));
    for (koniec, dalej) in granice.chain([(zdanie.len(), zdanie.len())]) {
        match czlon(zdanie, od, koniec, nazwy) {
            Czlon::Obojetny => {}
            Czlon::Temat => temat = true,
            Czlon::Odpuszczona => odpuszczona = true,
            Czlon::OdpuszczoneTo => odpuszczona |= temat,
            Czlon::Inny => return false,
        }
        od = dalej;
    }
    odpuszczona
}

fn czlon(zdanie: &str, od: usize, koniec: usize, nazwy: &[String]) -> Czlon {
    let tekst = &zdanie[od..koniec];
    let trafy: Vec<_> = ODPUSCIL.find_iter(tekst).map(|m| m.range()).collect();
    let zwroty: Vec<_> = ZWROT.find_iter(tekst).map(|m| m.range()).collect();
    if trafy.is_empty() && NIC_NIE_ZLECA.is_match(tekst.trim()) {
        return if JEDNAK_ZLECA.is_match(&tekst.trim()[1..]) || wymienia(tekst, nazwy) {
            Czlon::Inny
        } else {
            Czlon::Obojetny
        };
    }
    let wyrazy: Vec<_> = WYRAZ.find_iter(tekst).collect();
    // w tekście samymi wersalikami wielka litera nie znaczy nazwy
    let wielkie = zdanie.chars().any(char::is_lowercase);
    let nazwa = |i: usize| -> Option<bool> {
        let m = wyrazy.get(i)?;
        let t = m.as_str();
        if wymienia(t, nazwy) {
            return Some(true);
        }
        let wersaliki = t.chars().count() > 1 && t.chars().all(|c| c.is_uppercase() || c.is_numeric());
        let duza = wielkie && t.starts_with(char::is_uppercase);
        // słowo na początku zdania ma wielką literę zawsze, także „Fund” i „Wyślij”
        let nazwane = duza && (wersaliki || !KONIEC_ZDANIA.is_match(&zdanie[..od + m.start()]));
        let domena = t.split('.').nth(1).is_some_and(|k| k.starts_with(char::is_alphabetic));
        (nazwane || domena).then_some(false)
    };
    let (mut ta, mut inna, mut zaimek) = (false, false, false);
    // od ostatniej nazwy: czy była z tej sprawy i czy stały po niej tylko spójniki
    let mut poprzednia: Option<(bool, bool)> = None;
    for (i, m) in wyrazy.iter().enumerate() {
        let t = m.as_str();
        let w = |z: &[std::ops::Range<usize>]| z.iter().any(|r| r.start < m.end() && m.start() < r.end);
        if w(&trafy) || (w(&zwroty) && nazwa(i) != Some(true)) {
            poprzednia = poprzednia.map(|(n, _)| (n, false));
            continue;
        }
        let male = bez_ogonkow(t);
        let przed = i.checked_sub(1).map(|p| wyrazy[p].as_str().to_lowercase());
        let po_spojniku = przed.as_deref().is_some_and(|p| SPOJNIK.is_match(p));
        let wyliczenie = || wyrazy.get(i + 1).is_some_and(|n| SPOJNIK.is_match(n.as_str())) && nazwa(i + 2).is_some();
        if !wymienia(t, nazwy) && OBOJETNE.is_match(&male) {
            // „Is OOBE cancelled” to pytanie, a „skip it and start OOBE” i „call OOBE” polecenia
            let czynnosc = matches!(&*male, "start" | "call" | "calling" | "put" | "grant" | "project");
            if (i == 0 && matches!(&*male, "is" | "are" | "was"))
                || (czynnosc && (po_spojniku || (trafy.is_empty() && matches!(&*male, "call" | "calling" | "put"))))
            {
                return Czlon::Inny;
            }
            zaimek |= matches!(&*male, "it" | "them");
            if !SPOJNIK.is_match(&male) {
                poprzednia = poprzednia.map(|(n, _)| (n, false));
            }
            continue;
        }
        let ktora = match nazwa(i) {
            Some(n) => n,
            None if t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-')) => continue,
            None if i == 0 && wielkie && t.starts_with(char::is_uppercase) && wyliczenie() => false,
            None => return Czlon::Inny,
        };
        // „the PDF for OOBE” to inna rzecz, a „OOBE i Fireworks” albo „Pi Next” to nazwy obok siebie
        if zaimek || poprzednia.is_some_and(|(n, obok)| !obok && !(n && ktora)) {
            return Czlon::Inny;
        }
        poprzednia = Some((ktora, true));
        ta |= ktora;
        inna |= !ktora;
    }
    match (trafy.is_empty(), ta, inna) {
        (true, true, _) => Czlon::Temat,
        (true, false, _) | (false, false, true) => Czlon::Obojetny,
        (false, true, _) => Czlon::Odpuszczona,
        (false, false, false) => Czlon::OdpuszczoneTo,
    }
}

#[cfg(test)]
mod testy {
    use super::super::odpuszczone;
    use super::*;

    const KARTA: &str = "Czy fundujemy portfel w OOBE?";

    fn d(t: &str) -> [Dopisek; 1] {
        [Dopisek {
            tekst: t.to_owned(),
            ..Dopisek::default()
        }]
    }

    #[test]
    fn zdanie_ktore_cos_zleca_nie_zamyka_sprawy() {
        for t in [
            // z przeglądu
            "Drop the logo into the OOBE form and send it",
            "We're not going to miss OOBE, fund the wallet",
            "Cancel my meeting, OOBE comes first",
            // każdy angielski wzorzec w zdaniu, które każe robić
            "Drop it into the OOBE folder",
            "Drop that to OOBE",
            "Drop OOBE off at the bank",
            "drop everything and finish OOBE",
            "Forget the meeting, do OOBE",
            "forget the cost and fund OOBE",
            "Send the form and forget about OOBE",
            "Skip the intro and send the OOBE application",
            "skip to OOBE",
            "Skip it and do OOBE",
            "Skip it and call OOBE",
            "call OOBE, never mind the hour",
            "skip it and start OOBE",
            "Let's not waste time, submit OOBE",
            "let's not lose OOBE",
            "Let's not forget OOBE",
            "We're not doing enough for OOBE",
            "We are not entering without a wallet, fund OOBE",
            "I'm not interested in excuses, submit OOBE",
            "Not interested in the refund, OOBE goes first",
            "Never mind the price, fund OOBE",
            "Never mind, OOBE is on",
            "Cancel the PDF for OOBE and send the new one",
            "Cancel it for OOBE",
            "Cancel OOBE and resubmit it",
            "Cancel OOBE. Fund the wallet.",
            "cancel the old OOBE subscription and buy the new one",
            "Call off the meeting, OOBE first",
            "Turn notifications off, finish OOBE",
            "I'm giving up my evening for OOBE",
            "Don't give up on OOBE",
            "Not worth waiting, submit OOBE",
            "The music is on hold, pay for OOBE",
            "OOBE isn't on hold",
            "OOBE is no longer on hold",
            "Postpone the call, OOBE has a deadline",
            "Postpone OOBE until we have the logo",
            "Submit and skip the OOBE intro",
            "CANCEL THE MEETING AND FUND OOBE",
            "should we skip OOBE",
            "is OOBE cancelled",
            "Drop us a line about OOBE",
            "OOBE: skip the logo and send it",
            "Cancel the OOBE invoice, pay by card",
            "we're going ahead with OOBE, skip the call",
            // to samo po polsku
            "Jebać koszty, fundujemy OOBE",
            "Jebać to spotkanie, OOBE ma pierwszeństwo",
            "Odpuść spotkanie, zrób OOBE",
            "odpuść wstęp i wyślij OOBE",
            "Olej formularz, wyślij OOBE mailem",
            "Daruj sobie wstęp i wyślij zgłoszenie do OOBE",
            "Nie robimy przerwy, kończymy OOBE",
            "Mam odłożone pieniądze na OOBE",
            "Wstrzymane płatności puść dla OOBE",
            "Dajmy spokój z testem, wyślij OOBE",
            "mam w dupie koszty, rób OOBE",
            "Rezygnuję z logo w OOBE",
            "OOBE odłożone do jutra",
            "Nie wchodzimy w szczegóły, wyślij OOBE",
            "Odpuszczamy Fireworks, OOBE robimy",
            "Odpuszczamy Fireworks i robimy OOBE",
            "Odpuszczamy OOBE, nie zapomnij wysłać loga",
            "OOBE odpuszczamy, ale portfel zasil",
            "Takie sprawy odpuszczamy, OOBE robimy",
            "OOBE robimy, a takie sprawy odpuszczamy",
            "czy odpuszczamy OOBE",
            "Długa wiadomość o wszystkim, co dziś zrobiłeś, i o tym, co jeszcze przed nami w tym tygodniu. Odpuszczamy OOBE? Nie wiem, daj znać.",
        ] {
            assert!(!odpuszczone(KARTA, &d(t)), "{t}");
        }
        // model dalej dostaje taką wiadomość, bo mówi o tej sprawie i o rezygnacji
        assert!(moze_odpuszcza(
            &d("Cancel my meeting, OOBE comes first")[0],
            &["oobe".to_owned()]
        ));
    }

    #[test]
    fn sama_rezygnacja_zamyka_sprawe() {
        for t in [
            "drop OOBE",
            "Drop the whole OOBE thing.",
            "OOBE: drop it",
            "forget about OOBE",
            "Skip OOBE for now",
            "let's not enter OOBE",
            "We're not going for OOBE",
            "we are not going ahead with OOBE",
            "I'm not interested in OOBE",
            "OOBE is not worth it",
            "OOBE is cancelled",
            "Call off OOBE",
            "call OOBE off",
            "put OOBE on hold",
            "postpone OOBE, no time",
            "giving up on OOBE",
            "Skip OOBE and Fireworks",
            "Skip OOBE because it is too expensive",
            "Yes, cancel OOBE, focus on Fireworks",
            "odpuszczamy OOBE i Fireworks",
            "Fireworks i OOBE odpuszczamy",
            "OOBE na razie odpuszczamy",
            "OOBE, jebać to",
            "jebać OOBE",
            "olewamy OOBE",
            "nie wchodzimy w OOBE",
            "nie bierzemy udziału w OOBE",
            "wyjebane na OOBE",
            "daruj sobie OOBE",
            "dajmy spokój z OOBE",
            "OOBE wstrzymane do odwołania",
            "odpuszczamy OOBE, szkoda czasu",
            "odpuszczamy OOBE bo za drogo",
            "Odpuszczamy zgłoszenie do OOBE, nic nie wysyłaj",
            "[Operator] OOBE odłożone do jego słowa.",
            "OOBE i Fireworks: takie sprawy odpuszczamy",
            "OOBE and Fireworks: skip both of them",
            "OOBE and Fireworks. Drop these projects for now",
            "Dobra robota dziś, wszystko działa, raporty czytam rano i wieczorem, tak trzymaj dalej, jest coraz lepiej. Odpuszczamy OOBE. Resztę omówimy jutro.",
        ] {
            assert!(odpuszczone(KARTA, &d(t)), "{t}");
        }
    }
}

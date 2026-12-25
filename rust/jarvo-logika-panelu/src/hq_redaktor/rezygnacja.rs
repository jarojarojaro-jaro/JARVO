//! Czy właściciel odpuścił sprawę, którą nazwał. Kod zamyka ją tylko wtedy, gdy całe zdanie jest rezygnacją z niej i
//! niczym więcej: musi pasować do wzoru od początku do końca. Każde słowo spoza wzoru („Cancel the OOBE call”) oddaje
//! decyzję modelowi, który i tak dostaje tę wiadomość. Niesłusznie zamknięte pytanie znika bez śladu, a niezamknięte
//! tylko czeka, dlatego wzór ma zostać krótki.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::{Dopisek, bez_ogonkow, ta_sama_nazwa};

/// Sito: jakakolwiek rezygnacja w wiadomości, także ta, o której zdecyduje model.
static MOZE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)\b(?:jeba[cć]|wyjeban|w\ dup[ie]|odpu(?:szcz|[śs][cć])|ola[ćc]\b|olej(?:my)?\b|olewa|daruj|rezygn|spok[óo]j
            |nie\ (?:rob|bior|bierz|wchodz)|od[łl][oó][żz]|odk[łl]ad|wstrzym|niczego\ w\ tej\ sprawie
            |drop|skip|forget|cancel|postpon|let['’]?s\ not|not\ (?:doing|going|entering|joining|interested|worth)
            |never\ ?mind|giv(?:e|ing)\ up|call(?:ing)?\ .*off\b|off\b|on\ hold)",
    )
    .expect("stały wzorzec")
});
/// Zdanie, które jest samą rezygnacją. Tekst jest małymi literami i bez ogonków, a `@` to nazwa sprawy.
static SAMA_REZYGNACJA: LazyLock<Regex> = LazyLock::new(|| {
    // po polsku
    let kiedy = "(?:na razie|narazie|juz|jednak|totalnie|calkiem)";
    let rzecz = "(?:(?:ten|ta|te|to) )?(?:(?:konkurs|hackathon|hakaton|temat|sprawe|start)(?:u|em|ie|y)? )?@(?:(?: i| oraz)? @)*";
    let z_rzecza = "(?:jebac|olac|olej(?:my)?|olewa(?:m|my)|odpuszcza(?:m|my|j|jmy)|odpusc(?:my|ic)?|daruj(?:my)? sobie|rezygnuj(?:e|emy|my)? z\
        |daj(?:my)? spokoj z|nie rob(?:ie|imy)|nie (?:biore|bierzemy) udzialu w|nie wchodz(?:e|imy) w|(?:mam )?wyjebane na)";
    let po_rzeczy = "(?:jebac to|olac to|olej(?:my)? to|olewa(?:m|my)|(?:takie sprawy )?odpuszcza(?:m|my)|odpusc(?:my)?(?: to)?|rezygnuj(?:e|emy)\
        |nie rob(?:ie|imy)(?: tego)?|(?:jest )?odlozon[aey] do (?:odwolania|jego slowa)|jest odlozon[aey])";
    let powod = "(?:nic nie wysylaj|nie chce tego|szkoda czasu|za drogo|nie warto|bez sensu)";
    let pl = format!(
        "(?:dobra,? )?(?:nie chce mi sie, )?(?:(?:{kiedy} )?{z_rzecza} {rzecz}|(?:wyniki na )?{rzecz}[,:.]? (?:{kiedy} )?{po_rzeczy})\
         (?: {kiedy})?(?: ich w dupe)?(?:[,.] {powod})?"
    );
    // po angielsku
    let rzecz =
        "(?:(?:the|this|that) )?(?:whole )?@(?:(?: and)? @)*(?: (?:contest|hackathon|buildathon|competition|thing))?";
    let nie = "(?:doing|entering|joining|interested in|going for|going ahead with|going to (?:do|enter|join))";
    let z_rzecza = format!(
        "(?:drop|skip|cancel|postpone|call off|forget(?: about)?|giv(?:e|ing) up on|let'?s not (?:do|enter|join)\
         |(?:we're|we are|i'm|i am) not {nie}|not interested in)"
    );
    let po_rzeczy =
        "(?:(?:drop|skip|cancel|postpone|forget) it|never ?mind|not worth it|is (?:off|on hold|not worth it))";
    let powod = "(?:never ?mind|not worth it|too expensive|waste of time|no time|skip it|don't send anything)";
    let en = format!(
        "(?:(?:ok|okay|yes),? )?(?:{z_rzecza} {rzecz}|(?:put {rzecz} on hold|call {rzecz} off)|{rzecz}[,:.]? {po_rzeczy})\
         (?: for now)?(?:[,.] {powod})?"
    );
    Regex::new(&format!("^(?:{pl}|{en})[.!]*$")).expect("stały wzorzec")
});
/// „Dwie sprawy z briefu: OOBE i start Jarodeva.”, a zaraz po tym „Takie sprawy odpuszczamy.”
static WYLICZENIE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[^:@]*\b(?:sprawy|rzeczy|tematy|things|matters|topics)\b[^:@]*: .*@").expect("stały wzorzec")
});
static TAKIE_SPRAWY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:(?:na ?razie )?(?:takie|te|obie|wszystkie) (?:sprawy|rzeczy|tematy) (?:odpuszczamy|odkladamy|olewamy|wstrzymujemy)(?: totaln\w+)?|(?:drop|skip|postpone) (?:both|these)(?: for now)?)(?:, (?:skupiamy sie na|focus on) [^,;:@]*)?[.!]*$",
    )
    .expect("stały wzorzec")
});
/// Zdanie, które cofa albo ogranicza to przed nim.
static ODWOLUJE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:ale|albo|jednak|choc|chociaz|chyba|a moze|nie|but|or|actually|unless|although|maybe|no|wait)\b")
        .expect("stały wzorzec")
});
static ZDANIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^.!?\n]+(?:[.!?]+[^\s.!?][^.!?\n]*)*[.!?]*").expect("stały wzorzec"));
/// Słowo albo cały adres strony: „enigmalabz.com” to jedna nazwa.
static WYRAZ: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:[\w-]+\.)+(?:com|pl|app|dev|ai|io|org|net)\b|[^\W_]+").expect("stały wzorzec"));

/// Czy w tej wiadomości właściciel w ogóle coś odpuszcza: sito na tysiące wiadomości przed porównywaniem nazw.
pub fn cos_odpuszcza(d: &Dopisek) -> bool {
    MOZE.is_match(&d.tekst)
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

/// Tekst do porównania ze wzorem: małe litery bez ogonków, pojedyncze spacje, a zamiast nazwy sprawy `@`.
fn do_wzoru(tekst: &str, nazwy: &[String]) -> String {
    let tekst = bez_ogonkow(tekst).replace('’', "'").replace('@', "#");
    let tekst = WYRAZ.replace_all(&tekst, |c: &Captures<'_>| {
        if wymienia(&c[0], nazwy) {
            "@".to_owned()
        } else {
            c[0].to_owned()
        }
    });
    tekst.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Właściciel odpuścił sprawę o jednej z tych nazw.
pub(super) fn odpuszcza(d: &Dopisek, nazwy: &[String]) -> bool {
    if !moze_odpuszcza(d, nazwy) {
        return false;
    }
    // decyzję właściciela przekazuje czasem Operator: „[Operator] Konkurs…”
    let tekst = d.tekst.trim_start().trim_start_matches("[Operator]");
    let zdania: Vec<String> = ZDANIE.find_iter(tekst).map(|m| do_wzoru(m.as_str(), nazwy)).collect();
    let z_nazwa: Vec<usize> = (0..zdania.len()).filter(|&i| zdania[i].contains('@')).collect();
    // sprawa w dwóch zdaniach to już nie sama rezygnacja
    let [i] = z_nazwa[..] else { return false };
    // „Opcje: 1. Odpuszczamy OOBE.”, „Agent napisał:” i „Odpuszczamy OOBE. Albo nie…” to nie decyzja
    if zdania[..i].iter().any(|z| z.ends_with(':')) || zdania.get(i + 1).is_some_and(|z| ODWOLUJE.is_match(z)) {
        return false;
    }
    if WYLICZENIE.is_match(&zdania[i]) && zdania.get(i + 1).is_some_and(|z| TAKIE_SPRAWY.is_match(z)) {
        return true;
    }
    // w krótkiej wiadomości drugie zdanie mówi zwykle o tym samym: „Cancel OOBE. Fund the wallet?”
    if tekst.chars().count() <= 120 {
        SAMA_REZYGNACJA.is_match(&do_wzoru(tekst, nazwy))
    } else {
        SAMA_REZYGNACJA.is_match(&zdania[i])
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
            // ze sprawdzenia: rezygnacja z czegoś przy sprawie albo wiadomość o niej
            "Cancel the OOBE call",
            "OOBE, cancel our call",
            "Skip the OOBE KYC",
            "Cancel the OOBE Zoom",
            "cancel the OOBE VPS",
            "OOBE results postponed",
            "We're off to OOBE",
            "Cancel OOBE. Fund the wallet?",
            "Wyniki OOBE odłożone",
            // ze sprawdzenia rundy 2: opcja do wyboru, warunek, cytat i odwołanie w następnym zdaniu
            "Chcę, żebyś policzył koszt każdej z opcji, zanim cokolwiek ruszysz, bo nie wiem jeszcze, którą wybrać:\n1. Odpuszczamy OOBE.\n2. Zasilamy portfel kwotą 20 USD.",
            "Jeśli do piątku nie odpiszą na naszą wiadomość w sprawie zasad konkursu i terminu wypłaty nagrody, to:\nodpuszczamy OOBE",
            "Przeczytaj, co wczoraj napisał mi agent w sprawie konkursu, bo nie jestem pewien, czy ma rację w tej sprawie:\nOdpuszczamy OOBE.\nMoim zdaniem to błąd.",
            "Długo się nad tym zastanawiałem i liczyłem koszty wejścia razem z czasem całej floty na przygotowanie. Odpuszczamy OOBE. Albo nie, jednak zasil portfel.",
            "Skip OOBE_KYC",
            "Odpuść rozmowę z OOBE",
            "Odpuszczamy OOBE KYC",
            "odpuszczamy spotkanie OOBE",
            "Odpuszczamy OOBE. Zasil portfel?",
            // sąsiednie: rzecz sprawy, warunek, drugie zdanie, przejęzyczenie organizatora
            "Skip the OOBE wallet",
            "Skip OOBE 2",
            "cancel the OOBE-call",
            "Cancel OOBE - call them first",
            "skip oobe.pdf",
            "Postpone the OOBE submission",
            "OOBE is cancelled",
            "OOBE is postponed",
            "Skip OOBE if they ask for money",
            "were not doing OOBE",
            "forget OOBE rules",
            "Cancel OOBE @call",
            "OOBE wstrzymane",
            "Odpuszczamy portfel OOBE",
            "Odpuszczamy OOBE do piątku",
            "Odpuszczamy logo na OOBE",
            "Nie robimy OOBE bez logo",
            "OOBE odpuszczamy dopiero po wyniku",
            "Olej OOBE i wyślij Fireworks",
            // rezygnacja z dodatkiem: rozstrzyga model
            "Skip OOBE because it is too expensive",
            "Skip OOBE and Fireworks",
            "odpuszczamy OOBE bo za drogo",
            "Dwie sprawy: OOBE i Fireworks. Takie sprawy odpuszczamy, ale OOBE robimy",
            "Dwie sprawy z briefu: OOBE i Fireworks. Takie sprawy odpuszczamy, ale portfel zasil",
            "Two things from the brief: OOBE and Fireworks. Drop both intros and send it",
            "Dobra robota dziś, wszystko działa, raporty czytam rano i wieczorem, tak trzymaj dalej, jest coraz lepiej. Odpuszczamy OOBE. Portfel OOBE zasil jutro.",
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
            "OOBE is on hold",
            "Call off OOBE",
            "call OOBE off",
            "put OOBE on hold",
            "postpone OOBE, no time",
            "giving up on OOBE",
            "Yes, cancel OOBE!",
            "Two things from the brief: OOBE and Fireworks. Drop both for now.",
            "odpuszczamy OOBE",
            "OOBE na razie odpuszczamy",
            "OOBE, jebać to",
            "OOBE. Jebać to.",
            "jebać OOBE",
            "olewamy OOBE",
            "nie wchodzimy w OOBE",
            "nie bierzemy udziału w OOBE",
            "wyjebane na OOBE",
            "daruj sobie OOBE",
            "dajmy spokój z OOBE",
            "Rezygnujemy z konkursu OOBE",
            "odpuszczamy OOBE, szkoda czasu",
            "[Operator] OOBE odłożone do jego słowa.",
            "Dwie sprawy z briefu: OOBE i Fireworks. Na razie takie sprawy odpuszczamy.",
            "Dobra robota dziś, wszystko działa, raporty czytam rano i wieczorem, tak trzymaj dalej, jest coraz lepiej. Odpuszczamy OOBE. Resztę omówimy jutro.",
        ] {
            assert!(odpuszczone(KARTA, &d(t)), "{t}");
        }
        // kilka nazw z jednej karty
        for t in ["Skip OOBE and Fireworks", "odpuszczamy Fireworks i OOBE"] {
            assert!(odpuszczone("Konkursy OOBE i Fireworks czekają", &d(t)), "{t}");
        }
    }
}

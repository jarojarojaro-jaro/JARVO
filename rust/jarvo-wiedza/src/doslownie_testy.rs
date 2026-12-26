use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

static NR: AtomicU32 = AtomicU32::new(0);

struct Proba {
    kat: PathBuf,
    rozmowy: Connection,
    db: Connection,
    stan: PathBuf,
}

impl Proba {
    fn nowa() -> Self {
        let kat = std::env::temp_dir().join(format!(
            "doslownie-{}-{}",
            std::process::id(),
            NR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&kat);
        let stan = kat.join("state");
        std::fs::create_dir_all(&stan).unwrap();
        let rozmowy = Connection::open(stan.join("rozmowy.db")).unwrap();
        rozmowy
            .execute_batch(
                "CREATE TABLE watki(id TEXT PRIMARY KEY, rodzaj TEXT NOT NULL DEFAULT 'zwykly', usuniety_at REAL, koordynator TEXT NOT NULL DEFAULT 'jarvo');
                 CREATE TABLE wpisy(id TEXT PRIMARY KEY, watek_id TEXT, rodzaj TEXT, tekst TEXT, dane TEXT NOT NULL DEFAULT '{}', utworzony_at REAL);
                 INSERT INTO watki(id) VALUES('a'), ('b');
                 INSERT INTO watki(id, koordynator) VALUES('op', 's:op'), ('gpu', 's:gpu');",
            )
            .unwrap();
        let db = Connection::open(stan.join("wiedza.db")).unwrap();
        // cały test dzieje się po tym, jak panel zaczął oznaczać wklejki
        db.execute_batch(
            "CREATE TABLE meta(klucz TEXT PRIMARY KEY, wartosc TEXT); INSERT INTO meta VALUES('slowa_od', '0')",
        )
        .unwrap();
        Self { kat, rozmowy, db, stan }
    }

    fn pisze(&self, watek: &str, dzien: &str, tekst: &str) {
        self.pisze_z(watek, dzien, tekst, "{}");
    }

    fn pisze_z(&self, watek: &str, dzien: &str, tekst: &str, dane: &str) {
        let kiedy = NaiveDate::parse_from_str(dzien, "%Y-%m-%d")
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let id = format!("e{}", NR.fetch_add(1, Ordering::Relaxed));
        self.rozmowy
            .execute(
                "INSERT INTO wpisy VALUES(?1, ?2, 'wlasciciel', ?3, ?4, ?5)",
                params![id, watek, tekst, dane, kiedy.and_utc().timestamp() as f64],
            )
            .unwrap();
    }

    fn odswiez(&self, wszystko: bool) {
        odswiez(&self.db, &self.stan, wszystko);
    }

    /// `notatka`: (dzień, treść) jedynej pokazanej notatki.
    fn pytaj_z(&self, q: &str, notatka: (&str, &str), rozmowy_z: &[&str]) -> Vec<Zdanie> {
        let pytanie = Pytanie {
            tekst: q,
            poprzednie: &[],
            rozmowy_z,
            tlo: true,
        };
        znajdz(&self.db, &self.stan, &pytanie, || {
            vec![Notatka::nowa(notatka.0, notatka.1)]
        })
    }

    fn teksty(&self, q: &str) -> Vec<String> {
        let zdania = self.pytaj_z(q, ("", ""), &[]);
        zdania.into_iter().map(|z| z.tekst).collect()
    }
}

impl Drop for Proba {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.kat);
    }
}

#[test]
fn zdanie_wchodzi_gdy_notatki_milcza_albo_sa_starsze_a_przy_pytaniu_o_slowa_zawsze() {
    let p = Proba::nowa();
    p.pisze(
        "a",
        "2026-12-18",
        "wigilia do 13, 25 i 26 zamkniete. napisz maila do klientow",
    );
    p.pisze("a", "2026-12-19", "wigilia zamkniete czy nie");
    p.odswiez(true);
    let zdanie = "wigilia do 13, 25 i 26 zamkniete. napisz maila do klientow";
    let q = "wigilia: zamknięte czy nie?";
    let ile = |dzien: &str, tresc: &str| p.pytaj_z(q, (dzien, tresc), &[]).len();
    assert_eq!(p.teksty(q), [zdanie]);
    assert_eq!(
        ile("2026-12-20", "Piekarnia w Gdyni.\nWigilia u Kasi.\nLodówka zamknięta."),
        1
    );
    assert_eq!(ile("2026-12-20", "W wigilię zamknięte od 13."), 0);
    assert_eq!(ile("2026-12-01", "W wigilię zamknięte cały dzień."), 1);
    let kiedy = p.pytaj_z(
        "co mówiłem o wigilii i kiedy zamknięte",
        ("2026-12-20", "W wigilię zamknięte od 13."),
        &[],
    );
    assert_eq!(
        (kiedy.len(), kiedy[0].tekst.as_str(), &kiedy[0].kiedy[..10]),
        (1, zdanie, "2026-12-18")
    );
    assert!(blok(&kiedy, true)[1].starts_with("- 2026-12-18") && blok(&[], true).is_empty());
}

/// 24.12.2026: właściciel napisał o 2:12, że zużył reset limitu, a Operator 19 godzin później kazał mu szukać przycisku.
#[test]
fn operator_widzi_ze_reset_limitu_juz_byl() {
    let p = Proba::nowa();
    for (dzien, tekst) in [
        ("2026-12-10", "mamy jeszcze sporo do zrobienia w panelu"),
        ("2026-12-12", "claude ma zrobic nowa strone w panelu"),
        ("2026-12-14", "czy mamy juz nowe konto claude"),
        ("2026-12-15", "panel ma pokazywac limit u nas od razu"),
        ("2026-12-16", "wiec nie jest jeszcze gotowe"),
    ] {
        p.pisze("op", dzien, tekst);
    }
    for i in 0..60 {
        p.pisze(
            "op",
            "2026-12-16",
            &format!("zadanie {i} dziala, robimy dalej numer {}", i + 1),
        );
    }
    let zdanie = "limit reset ale widze ze u nas w panelu jeszce sie nie pkazuje wiec nie jest realtime";
    p.pisze("op", "2026-12-24", zdanie);
    p.odswiez(true);
    let szkic = "**NAJPIERW PILNE** Theo pisze, że darmowy reset limitu Claude wygasa ok. 9:15 rano. Zajrzyj w ustawienia \
                 Claude, zakładka zużycie, czy masz przycisk resetu. Jeśli jest, kliknij go dopiero rano przed 9:00, a nie teraz.";
    for q in [
        "czy mamy jeszcze reset Claude",
        "do we still have the claude reset?",
        "kiedy byl reset limitu",
        szkic,
    ] {
        let zdania = p.pytaj_z(
            q,
            ("2026-12-20", "Reset limitu Claude jest raz w tygodniu."),
            &["s:op", JARVO],
        );
        assert!(
            zdania
                .iter()
                .any(|z| z.tekst == zdanie && z.kiedy.starts_with("2026-12-24")),
            "{q}: {zdania:?}"
        );
    }
    // Kernel nie widzi rozmowy z Operatorem
    assert!(
        p.pytaj_z("czy mamy jeszcze reset Claude", ("", ""), &["s:gpu", JARVO])
            .is_empty()
    );
}

#[test]
fn nowsze_wygrywa_a_historia_idzie_po_kolei() {
    let p = Proba::nowa();
    p.pisze("a", "2026-10-12", "sklep online robimy na woocommerce, budzet 5 tys");
    p.pisze("a", "2026-10-28", "sklep online jednak na shopify bo Kasia zna");
    p.pisze(
        "a",
        "2026-11-21",
        "shopify za drogie, sklep online wraca na woocommerce",
    );
    p.odswiez(true);
    assert_eq!(
        p.teksty("sklep online na czym?"),
        ["shopify za drogie, sklep online wraca na woocommerce"]
    );
    let dni = |q: &str| {
        p.pytaj_z(q, ("2026-12-01", "sklep online"), &[])
            .iter()
            .map(|z| z.kiedy[..10].to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        dni("co mówiłem o sklepie online"),
        ["2026-10-12", "2026-10-28", "2026-11-21"]
    );
    assert_eq!(
        dni("what did i say about sklep online in october"),
        ["2026-10-12", "2026-10-28"]
    );
}

#[test]
fn tylko_slowa_wlasciciela_bez_sekretow_i_sciezek() {
    let p = Proba::nowa();
    p.pisze(
        "a",
        "2026-12-01",
        "[Automat Operatora, nie JARO] kopia tortownicy skonczona, plik 77",
    );
    for poufne in [
        "tortownica ma haslo: Xy12345678zz! i stoi w piwnicy",
        "zz_Ab3dE6gH9jK2mN5pQ8 to do konta z tortownica",
        "zaplac za tortownice karta 4111 1111 1111 1111",
        "password for the tortownica shop is Lato2026",
    ] {
        p.pisze("a", "2026-12-01", poufne);
    }
    p.pisze_z(
        "a",
        "2026-12-01",
        "raport o tortownicy z trzema formami",
        r#"{"czat": 10}"#,
    );
    p.pisze_z(
        "a",
        "2026-12-02",
        "Tortownica zamówiona, przyjdzie 9 grudnia.\nsuper, tortownica na gorna polke",
        r#"{"wlasne": "super, tortownica na gorna polke"}"#,
    );
    p.pisze(
        "a",
        "2026-12-03",
        "tortownica druga w /home/x/zdjecia/a.png u Darka https://a.pl/b na 26 cm",
    );
    p.odswiez(true);
    assert_eq!(
        p.teksty("co mówiłem o tortownicy"),
        [
            "super, tortownica na gorna polke",
            "tortownica druga w u Darka na 26 cm"
        ]
    );
}

#[test]
fn sprzed_oznaczania_wklejek_wchodzi_krotka_linia_i_dopisek_na_koncu() {
    let p = Proba::nowa();
    p.db.execute("DELETE FROM meta", []).unwrap();
    p.pisze(
        "a",
        "2026-12-01",
        "Drukarnia przyjela zamowienie na 200 ulotek.\n\nOdbior w drukarni w piatek. to dorobmy w drukarni tez plakaty",
    );
    p.pisze(
        "a",
        "2026-12-01",
        "Drukarnia ma nowy cennik.\nDrukarnia odpisala o 12:40.",
    );
    p.pisze("a", "2026-12-02", "drukarnia ma dorobic 50 plakatow");
    p.pisze_z(
        "a",
        "2026-12-10",
        "Tak.\nulotki z drukarni odbiera Ola",
        r#"{"wlasne": "ulotki z drukarni odbiera Ola"}"#,
    );
    p.pisze("a", "2026-12-11", "w drukarni zostalo do zaplaty 120\nzaplace w piatek");
    p.odswiez(true);
    assert_eq!(
        p.teksty("co mówiłem o drukarni"),
        [
            "to dorobmy w drukarni tez plakaty",
            "drukarnia ma dorobic 50 plakatow",
            "ulotki z drukarni odbiera Ola",
            "w drukarni zostalo do zaplaty 120 zaplace w piatek"
        ]
    );
}

#[test]
fn skasowana_rozmowa_zabiera_zdania_a_nowa_wiadomosc_dochodzi_przed_tura() {
    let p = Proba::nowa();
    p.pisze("a", "2026-12-01", "kaloryfer w sypialni cieknie od 2 dni");
    p.pisze("b", "2026-12-02", "kaloryfer w kuchni wymieniony na nowy za 300");
    p.odswiez(true);
    assert_eq!(p.teksty("co mówiłem o kaloryferze").len(), 2);
    p.rozmowy
        .execute("UPDATE watki SET usuniety_at = 5 WHERE id = 'b'", [])
        .unwrap();
    // zanim indeks się odświeży, zdania skasowanej rozmowy i tak nie widać
    assert_eq!(
        p.teksty("co mówiłem o kaloryferze"),
        ["kaloryfer w sypialni cieknie od 2 dni"]
    );
    p.odswiez(false);
    let zostalo: i64 =
        p.db.query_row("SELECT count(*) FROM slowa WHERE tekst LIKE '%kuchni%'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(zostalo, 0);
    p.pisze(
        "a",
        "2026-12-20",
        "kaloryfer w sypialni naprawiony, hydraulik wzial 150",
    );
    p.odswiez(false);
    assert_eq!(p.teksty("co mówiłem o kaloryferze").len(), 2);
    p.rozmowy
        .execute("UPDATE watki SET usuniety_at = NULL WHERE id = 'b'", [])
        .unwrap();
    p.odswiez(false);
    assert_eq!(p.teksty("co mówiłem o kaloryferze").len(), 3);
}

#[test]
fn miesiac_i_dzien_z_pytania_w_obu_jezykach() {
    let dzis = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
    let o = |t: &str| okres(&slowa_lista(t), dzis).map(|(a, b)| format!("{a} {b}"));
    assert_eq!(o("co mówiłem w październiku").as_deref(), Some("2026-10-01 2026-10-31"));
    assert_eq!(
        o("what did I say in february").as_deref(),
        Some("2026-02-01 2026-02-28")
    );
    assert_eq!(o("co pisałem wczoraj").as_deref(), Some("2026-12-18 2026-12-18"));
    assert_eq!(o("i may have said it, a marka lipna, majonez"), None);
    assert_eq!(o("co pisałem w grudniu").as_deref(), Some("2026-12-01 2026-12-31"));
    assert_eq!(o("co mówiłem w czerwcu").as_deref(), Some("2026-06-01 2026-06-30"));
    assert_eq!(o("co mówiłem o czerwonym swetrze, marchewce i listonoszu"), None);
    assert_eq!(o("co dokładnie mówiłem, kiedy agenci mają wysyłać raporty"), None);
    assert_eq!(o("co mówiłem 5 maja o piecu").as_deref(), Some("2026-05-01 2026-05-31"));
    assert_eq!(
        o("co ustaliliśmy do końca maja").as_deref(),
        Some("2026-05-01 2026-05-31")
    );
    assert_eq!(o("co mówiłem w maju").as_deref(), Some("2026-05-01 2026-05-31"));
    // miesiąc mówi, kiedy, a nie o czym, więc nie liczy się do słów pytania; kolor się liczy
    for (pytanie, slowa) in [
        ("co mówiłem w grudniu o piecu", &["piecu"][..]),
        ("what did I say in december about the oven", &["oven"]),
        ("co mówiłem o czerwonym swetrze", &["czerw", "swetr"]),
    ] {
        assert_eq!(slowa_pytania(pytanie, true), slowa, "{pytanie}");
    }
}

#[test]
fn cudzy_mail_i_strona_nie_sa_slowami_wlasciciela_a_jego_zdanie_obok_jest() {
    const MAIL: &str = "Dzień dobry,\n\nzaliczka za remont to 4 tys. zł i proszę o wpłatę do piątku.\n\n\
                        Pozdrawiam\nAnna Nowak, remonty";
    const STRONA: &str = "Remont łazienki krok po kroku\n\nNajpierw skuj stare płytki i sprawdź, czy ściana jest równa. \
                          Fachowcy liczą za remont od 9 tys. zł.\nPrzed remontem zamów kontener na gruz, bo miejsce \
                          przed blokiem trzeba zgłosić w administracji co najmniej 7 dni wcześniej.\nPo remoncie \
                          odczekaj 48 godzin, zanim zaczniesz używać prysznica i wanny.";
    const LAMANY: &str = "Subject: bathroom renovation offer\n\nHello,\nthe renovation deposit is 900 euro and we \
                          need it before\nwe order the tiles, so please send the transfer to our account\n\
                          by next friday at 12";
    let p = Proba::nowa();
    for (dzien, tekst) in [
        ("2026-12-01", MAIL.to_owned()),
        ("2026-12-02", STRONA.to_owned()),
        ("2026-12-03", LAMANY.to_owned()),
        ("2026-12-04", format!("remont robi pan Marek, nie Anna\n\n{MAIL}")),
        ("2026-12-05", format!("Remont odkładamy na luty 2027.\n{MAIL}")),
        (
            "2026-12-06",
            format!("{STRONA}\n\nremont bez wanny, tylko prysznic 90 na 90"),
        ),
        (
            "2026-12-07",
            format!("{STRONA} REMONT LAZIENKI MA KOSZTOWAC MAX 15 TYSIECY"),
        ),
        (
            "2026-12-08",
            format!("{STRONA}\nZa remont kuchni tez sie wezmiemy ale w marcu"),
        ),
    ] {
        p.pisze("a", dzien, &tekst);
    }
    p.odswiez(true);
    let zdania: Vec<String> =
        p.db.prepare("SELECT tekst FROM slowa ORDER BY kiedy")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
    assert_eq!(
        zdania,
        [
            "remont robi pan Marek, nie Anna",
            "Remont odkładamy na luty 2027.",
            "remont bez wanny, tylko prysznic 90 na 90",
            "REMONT LAZIENKI MA KOSZTOWAC MAX 15 TYSIECY",
            "Za remont kuchni tez sie wezmiemy ale w marcu"
        ]
    );
}

#[test]
fn wlasna_wiadomosc_w_kilku_liniach_wchodzi_cala() {
    let p = Proba::nowa();
    let dluga = "ogrod robimy tak:\ntrawnik z rolki 80 metrow, nie z siewu\nzywoplot z grabu, ma byc 2 metry po \
                 trzech latach\ntaras z desek kompozytowych, zadnego betonu bo peka\noswietlenie tylko przy sciezce, \
                 6 lamp na 12 v\nogrodnik ma przyjsc w marcu i dostaje zaliczke 2000 dopiero po rozpisaniu calego \
                 planu na papierze";
    assert!(dluga.chars().count() > MAX_STAREJ);
    p.pisze("a", "2026-12-01", dluga);
    p.pisze("a", "2026-12-02", "Ogród:\nlampy kupuje Ola.\nTaras 20 metrów.");
    p.odswiez(true);
    let znaki: i64 =
        p.db.query_row(
            "SELECT sum(length(tekst)) FROM slowa WHERE wpis IN (SELECT wpis FROM slowa ORDER BY kiedy LIMIT 1)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(znaki as usize >= dluga.chars().count() - 5, "{znaki}");
    assert!(
        p.teksty("co mówiłem o tarasie")
            .iter()
            .any(|t| t.contains("Taras 20 metrów"))
    );
}

#[test]
fn staranna_wiadomosc_w_kilku_liniach_zostaje_cala() {
    const PL: &str = "Odpuszczamy konkurs OOBE, nie fundujemy portfela.\nTort bezowy kosztuje od stycznia 180 zł, a sernik 140 zł.\n\
                      Zamówienia przyjmujemy do czwartku do godziny 18:00.\nDostawcą mąki zostaje Młyn Kaszuby, płacimy przelewem.\n\
                      W soboty pracownia jest zamknięta, odbiór tylko w piątek.\nRaport ze sprzedaży chcę dostawać w poniedziałek rano.";
    const EN: &str = "We are dropping the OOBE contest and will not fund the wallet.\nThe meringue cake costs 180 from January.\n\
                      Orders are accepted until Thursday at six in the evening.\nKaszuby Mill stays our flour supplier.\n\
                      The studio is closed on Saturdays, pickup only on Friday.\nI want the sales report every Monday morning.";
    for tekst in [PL, EN] {
        assert!(tekst.chars().count() > 300);
        assert_eq!(bez_bloku(tekst), tekst);
        // wklejony artykuł albo regulamin: te same pełne zdania, ale kilka razy dłuższe, nie są słowami właściciela
        let artykul = [tekst; 4].join("\n");
        assert!(artykul.chars().count() > 1200);
        assert_ne!(bez_bloku(&artykul), artykul);
    }
}

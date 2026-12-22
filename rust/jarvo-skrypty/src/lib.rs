//! Polecenia floty uruchamiane w procesie `jarvo`, bez ładowania interpretera.

macro_rules! skrypty {
    ($($nazwa:ident),+ $(,)?) => {
        $(mod $nazwa;)+

        pub const NAZWY: &[&str] = &[$(stringify!($nazwa)),+];

        fn wykonaj(nazwa: &str, argv: &[String]) -> i32 {
            match nazwa {
                $(stringify!($nazwa) => $nazwa::uruchom(argv),)+
                _ => {
                    eprintln!("Nieznany skrypt: {nazwa}");
                    2
                }
            }
        }
    };
}

skrypty!(
    aplikacja,
    audyt_mobilny,
    bramka,
    brief_daily,
    briefy,
    ceidg,
    check_media,
    decyzja,
    eksperyment,
    eksport,
    fakty,
    fleet_report,
    indexnow,
    ios_ci,
    jarvo_link,
    kopalnia,
    krs,
    lekcje,
    liczby,
    lista,
    nagraj,
    odrzucenie,
    pack,
    paczka,
    paczki,
    pakiet,
    patrol,
    planer,
    prosty,
    przetargi,
    raport_strona,
    review_weekly,
    seo_check,
    sklep_check,
    strona,
    swiezosc,
    urzadzenie,
    utrzymanie,
    wgraj,
    wydanie,
    ze_strony,
    zgodnosc,
    zrodlo,
);

/// Po nazwie skryptu nie interpretujemy już żadnych opcji globalnych Jarva.
pub fn uruchom(argv: &[String]) -> i32 {
    const UZYCIE: &str = "Użycie: jarvo skrypt <nazwa> [argumenty]";
    let Some((nazwa, reszta)) = argv.split_first() else {
        eprintln!("{UZYCIE}");
        return 2;
    };
    match nazwa.as_str() {
        "--help" | "-h" => {
            println!("{UZYCIE}\n\nSkrypty:");
            for nazwa in NAZWY {
                println!("  {nazwa}");
            }
            0
        }
        _ => wykonaj(nazwa, reszta),
    }
}

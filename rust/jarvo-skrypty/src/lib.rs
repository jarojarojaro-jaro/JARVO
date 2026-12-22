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
    audyt_mobilny,
    brief_daily,
    briefy,
    check_media,
    eksperyment,
    eksport,
    fakty,
    fleet_report,
    indexnow,
    kopalnia,
    lekcje,
    liczby,
    lista,
    nagraj,
    pack,
    paczka,
    paczki,
    patrol,
    planer,
    prosty,
    raport_strona,
    review_weekly,
    seo_check,
    swiezosc,
    ze_strony,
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

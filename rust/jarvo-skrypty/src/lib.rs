//! Polecenia floty uruchamiane w procesie `jarvo`, bez ładowania interpretera.

mod evals_wpadki;
pub mod evalslib;

mod granice;
mod trafilatura;
#[rustfmt::skip]
macro_rules! skrypty {
    ($($nazwa:ident $(=> $etykieta:literal)?),+ $(,)?) => {
        $(mod $nazwa;)+

        pub const NAZWY: &[&str] = &[$(skrypty!(@etykieta $nazwa $(=> $etykieta)?)),+];

        fn wykonaj(nazwa: &str, argv: &[String]) -> i32 {
            const WPISY: &[(&str, fn(&[String]) -> i32)] = &[
                $((skrypty!(@etykieta $nazwa $(=> $etykieta)?), $nazwa::uruchom as fn(&[String]) -> i32),)+
            ];
            for &(etykieta, funkcja) in WPISY {
                if etykieta == nazwa {
                    return funkcja(argv);
                }
            }
            eprintln!("Nieznany skrypt: {nazwa}");
            2
        }
    };
    (@etykieta $nazwa:ident => $etykieta:literal) => { $etykieta };
    (@etykieta $nazwa:ident) => { stringify!($nazwa) };
}

skrypty!(
    aplikacja,
    audit,
    audyt_mobilny,
    bramka,
    brand_extract,
    brief_daily,
    briefy,
    ceidg,
    check_media,
    decyzja,
    eksperyment,
    eksport,
    extract,
    fakty,
    fleet_report,
    indexnow,
    ios_ci,
    jarvo_link,
    kopalnia,
    krs,
    leady,
    lekcje,
    lemo_wake,
    liczby,
    lista,
    nagraj,
    nowe_wersje,
    odrzucenie,
    pack,
    paczka,
    paczki,
    pakiet,
    patrol,
    piaskownica,
    planer,
    pobierz_link,
    poczekalnia,
    prosty,
    przetargi,
    przyrost,
    raport_strona,
    review_weekly,
    search_fanout,
    seo_check,
    skan_skilli,
    sklep_check,
    sources,
    strona,
    swiezosc,
    szybki_audyt,
    urzadzenie,
    utrzymanie,
    wgraj,
    wrzuc_do_kernel,
    wydanie,
    ze_strony,
    zgodnosc,
    zrodlo,
    atrapa_modelu,
    odcisk,
    odswiez_prompt,
    prune_skills,
    iso,
    melt,
    graf_kodu,
    check_models => "check-models",
    check_pins => "check-pins",
    indeks_przewodnikow,
    cad,
    cad_model,
    ocr,
    transkrybuj,
    konwertuj,
    build,
    install_fleet,
    hqbuild,
    patch_dashboard,
    dzwieki,
    kroje,
    merge_env,
    merge_host_config,
    profile_model,
    enable_plugin,
    install_themes,
    share_keys,
    security_check,
    natywne,
    zrodla,
    new_agent => "new-agent",
    kuznia,
    node_floty,
    evals_wyniki => "evals-wyniki",
    run_evals => "run-evals",
    ostrozna,
    komputer_natywny_test,
    swiat,
    validate,
    wektory,
    wiedza,
    silnik,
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
            for nazwa in jarvo_wideo::NAZWY {
                println!("  {nazwa}");
            }
            0
        }
        _ => {
            if let Some(kod) = jarvo_wideo::uruchom(nazwa, reszta) {
                kod
            } else {
                wykonaj(nazwa, reszta)
            }
        }
    }
}

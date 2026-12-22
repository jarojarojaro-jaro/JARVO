//! Jeden program dla nadzorcy, Hermesa i prywatnych potoków wtyczek.
#![allow(clippy::type_complexity)] // Typy złożone odwzorowują struktury i callbacki z Pythona.
mod bramka;
mod filtr;
mod kanaly;
mod panel;
mod proces;
mod proxy;
mod przegladarka;
mod przegladarka_plugin;
mod sterownik;
mod usluga;
mod wejscie;
mod wtyczka;
mod zasady;
mod zgoda;

#[cfg(feature = "proby")]
mod proby;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    #[cfg(all(feature = "proby", windows))]
    if args
        .first()
        .is_some_and(|s| s.starts_with("--remote-debugging-io-pipes="))
        && let Some(tryb) = args.get(1)
    {
        std::process::exit(proby::main(tryb));
    }
    let kod = match args.first().map(String::as_str) {
        Some("usluga") => usluga::main(&args[1..]),
        Some("bramka") => bramka::main(&args[1..]),
        Some("wtyczka") => wtyczka::main(),
        Some("przegladarka-plugin") => przegladarka_plugin::main(),
        Some("zgody") => panel::main(),
        #[cfg(feature = "proby")]
        Some(tryb) if tryb.starts_with("proba-") => proby::main(tryb),
        _ => bramka::main(&args),
    };
    std::process::exit(kod);
}

//! Styki danych testowych pytest. Nie są częścią wydania.
mod bramka;
mod filtr;
mod profil;
mod zasady;
mod zgoda;

pub(crate) fn main(tryb: &str) -> i32 {
    match tryb {
        "proba-bramka" => bramka::main(),
        "proba-filtr" => filtr::main(),
        "proba-profil" => profil::main(),
        "proba-zasady" => zasady::main(),
        "proba-zgoda" => zgoda::main(),
        _ => 64,
    }
}

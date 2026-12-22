//! Wzorce z granicą słowa jak w Pythonie (`wzor_py_granice` z `wzor_py.rs`), na `fancy_regex`.

use jarvo_fundament::wzor_py::wzor_py_granice;

pub struct WzorzecGranic(fancy_regex::Regex);

impl std::fmt::Debug for WzorzecGranic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WzorzecGranic")
    }
}

impl WzorzecGranic {
    pub fn nowy(wzor: &str) -> Self {
        Self(fancy_regex::Regex::new(&wzor_py_granice(wzor)).expect("wzorzec z granicą"))
    }

    pub fn is_match(&self, tekst: &str) -> bool {
        self.0.is_match(tekst).unwrap_or(false)
    }

    pub fn znajdz<'t>(&self, tekst: &'t str) -> Option<fancy_regex::Match<'t>> {
        self.0.find(tekst).ok().flatten()
    }

    pub fn wszystkie<'r, 't>(&'r self, tekst: &'t str) -> impl Iterator<Item = fancy_regex::Match<'t>> + 'r
    where
        't: 'r,
    {
        self.0.find_iter(tekst).filter_map(|m| m.ok())
    }

    pub fn captures<'t>(&self, tekst: &'t str) -> Option<fancy_regex::Captures<'t>> {
        self.0.captures(tekst).ok().flatten()
    }

    pub fn captures_iter<'r, 't>(&'r self, tekst: &'t str) -> impl Iterator<Item = fancy_regex::Captures<'t>> + 'r
    where
        't: 'r,
    {
        self.0.captures_iter(tekst).filter_map(|m| m.ok())
    }
}

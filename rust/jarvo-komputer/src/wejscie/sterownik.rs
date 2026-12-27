use super::*;

/// Prawdziwy sterownik CDP w wejściu Komputera. Każda metoda przekazuje stan z `Sterownik` bez atrapy;
/// niepewność (błąd CDP, brak okna, brak migawki) wraca jako `false`, `None` albo `Err`, nigdy jako sukces.
impl SterownikWejscia for Sterownik {
    fn obsluz_mcp(
        &self,
        msg: &Value,
        konfig: &mut Value,
        wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Option<Value> {
        self.obsluz_mcp(msg, konfig, wykonaj, wl)
    }

    fn wywolaj(
        &self,
        nazwa: &str,
        args: &Value,
        konfig: &mut Value,
        wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Value {
        self.wywolaj(nazwa, args, konfig, wykonaj, wl)
    }

    fn bez_hasla(&self, tekst: &str) -> String {
        self.bez_hasla(tekst)
    }

    fn bez_hasla_w_strukturze(&self, wartosc: Value) -> Value {
        self.bez_hasla_w_strukturze(wartosc)
    }

    fn bez_hasla_w_odpowiedzi(&self, odp: Value) -> Value {
        self.bez_hasla_w_odpowiedzi(odp)
    }

    fn okno(&self, nr: u64) -> Option<Okno> {
        self.okno(nr)
    }

    fn okno_dla(&self, wl: &str) -> Wynik<u64> {
        self.okno_dla(wl)
    }

    fn nalezy(&self, nr: u64, wl: &str) -> bool {
        self.nalezy(nr, wl)
    }

    fn aktywne_okno(&self, wl: Option<&str>) -> Option<u64> {
        self.aktywne_okno(wl)
    }

    fn zwolnij_okna(&self, wl: &str, wolno: &dyn Fn() -> bool) {
        self.zwolnij_okna(wl, wolno);
    }

    fn karta_w_sejfie(&self, nazwa: &str) -> bool {
        self.karta_w_sejfie(nazwa)
    }

    fn karta_floty(&self, nazwa: &str) -> bool {
        self.karta_floty(nazwa)
    }

    fn pid(&self) -> Option<i32> {
        self.pid()
    }

    fn podglad(
        &self,
        po: Option<u64>,
        czekaj: f64,
        jakosc: Option<i64>,
        maks: Option<i64>,
        klatki: Option<i64>,
    ) -> Wynik<Value> {
        self.podglad(po, czekaj, jakosc, maks, klatki)
    }

    fn wejscie_wlasciciela(&self, z: &Value) -> Wynik<Value> {
        self.wejscie_wlasciciela(z)
    }

    fn opis_elementu(&self, sid: &str, indeks: i64) -> Option<Value> {
        self.opis_elementu(sid, indeks)
    }

    fn opis_w_punkcie(&self, nr: u64, x: f64, y: f64) -> Option<Value> {
        self.opis_w_punkcie(nr, x, y)
    }

    fn fokus(&self, nr: u64) -> Value {
        self.fokus(nr)
    }

    fn jest_wzorzec(&self, nr: u64, wzorzec: &str) -> bool {
        self.jest_wzorzec(nr, wzorzec)
    }

    fn dziala(&self) -> bool {
        self.b.dziala().unwrap_or(false)
    }
}

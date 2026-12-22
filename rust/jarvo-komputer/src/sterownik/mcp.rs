//! MCP sterownika CDP: `wywolaj` i `obsluz_mcp`.
//! Przekład 1:1 z `komputer/sterownik_cdp.py` (wyrocznia `c69cbc2b`, linie 4514-4627).
//! Maskowanie sekretów w odpowiedziach (`bez_hasla`, `bez_karty`, `bez_hasla_w_odpowiedzi`) jest w `sejf.rs`.

use super::*;

use jarvo_rdzen::fundament::json::tekst_pythona;

impl Sterownik {
    /// Jedno narzędzie MCP; wynik w formacie tools/call (content, structuredContent, isError). `wykonaj`: droga
    /// jednego kroku run_steps (wejście: twarde zasady przed każdym krokiem); bez niej run_steps nie działa, bo
    /// kroki nie przeszłyby przez zasady. `wl`: klucz zadania agenta od wejścia: narzędzie działa tylko na jego
    /// kartach (bez window_id na jego aktywnej karcie, okno_dla), cudza karta to odmowa `cudze_okno`.
    pub(crate) fn wywolaj(
        &self,
        nazwa: &str,
        args: &Value,
        konfig: &mut Value,
        wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Value {
        let odp = self.wywolaj_wew(nazwa, args, konfig, wykonaj, wl);
        self.bez_hasla_w_odpowiedzi(odp)
    }

    fn wywolaj_wew(
        &self,
        nazwa: &str,
        args: &Value,
        konfig: &mut Value,
        wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Value {
        match self.wywolaj_wynik(nazwa, args, konfig, wykonaj, wl) {
            Ok(odp) => odp,
            Err(e) => self.blad_odpowiedz(e),
        }
    }

    fn blad_odpowiedz(&self, e: Blad) -> Value {
        if e.kod == "cdp" {
            let wewn = e
                .tekst
                .strip_prefix("przeglądarka: ")
                .unwrap_or(e.tekst.as_str());
            let zamaskowany = self.bez_hasla(wewn);
            let obciety = przyciety(&zamaskowany, 200);
            return blad("cdp", format!("przeglądarka: {obciety}"), e.dane);
        }
        e.odpowiedz()
    }

    fn wywolaj_wynik(
        &self,
        nazwa: &str,
        args: &Value,
        konfig: &mut Value,
        wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Wynik<Value> {
        let puste = json!({});
        let args_poczatkowe: &Value = if args.is_object() { args } else { &puste };
        let mut args_zmienione: Option<Value> = None;
        let mut sprawdz_cudze = false;
        if let Some(wl) = wl {
            if OKNOWE.contains(&nazwa) {
                if matches!(args_poczatkowe.get("window_id"), None | Some(Value::Null)) {
                    let nr = self.okno_dla(wl)?;
                    let mut mapa = match args_poczatkowe.as_object() {
                        Some(m) => m.clone(),
                        None => Map::new(),
                    };
                    mapa.insert("window_id".to_owned(), json!(nr));
                    args_zmienione = Some(Value::Object(mapa));
                } else {
                    sprawdz_cudze = true;
                }
            }
        }
        let args: &Value = match &args_zmienione {
            Some(v) => v,
            None => args_poczatkowe,
        };
        if let Some(wl) = wl {
            if OKNOWE.contains(&nazwa) {
                if sprawdz_cudze {
                    if let Some(nr) = args.get("window_id").and_then(jako_nr) {
                        if self.okno(nr).is_some() && !self.nalezy(nr, wl) {
                            return Ok(blad(
                                "cudze_okno",
                                CUDZE_OKNO,
                                json!({"next_step": "fresh_state"}),
                            ));
                        }
                    }
                }
                let okno = args
                    .get("window_id")
                    .and_then(jako_nr)
                    .and_then(|nr| self.okno(nr));
                if let Some(okno) = okno {
                    if DZIALANIA_AGENTA.contains(&nazwa) || nazwa == "bring_to_front" {
                        let mut stan = self.stan();
                        stan.aktywne = Some(okno.nr);
                    }
                }
            }
        }
        if DZIALANIA_AGENTA.contains(&nazwa) {
            // wybór pliku z wcześniejszego działania (albo kliknięcia właściciela) nie należy do tego wywołania;
            // stronę, która czeka na plik, pokazuje dalej get_window_state (file_chooser)
            for o in self.okna() {
                let pasuje = {
                    let d = o.stan();
                    wl.is_none() || d.wlasciciel.as_deref() == wl
                };
                if pasuje {
                    let mut d = o.stan();
                    d.wybor_pliku = None;
                }
            }
        }
        if nazwa == "get_window_state" {
            return self.get_window_state(args, &*konfig);
        }
        if nazwa == "run_steps" {
            let Some(wykonaj) = wykonaj else {
                return Ok(blad(
                    "narzedzie",
                    "run_steps działa tylko przez wejście Komputera (zasady oceniają każdy krok)",
                    json!({}),
                ));
            };
            return self.run_steps(args, konfig, wykonaj, wl);
        }
        if nazwa == "wait_for" {
            return self.wait_for(args);
        }
        if nazwa == "navigate" {
            return self.navigate(args);
        }
        if matches!(nazwa, "click" | "double_click" | "right_click") {
            return self.click(args, nazwa);
        }
        if nazwa == "drag" {
            return self.drag(args);
        }
        if nazwa == "scroll" {
            return self.scroll(args);
        }
        if nazwa == "type_text" {
            return self.type_text(args);
        }
        if nazwa == "press_key" {
            return self.press_key(args, false);
        }
        if nazwa == "hotkey" {
            return self.press_key(args, true);
        }
        if nazwa == "set_value" {
            return self.set_value(args);
        }
        if nazwa == "fill_card" {
            return self.fill_card(args);
        }
        if nazwa == "fill_password" {
            return self.fill_password(args);
        }
        if nazwa == "launch_app" {
            return self.launch_app(args, wl);
        }
        if nazwa == "kill_app" {
            return self.kill_app(args, wl);
        }
        if nazwa == "bring_to_front" {
            return self.bring_to_front(args);
        }
        if nazwa == "list_windows" {
            return self.list_windows(args, wl);
        }
        if nazwa == "list_apps" {
            return self.list_apps(args, wl);
        }
        if nazwa == "get_desktop_state" {
            return self.get_desktop_state(args, &*konfig);
        }
        if nazwa == "get_screen_size" {
            let okno = self.okno_z_opcjonalnie(args)?;
            let (sz, wy) = match okno {
                Some(o) => {
                    let d = o.stan();
                    d.rozmiar
                }
                None => {
                    let ekran = crate::przegladarka::EKRAN;
                    (ekran.0 as f64, ekran.1 as f64)
                }
            };
            let szer = round_py(sz);
            let wys = round_py(wy);
            return Ok(wynik(
                format!("{szer}x{wys}"),
                json!({"width": szer, "height": wys}),
            ));
        }
        if nazwa == "set_config" {
            for k in ["capture_scope", "capture_mode", "max_image_dimension"] {
                if args.get("key").and_then(Value::as_str) == Some(k) {
                    let wartosc = args.get("value").cloned().unwrap_or(Value::Null);
                    if let Some(mapa) = konfig.as_object_mut() {
                        mapa.insert(k.to_owned(), wartosc);
                    }
                } else if let Some(wartosc) = args.get(k) {
                    let wartosc = wartosc.clone();
                    if let Some(mapa) = konfig.as_object_mut() {
                        mapa.insert(k.to_owned(), wartosc);
                    }
                }
            }
            return Ok(wynik("ustawione", json!({"config": (*konfig).clone()})));
        }
        if nazwa == "get_config" {
            return Ok(wynik("konfiguracja", (*konfig).clone()));
        }
        if matches!(
            nazwa,
            "start_session"
                | "end_session"
                | "set_agent_cursor_enabled"
                | "set_agent_cursor_motion"
                | "set_agent_cursor_theme"
        ) {
            return Ok(wynik(
                "ok",
                json!({"session": args.get("session").cloned().unwrap_or(Value::Null)}),
            ));
        }
        Ok(blad(
            "narzedzie",
            format!("narzędzia {nazwa} sterownik CDP nie ma"),
            json!({}),
        ))
    }

    /// Wiadomość JSON-RPC MCP od wejścia; odpowiedź (None dla powiadomień). `wykonaj`, `wl`: jak w `wywolaj`.
    pub(crate) fn obsluz_mcp(
        &self,
        msg: &Value,
        konfig: &mut Value,
        wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Option<Value> {
        let mapa = msg.as_object()?;
        let ident = match mapa.get("id") {
            Some(v) if !v.is_null() => v,
            _ => return None,
        };
        let metoda_val = match mapa.get("method") {
            Some(v) if !v.is_null() => v,
            _ => return None,
        };
        let puste = Map::new();
        let params: &Map<String, Value> = match mapa.get("params") {
            Some(Value::Object(m)) => m,
            _ => &puste,
        };
        let wynik: Value = match metoda_val.as_str() {
            Some("initialize") => {
                let protocol = match params.get("protocolVersion") {
                    Some(v) if prawda(v) => tekst_pythona(v),
                    _ => "2025-06-18".to_owned(),
                };
                json!({
                    "protocolVersion": protocol,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "jarvo-komputer-cdp", "version": WERSJA},
                    "instructions": INSTRUKCJE
                })
            }
            Some("ping") => json!({}),
            Some("tools/list") => {
                let mut wynik = Map::new();
                wynik.insert(
                    "tools".to_owned(),
                    Value::Array((*super::narzedzia::NARZEDZIA).clone()),
                );
                Value::Object(wynik)
            }
            Some("tools/call") => {
                let nazwa = match params.get("name") {
                    Some(v) if prawda(v) => tekst_pythona(v),
                    _ => String::new(),
                };
                let arguments = match params.get("arguments") {
                    Some(v) if prawda(v) => v.clone(),
                    _ => json!({}),
                };
                self.wywolaj(&nazwa, &arguments, konfig, wykonaj, wl)
            }
            _ => {
                let tekst = format!("metoda {}", tekst_pythona(metoda_val));
                let mut blad_map = Map::new();
                blad_map.insert("code".to_owned(), json!(-32601));
                blad_map.insert("message".to_owned(), Value::String(tekst));
                let mut odp = Map::new();
                odp.insert("jsonrpc".to_owned(), json!("2.0"));
                odp.insert("id".to_owned(), ident.clone());
                odp.insert("error".to_owned(), Value::Object(blad_map));
                return Some(Value::Object(odp));
            }
        };
        let mut odp = Map::new();
        odp.insert("jsonrpc".to_owned(), json!("2.0"));
        odp.insert("id".to_owned(), ident.clone());
        odp.insert("result".to_owned(), wynik);
        Some(Value::Object(odp))
    }
}

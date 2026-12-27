use super::*;
use base64::Engine as _;
use std::net::{TcpListener, UdpSocket};

fn udp(port: u16) -> UdpSocket {
    let s = UdpSocket::bind(("127.0.0.1", port))
        .or_else(|_| UdpSocket::bind(("127.0.0.1", 0)))
        .unwrap();
    s.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    s
}

chrome!(webrtc_i_webtransport_bez_udp_poza_proxy, t, {
    let stun = udp(19208);
    let quic = udp(19209);
    let nr = t.otworz(SKLEP);
    let kod = r#"(async () => {
          const w = {kandydaci: []};
          const pc = new RTCPeerConnection({iceServers: [{urls: 'stun:127.0.0.1:STUN'}]});
          pc.createDataChannel('x');
          pc.onicecandidate = e => { if (e.candidate) w.kandydaci.push(e.candidate.candidate); };
          await pc.setLocalDescription(await pc.createOffer());
          await new Promise(r => setTimeout(r, 3000));
          pc.close();
          if (typeof WebTransport !== 'undefined') {
            try { const t = new WebTransport('https://127.0.0.1:QUIC/');
                  w.wt = await Promise.race([t.ready.then(() => 'gotowe'),
                                             new Promise(r => setTimeout(() => r('czas'), 3000))]);
            } catch (e) { w.wt = 'blad'; }
          }
          return w; })()"#
        .replace("STUN", &stun.local_addr().unwrap().port().to_string())
        .replace("QUIC", &quic.local_addr().unwrap().port().to_string());
    let wynik = t.js_czekaj(nr, &kod);
    assert_eq!(wynik["kandydaci"], json!([]));
    assert!(wynik["wt"].is_null() || wynik["wt"] == "blad");
    // Datagram z czasu działania strony nadal czekałby w kolejce odbiorczej.
    for s in [stun, quic] {
        let e = s.recv_from(&mut [0; 4096]).unwrap_err();
        assert!(matches!(
            e.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ));
    }
});

fn jpeg(k: &Value) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(k["dane"].as_str().unwrap())
        .unwrap()
}

fn cisza(st: &Sterownik, mut k: Value, n: usize, czas: f64) -> Value {
    for _ in 0..n {
        let kolejna = st.podglad(k["nr"].as_u64(), czas, None, None, None).unwrap();
        if kolejna["bez_zmian"] == true {
            assert_eq!(kolejna["nr"], k["nr"]);
            return k;
        }
        k = kolejna;
    }
    panic!("spokojna strona ciągle przesyła klatki")
}

chrome!(podglad_i_wejscie_wlasciciela, t, {
    let nr = t.otworz(FORMULARZ);
    t.wywolaj("bring_to_front", json!({"window_id":nr}));
    let st = &t.st;
    let k = st.podglad(None, 1., None, None, None).unwrap();
    assert_eq!(k["typ"], "image/jpeg");
    assert!(jpeg(&k).starts_with(b"\xff\xd8\xff"));
    assert_eq!(k["aktywne"], nr);
    for n in ["szer_css", "wys_css"] {
        assert!(k[n].as_f64().unwrap() > 0.0);
    }
    assert!(k["okna"].as_array().unwrap().iter().any(|o| o["window_id"] == nr));
    let k = cisza(st, k, 20, 0.3);
    let (_, el) = t.migawka(nr);
    let (sz, wy) = t.okno(nr).stan().rozmiar;
    let wyslij = |p: Value| st.wejscie_wlasciciela(&p).unwrap();
    let klik = |etykieta: &str| {
        let (x, y) = formularz::srodek(&el[etykieta]);
        let skala = t.okno(nr).stan().skala;
        wyslij(json!({"typ":"klik","x":x/skala/sz,"y":y/skala/wy}))
    };
    assert_eq!(klik("Sprawdź dane"), json!({"ok":true}));
    assert_eq!(
        t.js(nr, "document.getElementById('wynik').textContent"),
        "Dane sprawdzone"
    );
    let po = k["nr"].as_u64().unwrap();
    assert!(
        st.podglad(Some(po), 3., None, None, None).unwrap()["nr"]
            .as_u64()
            .unwrap()
            > po
    );
    klik("Hasło do konta");
    assert_eq!(wyslij(json!({"typ":"tekst","tekst":"haslo-wlasciciela"}))["ok"], true);
    assert_eq!(
        t.js(nr, "document.querySelector('[name=haslo]').value"),
        "haslo-wlasciciela"
    );
    klik("Podsumowanie");
    let k = st.podglad(None, 0.5, None, None, None).unwrap();
    assert_eq!(k["dialog"]["typ"], "confirm");
    assert!(k["dialog"]["wiadomosc"].as_str().unwrap().contains("zapłacić"));
    assert_eq!(wyslij(json!({"typ":"klik","x":0.5,"y":0.5}))["ok"], false);
    assert_eq!(wyslij(json!({"typ":"dialog","ok":true})), json!({"ok":true}));
    assert_eq!(t.js(nr, "window.potwierdzone"), true);
    fs::create_dir_all(&st.wysylane).unwrap();
    fs::write(st.wysylane.join("faktura-wlasciciela.pdf"), b"%PDF-1.4 test").unwrap();
    klik("Dodaj załącznik");
    czekaj(2., || t.okno(nr).stan().wybor_wlasciciela.is_some());
    assert!(
        st.podglad(None, 0.3, None, None, None)
            .unwrap()
            .get("wybor_pliku")
            .is_some()
            || t.okno(nr).stan().wybor_wlasciciela.is_some()
    );
    assert_eq!(wyslij(json!({"typ":"plik","pliki":["../pobrane"]}))["ok"], false);
    assert_eq!(
        wyslij(json!({"typ":"plik","pliki":["faktura-wlasciciela.pdf"]})),
        json!({"ok":true,"pliki":1})
    );
    assert_eq!(
        t.js(nr, "document.querySelector('[name=faktura]').files[0].name"),
        "faktura-wlasciciela.pdf"
    );
    assert_eq!(wyslij(json!({"typ":"adres","url":"file:///C:/"}))["ok"], false);
    assert_eq!(wyslij(json!({"typ":"adres","url":SKLEP}))["ok"], true);
    st.zatrzymaj_podglad();
    assert!(!st.podglad_wlaczony());
});

chrome!(podglad_limit_klatek_i_powrot_do_screencastu, t, {
    let nr = t.otworz(SKLEP);
    t.wywolaj("bring_to_front", json!({"window_id":nr}));
    t.js(nr,"window.__ruch = true; (function f() { document.body.style.background = `hsl(${Math.round(performance.now()) % 360},60%,50%)`; if (window.__ruch) requestAnimationFrame(f); })(); 1");
    let st = &t.st;
    let mut k = st.podglad(None, 1., None, None, Some(3)).unwrap();
    let start = Instant::now();
    let mut n = 0;
    while start.elapsed() < Duration::from_secs(4) {
        let kolejna = st.podglad(k["nr"].as_u64(), 1., None, None, Some(3)).unwrap();
        if kolejna["bez_zmian"] != true {
            n += 1;
            k = kolejna;
        }
    }
    assert!((6..=15).contains(&n), "{n}");
    let tryb = || st.podglad.lock().unwrap()["tryb"].clone();
    assert_eq!(tryb(), "zrzuty");
    assert!(jpeg(&k).starts_with(b"\xff\xd8"));
    t.js(nr, "window.__ruch = false; 1");
    let start = Instant::now();
    while tryb() == "zrzuty" && start.elapsed().as_secs_f64() < crate::sterownik::PODGLAD_SPOKOJ + 5.0 {
        k = st.podglad(k["nr"].as_u64(), 1., None, None, None).unwrap();
    }
    assert_eq!(tryb(), "screencast");
    cisza(st, k, 10, 1.);
    st.zatrzymaj_podglad();
});

fn lokalny() -> TcpListener {
    (19202..19210)
        .find_map(|p| TcpListener::bind(("127.0.0.1", p)).ok())
        .unwrap_or_else(|| TcpListener::bind(("127.0.0.1", 0)).unwrap())
}

chrome!(file_i_siec_lokalna_zablokowane, t, {
    let nr = t.otworz("file:///");
    czekaj(10., || {
        t.wywolaj("list_windows", json!({}));
        t.okno(nr).stan().url == "about:blank"
    });
    let przed = t.proxy.statystyki.zablokowane();
    let nasluch = lokalny();
    t.otworz(&format!("http://{}/panel", nasluch.local_addr().unwrap()));
    czekaj(20., || t.proxy.statystyki.zablokowane() > przed);
    nasluch.set_nonblocking(true).unwrap();
    assert_eq!(nasluch.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
});

chrome!(cofniecie_zakazanego_adresu_bez_zdarzen_strony, t, {
    let nr = t.otworz(SKLEP);
    let o = t.okno(nr);
    let licznik = || t.st.stan().statystyki["nawigacje_zablokowane"].as_u64().unwrap();
    let przed = licznik();
    for m in ["Fetch.disable", "Page.disable"] {
        t.st.cdp(&o.sesja, m, json!({})).unwrap();
    }
    t.st.cdp(&o.sesja, "Page.navigate", json!({"url":"file:///"})).unwrap();
    czekaj(10., || {
        t.st.cdp(
            &o.sesja,
            "Runtime.evaluate",
            json!({"expression":"location.href","returnByValue":true}),
        )
        .is_ok_and(|w| w["result"]["value"] == "about:blank")
    });
    assert_eq!(o.stan().url, "about:blank");
    assert!(licznik() > przed);
});

chrome!(zamkniecie_karty_w_trakcie_przygotowania, t, {
    let przed = t.proxy.statystyki.zablokowane();
    let adres = lokalny().local_addr().unwrap();
    let w =
        t.st.cdp(
            "",
            "Target.createTarget",
            json!({"url":format!("https://{adres}/jarvo-samotest")}),
        )
        .unwrap();
    let cel = w["targetId"].as_str().unwrap();
    czekaj(15., || t.proxy.statystyki.zablokowane() > przed);
    t.st.cdp_czas("", "Target.closeTarget", json!({"targetId":cel}), 5.)
        .unwrap();
    czekaj(3., || !t.st.stan().po_celu.contains_key(cel));
});

chrome!(postoj_zostawia_strone_w_historii, t, {
    let nr = t.otworz(SKLEP);
    t.js(
        nr,
        "window.onbeforeunload = (e) => { e.preventDefault(); e.returnValue = 'x'; return 'x'; }",
    );
    assert!(t.st.zaparkuj() >= 1);
    assert!(t.st.okna().iter().all(|o| o.stan().url == "about:blank"));
    assert_eq!(t.js(nr, "location.href"), "about:blank");
    let h =
        t.st.cdp(&t.okno(nr).sesja, "Page.getNavigationHistory", json!({}))
            .unwrap();
    let i = h["currentIndex"].as_u64().unwrap() as usize;
    assert!(h["entries"][i - 1]["url"].as_str().unwrap().contains("sklep.html"));
    assert_eq!(t.st.zaparkuj(), 0);
    assert!(!t.st.wlasciciel_przy_oknie());
});

chrome!(paczka_konczy_sie_na_kroku_platnosci, t, {
    let nr = t.otworz(DLUGA);
    let w = t.mcp().narzedzie(
        "run_steps",
        json!({"window_id":nr,"steps":[
        {"click":{"text":"Pokaż zgodę"}},
        {"click":{"text":"Odrzucam","role":"button"}},
        {"tool":"click","args":{"name":"Zapłać 129 zł"}},
        {"click":{"text":"Przycisk na górze"}}]}),
    );
    assert_eq!(w["isError"], true);
    let sc = &w["structuredContent"];
    for (pole, wartosc) in [("total", 4), ("executed", 3), ("failed_step", 2)] {
        assert_eq!(sc[pole], wartosc, "{sc}");
    }
    for (pole, wartosc) in [
        ("decision", "czlowiek"),
        ("code", "wymaga_czlowieka"),
        ("rule", "przycisk_wrazliwy"),
        ("next_step", "ask_owner"),
    ] {
        assert_eq!(sc[pole], wartosc);
    }
    let kroki = sc["steps"].as_array().unwrap();
    assert!(kroki.iter().map(|k| k["ok"].as_bool().unwrap()).eq([true, true, false]));
    assert_eq!(kroki[1]["target"]["role"], "push button");
    assert!(
        kroki[1]["message"]
            .as_str()
            .unwrap()
            .contains("zniknęło: dialog „Zgoda na ciasteczka”")
    );
    assert!(w["content"][0]["text"].as_str().unwrap().contains("niewykonane: 1"));
    assert_eq!(
        t.js(nr, "getComputedStyle(document.getElementById('zgoda')).display"),
        "none"
    );
    assert_eq!(
        t.js(nr, "document.getElementById('wynik').textContent"),
        "Nic nie kliknięto"
    );
    let wpisy = t.dziennik();
    assert!(
        wpisy
            .iter()
            .any(|w| w["narzedzie"] == "run_steps" && w["decyzja"] == "tak")
    );
    assert!(
        wpisy
            .iter()
            .filter(|w| w["narzedzie"] == "click")
            .map(|w| w["decyzja"].as_str().unwrap())
            .eq(["tak", "tak", "czlowiek"])
    );
});

#[test]
fn limit_cpu_bez_menedzera_lub_programu() {
    let katalog = Katalog::nowy();
    let env = std::collections::HashMap::from([(
        "XDG_RUNTIME_DIR".to_owned(),
        katalog.sciezka().to_string_lossy().to_string(),
    )]);
    assert!(profil::limit_cpu(Some(&profil::Slownik(&env)), None).is_empty());
    assert!(profil::limit_cpu(None, Some(&|_| None)).is_empty());
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "Chrome pod systemd: jednostka stron wykazuje 0 rdzeni mimo czterech aktywnych wątków"]
fn przegladarka_w_osobnej_jednostce_z_limitem_cpu() {
    let opakowanie = profil::limit_cpu(None, None);
    assert!(!opakowanie.is_empty(), "wymagany systemd --user");
    let katalog = Katalog::nowy();
    let port = lokalny().local_addr().unwrap().port();
    let b = uruchom(katalog.sciezka(), port, &opakowanie);
    let pid = b.pid().unwrap();
    assert_ne!(
        fs::read_to_string(format!("/proc/{pid}/comm")).unwrap().trim(),
        "systemd-run"
    );
    let nasza = format!("{}.scope", opakowanie[opakowanie.len() - 2]);
    let show = |jednostka: &str, pola: &[&str]| {
        let wynik = std::process::Command::new("systemctl")
            .args(["--user", "show", jednostka])
            .args(pola)
            .output()
            .unwrap();
        assert!(wynik.status.success());
        String::from_utf8(wynik.stdout).unwrap()
    };
    let pola = ["-p", "CPUQuotaPerSecUSec", "-p", "CPUWeight"];
    let parametry = show(&nasza, &pola);
    assert!(parametry.contains("CPUQuotaPerSecUSec=1.5") && parametry.contains("CPUWeight=100"));
    let glowna = profil::ogranicz_cpu(Some(pid));
    if !glowna.is_empty() {
        assert!(show(&glowna, &pola).contains("CPUQuotaPerSecUSec=500ms"));
    }
    let cel = b
        .wyslij("Target.createTarget", json!({"url":"about:blank"}), None, Some(20.))
        .unwrap();
    let sesja = b
        .wyslij(
            "Target.attachToTarget",
            json!({"targetId":cel["targetId"],"flatten":true}),
            None,
            Some(20.),
        )
        .unwrap();
    let kod = "for (let i = 0; i < 4; i++) new Worker(URL.createObjectURL(new Blob(['for(;;){}'], {type: 'text/javascript'}))); 'ok'";
    let w = b
        .wyslij(
            "Runtime.evaluate",
            json!({"expression":kod}),
            sesja["sessionId"].as_str(),
            Some(20.),
        )
        .unwrap();
    assert_eq!(w["result"]["value"], "ok");
    let grupa = show(&nasza, &["-p", "ControlGroup", "--value"]);
    let stat = Path::new("/sys/fs/cgroup")
        .join(grupa.trim().trim_start_matches('/'))
        .join("cpu.stat");
    let zuzycie = || {
        fs::read_to_string(&stat)
            .unwrap()
            .lines()
            .find_map(|s| s.strip_prefix("usage_usec "))
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    thread::sleep(Duration::from_secs(1));
    let przed = zuzycie();
    let start = Instant::now();
    thread::sleep(Duration::from_secs(4));
    let rdzenie = (zuzycie() - przed) as f64 / 1e6 / start.elapsed().as_secs_f64();
    assert!(rdzenie > 0.2 && rdzenie < 1.7, "{rdzenie}");
    assert!(b.zamknij(5.).unwrap().is_some());
}

// Chwilowy błąd włączenia podglądu nie zostawia go na stałe w zrzutach: następne pytanie dostaje zwykłe klatki.
chrome!(podglad_wraca_do_klatek_po_bledzie_wlaczenia, t, {
    let nr = t.otworz(FORMULARZ);
    t.wywolaj("bring_to_front", json!({"window_id":nr}));
    let dobre = t.okno(nr);
    let mut zepsute = dobre.clone();
    zepsute.sesja = "sesja-ktorej-nie-ma".to_owned();
    t.st.stan().okna.insert(nr, zepsute);
    t.st.podglad(None, 0.1, None, None, None).unwrap();
    t.st.stan().okna.insert(nr, dobre);
    let k = t.st.podglad(None, 5., None, None, None).unwrap();
    assert!(k["nr"].as_u64().is_some_and(|n| n > 0), "klatka awaryjna: {}", k["nr"]);
    assert!(jpeg(&k).starts_with(b"\xff\xd8\xff"));
});

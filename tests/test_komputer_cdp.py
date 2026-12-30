"""Sterownik CDP na prawdziwej przeglądarce (docs/NATYWNIE.md J02, J05, J06, J07): Google Chrome z systemu (albo inny
Chromium do prób), wskazany w JARVO_KOMPUTER_CHROME_PROBA. Bez niej testy są
pomijane. Na Linuksie bez przestrzeni nazw użytkownika (AppArmor) przeglądarka wstaje z --no-sandbox, tak samo jak
w usłudze (przegladarka.brak_piaskownicy). Strona testowa (komputer/strona_testowa) przychodzi przez
Fetch.fulfillRequest pod https://*.jarvo.test/, ramka płatności z drugiej witryny (OOPIF). Zasady oceniają opisy ze
sterownika tak samo jak w usłudze."""
from __future__ import annotations

import base64
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

import pytest

from conftest import REPO

sys.path.insert(0, str(REPO))
from jarvo import chrome  # noqa: E402
from komputer import cdp, filtr, kanal, przegladarka, sterownik_cdp, wejscie_natywne, zasady_natywne, zgoda_karty  # noqa: E402

zasady = zasady_natywne.zasady
PROGRAM = os.environ.get("JARVO_KOMPUTER_CHROME_PROBA") or ""
pytestmark = pytest.mark.skipif(not (PROGRAM and Path(PROGRAM).is_file()),
                                reason="potrzebna przeglądarka: JARVO_KOMPUTER_CHROME_PROBA=/opt/google/chrome/chrome")
STRONA = REPO / "komputer" / "strona_testowa"
MARKA = "Google Chrome" if chrome.markowy(PROGRAM) else None     # Chrome stable: marka w podpowiedziach klienta


def wolny_port() -> int:
    for port in range(19202, 19210):
        s = socket.socket()
        try:
            s.bind(("127.0.0.1", port))
            return port
        except OSError:
            continue
        finally:
            s.close()
    return 0


class Ctx:
    """Kontekst zasad jak KontekstCDP: cel, punkt i fokus opisuje na żywo sterownik."""

    def __init__(self, st: sterownik_cdp.Sterownik):
        self.st, self.wstrzymane, self.powod_pauzy = st, False, ""

    def cel(self, nazwa, args):
        token = args.get("element_token")
        if token:
            sid, _, i = token.rpartition(":")
            return self.st.opis_elementu(sid, i) or zasady.NIEZNANY
        if args.get("x") is not None:
            return self.st.opis_w_punkcie(args.get("window_id"), args["x"], args["y"]) or zasady.NIEZNANY
        return None

    def fokus(self, args):
        w = self.st.fokus(args.get("window_id"))
        return zasady.NIEZNANY if w is False else w

    def program(self, pid):
        return zasady.PROGRAM_PRZEGLADARKI if pid == self.st.pid else ""

    def aktywne_okno(self):
        return self.st.aktywne_okno()

    def pid_okna(self, okno):
        return self.st.pid


def ocen(ctx, nazwa, args):
    return zasady_natywne.ocen(nazwa, args, ctx) or zasady.ocen(nazwa, args, ctx)


@pytest.fixture(scope="module")
def przegl():
    katalog = Path(tempfile.mkdtemp(prefix="jkc"))
    proxy = filtr.Proxy()
    proxy.start()
    profil, pobrane = katalog / "profil", katalog / "pobrane"
    przegladarka.przygotuj_profil(profil, pobrane)
    log = katalog / "przegladarka.log"
    for bez_piaskownicy in (False, True):            # jak usługa: Linux bez przestrzeni nazw użytkownika (I41)
        b = cdp.Przegladarka(PROGRAM, przegladarka.flagi(profil=profil, port_proxy=proxy.port, okno=False,
                                                         bez_piaskownicy=bez_piaskownicy, program=PROGRAM), log=log)
        b.start()
        try:
            b.wyslij("Browser.getVersion", czas=30)
            break
        except cdp.BladCDP:
            b.zamknij(5)
            if bez_piaskownicy or not (przegladarka.LINUX and przegladarka.brak_piaskownicy(log)):
                raise
    st = sterownik_cdp.Sterownik(b, pobrane=pobrane, strona_testowa=STRONA, marka=MARKA)
    st.start()
    yield st, proxy, pobrane
    b.zamknij()
    proxy.zatrzymaj()
    assert b.proces.poll() is not None
    shutil.rmtree(katalog, ignore_errors=True)


def otworz(st, url: str) -> int:
    w = st.wywolaj("launch_app", {"name": "Chromium", "urls": [url]}, {})
    nr = w["structuredContent"]["windows"][0]["window_id"]
    for _ in range(40):
        st.wywolaj("list_windows", {}, {})
        if st.okno(nr) and st.okno(nr).url.startswith(url.split("#")[0]) and st.okno(nr).tytul and \
                "jarvo.test" not in st.okno(nr).tytul:
            break
        time.sleep(0.25)
    return nr


def migawka(st, nr) -> tuple[dict, dict]:
    sc = st.wywolaj("get_window_state", {"pid": st.pid, "window_id": nr}, {"max_image_dimension": 1456})[
        "structuredContent"]
    po = {}
    for e in sc["elements"]:
        if e.get("label") and (e["label"] not in po or po[e["label"]]["role"] in ("static", "paragraph", "label")):
            po[e["label"]] = e
    return sc, po


def test_cdp_przez_potok_bez_portu(przegl):
    st, _, _ = przegl
    assert st.b.wyslij("Browser.getVersion")["product"]
    assert "--remote-debugging-port" not in " ".join(st.b.argumenty)


def test_migawka_formularza_z_rolami_zasad_i_ramka_platnosci(przegl):
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/formularz.html")
    sc, el = migawka(st, nr)
    assert sc["screenshot_width"] and sc["snapshot_id"] and el["Zamówienie testowe Jarvo"]["role"] == "document web"
    assert el["Hasło do konta"]["role"] == "password text" and el["Zapłać 129 zł"]["role"] == "push button"
    assert el["Imię i nazwisko"]["role"] == "entry" and el["Dostawa"]["role"] == "combo box"
    karta = el["Numer karty"]
    assert karta["role"] == "entry" and karta["frame"]["x"] > el["Płatność kartą"]["frame"]["x"]
    assert st.okno(nr).ramki, "ramka płatności z innej witryny to osobny proces (OOPIF)"
    assert all(e["element_token"].startswith(sc["snapshot_id"] + ":") for e in sc["elements"])


def test_niewczytana_ramka_bez_zgody_na_klikniecie(przegl):
    """Przeglądarka ładuje odległą ramkę dopiero po przewinięciu. Do tego czasu nie wolno w nią klikać."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/formularz.html")
    js(st, nr, """const f = document.createElement('iframe');
        f.title = 'Druga płatność'; f.loading = 'lazy'; f.style.marginTop = '100000px';
        f.src = 'https://jarvo-platnosci.test/platnosci.html'; document.body.append(f); true""")
    sc, el = migawka(st, nr)
    ramka = el["Druga płatność"]
    assert "unloaded" in ramka["states"] and "niewczytana" in sc["warning"]
    args = {"pid": st.pid, "window_id": nr, "element_token": ramka["element_token"]}
    assert ocen(Ctx(st), "click", args).kod == "nieznany_cel"
    assert el["Numer karty"]["frame"]["w"] > 0
    odczyty = []
    pierwotny = st._odczytaj_elementy
    st._odczytaj_elementy = lambda *a: odczyty.append(1) or pierwotny(*a)
    try:
        sc, el = migawka(st, nr)                          # ta sama ramka drugi raz: bez czekania i bez ostrzeżenia
    finally:
        del st._odczytaj_elementy
    assert len(odczyty) == 1 and "niewczytana" not in sc.get("warning", "")
    assert "unloaded" in el["Druga płatność"]["states"]


def test_jarvo_wypelnia_formularz_a_wrazliwe_konczy_oddaj(przegl):
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/formularz.html")
    ctx = Ctx(st)
    _, el = migawka(st, nr)
    cel = {"pid": st.pid, "window_id": nr}
    for etykieta, tekst in (("Imię i nazwisko", "Jan Kowalski"), ("E-mail", "jan@example.com")):
        args = {**cel, "element_token": el[etykieta]["element_token"], "text": tekst}
        assert ocen(ctx, "type_text", args).wolno, etykieta
        w = st.wywolaj("type_text", args, {})
        assert w["structuredContent"]["effect"] == "confirmed", w
    _, el = migawka(st, nr)
    assert el["Imię i nazwisko"]["value"] == "Jan Kowalski"
    for etykieta, nazwa, args in (
            ("Kod BLIK", "type_text", {"text": "123456"}), ("Numer karty", "type_text", {"text": "4111"}),
            ("Zapłać 129 zł", "click", {}), ("Zapłać kartą", "click", {}), ("Faktura (PDF)", "click", {})):
        w = ocen(ctx, nazwa, {**cel, "element_token": el[etykieta]["element_token"], **args})
        assert w.decyzja == zasady.CZLOWIEK, (etykieta, w.kod, w.powod)
    # hasło agent wpisuje sam, także bez celu w polu z fokusem na żywo
    assert ocen(ctx, "type_text", {**cel, "element_token": el["Hasło do konta"]["element_token"], "text": "x"}).wolno
    st.wywolaj("click", {**cel, "element_token": el["Hasło do konta"]["element_token"]}, {})
    assert ocen(ctx, "type_text", {**cel, "delivery_mode": "foreground", "text": "Lato2026!"}).wolno
    # Enter w polu e-mail wysłałby formularz z przyciskiem płatności
    st.wywolaj("click", {**cel, "element_token": el["E-mail"]["element_token"]}, {})
    w = ocen(ctx, "press_key", {**cel, "delivery_mode": "foreground", "key": "Return"})
    assert w.kod == "formularz_wrazliwy"


def test_okno_potwierdzenia_wybor_pliku_baner_i_pobrania(przegl):
    st, _, pobrane = przegl
    nr = otworz(st, "https://sklep.jarvo.test/formularz.html")
    ctx = Ctx(st)
    cel = {"pid": st.pid, "window_id": nr}
    _, el = migawka(st, nr)
    w = st.wywolaj("click", {**cel, "element_token": el["Podsumowanie"]["element_token"]}, {})
    assert w["structuredContent"].get("dialog") == {"type": "confirm"}
    _, okno = migawka(st, nr)
    assert ocen(ctx, "click", {**cel, "element_token": okno["OK"]["element_token"]}).kod == "okno_wrazliwe"
    assert ocen(ctx, "click", {**cel, "element_token": okno["Anuluj"]["element_token"]}).wolno
    assert st.wywolaj("click", {**cel, "element_token": okno["Anuluj"]["element_token"]}, {})["structuredContent"][
        "effect"] == "confirmed"
    _, el = migawka(st, nr)
    w = st.wywolaj("click", {**cel, "element_token": el["Dodaj załącznik"]["element_token"]}, {})
    assert w["isError"] and w["structuredContent"]["rule"] == "wybor_pliku"
    przed = dict(st.statystyki)
    for etykieta in ("Pobierz fakturę", "Pobierz instalator"):
        w = st.wywolaj("click", {**cel, "element_token": el[etykieta]["element_token"]}, {})
        assert w["structuredContent"]["effect"] == "confirmed" and "pobieranie pliku" in w["content"][0]["text"], w
    for _ in range(40):
        if st.statystyki["pobrane"] > przed["pobrane"] and st.statystyki["odrzucone"] > przed["odrzucone"]:
            break
        time.sleep(0.25)
    assert st.statystyki["pobrane"] == przed["pobrane"] + 1 and st.statystyki["odrzucone"] == przed["odrzucone"] + 1
    assert any(p.name.startswith("faktura") for p in pobrane.iterdir())
    assert not any(p.suffix == ".exe" for p in pobrane.rglob("*"))
    st.wywolaj("click", {**cel, "element_token": el["Pokaż baner"]["element_token"]}, {})
    _, po = migawka(st, nr)
    assert "Pobierz fakturę" not in po and "Ten baner przykrywa dół strony" in po    # środek pod banerem: pominięty
    w = st.wywolaj("click", {**cel, "element_token": el["Pobierz fakturę"]["element_token"]}, {})  # numer sprzed banera
    assert w["structuredContent"]["code"] == "element_przesloniety"
    assert w["structuredContent"]["zasloniety_przez"]["napis"] == "Ten baner przykrywa dół strony"


def test_padnieta_karta_wraca_po_ponownym_wczytaniu(przegl):
    """CI natywnie WARM (Chrome x64 w emulacji na Windows arm64): proces karty pada przy starcie strony, a martwa
    karta nie miała tytułu i polecenia do niej czekały do limitu. Sterownik wczytuje ją ponownie (najwyżej 3 razy
    na minutę). Tu padnięcie wywołuje Page.crash."""
    st, _, _ = przegl
    logi = []
    st.log = logi.append
    nr = otworz(st, "https://sklep.jarvo.test/formularz.html")
    okno = st.okno(nr)
    tytul = okno.tytul
    assert tytul and "jarvo.test" not in tytul
    try:
        st.b.wyslij("Page.crash", {}, okno.sesja, czas=3)
    except cdp.BladCDP:
        pass                                          # odpowiedzi nie ma: proces karty już nie żyje
    for _ in range(80):
        if any("wczytuję ją ponownie" in x for x in logi) and okno.tytul == tytul:
            try:
                if st.b.wyslij("Runtime.evaluate", {"expression": "document.title", "returnByValue": True},
                               okno.sesja, czas=3)["result"]["value"] == tytul:
                    break
            except cdp.BladCDP:
                pass
        time.sleep(0.25)
    else:
        raise AssertionError(f"karta nie wróciła: {logi}")
    assert sum("wczytuję ją ponownie" in x for x in logi) == 1, logi    # kilka zdarzeń jednego padnięcia = raz
    assert st.wywolaj("get_window_state", {"pid": st.pid, "window_id": nr}, {"max_image_dimension": 800})[
        "structuredContent"]["elements"]


def test_klik_w_punkt_trafia_w_element_strony(przegl):
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/sklep.html")
    ctx = Ctx(st)
    _, el = migawka(st, nr)
    f = el["Zapłać 129 zł"]["frame"]
    w = ocen(ctx, "click", {"pid": st.pid, "window_id": nr, "x": f["x"] + f["w"] / 2, "y": f["y"] + f["h"] / 2,
                            "delivery_mode": "foreground"})
    assert w.kod == "przycisk_wrazliwy"
    w = ocen(ctx, "click", {"pid": st.pid, "window_id": nr, "x": 99999, "y": 5, "delivery_mode": "foreground"})
    assert w.kod == "nieznany_cel"


def test_klik_elementem_na_przewinietej_stronie_i_pod_warstwa_bez_zdarzen(przegl):
    """Długa strona: przycisk 1500 px niżej (sterownik przewija stronę) i przycisk pod warstwą na cały ekran
    z pointer-events: none. Dotąd sprawdzenie punktu pytało o układ okna zamiast dokumentu i trafiało w warstwę,
    więc oba kliknięcia kończyły się fałszywym `element_przesloniety`. Paragon: zmiana strony = `confirmed`,
    przycisk bez działania = `suspected_noop`."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dluga.html")
    cel = {"pid": st.pid, "window_id": nr}
    sc, el = migawka(st, nr)
    assert "offscreen" in el["Przycisk na dole"]["states"] and "offscreen" not in el["Przycisk na górze"].get(
        "states", [])
    pozycja = {e["label"]: i for i, e in enumerate(sc["elements"])}
    assert pozycja["Przycisk na górze"] < pozycja["Przycisk na dole"] < pozycja["Koniec strony"]
    w = st.wywolaj("click", {**cel, "element_token": el["Przycisk na dole"]["element_token"]}, {})
    assert not w["isError"] and w["structuredContent"]["effect"] == "confirmed", w
    assert "nowe: paragraph „Kliknięto dół”" in w["structuredContent"]["message"]
    assert js(st, nr, "document.getElementById('wynik').textContent") == "Kliknięto dół" and js(st, nr, "scrollY") > 0
    w = st.wywolaj("click", {**cel, "element_token": el["Przycisk na górze"]["element_token"]}, {})
    assert w["structuredContent"]["effect"] == "confirmed", w
    assert js(st, nr, "document.getElementById('wynik').textContent") == "Kliknięto górę"
    w = st.wywolaj("click", {**cel, "element_token": el["Nic nie robi"]["element_token"]}, {})
    assert w["structuredContent"]["effect"] == "suspected_noop", w
    assert "nie powtarzaj" in w["structuredContent"]["message"]


def test_okno_zgody_na_gorze_migawki_a_przykryty_element_z_zasloniety_przez(przegl):
    """Okno zgody leży na końcu DOM i przykrywa całą stronę: w migawce jest zaraz po pasku adresu (numery poniżej
    10), elementy pod nim znikają, a klik elementem numerem sprzed okna kończy się odmową z tym, co zasłania."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dluga.html")
    cel = {"pid": st.pid, "window_id": nr}
    _, el = migawka(st, nr)
    w = st.wywolaj("click", {**cel, "element_token": el["Pokaż zgodę"]["element_token"]}, {})
    assert w["structuredContent"]["effect"] == "confirmed" and "dialog „Zgoda na ciasteczka”" in w["content"][0][
        "text"], w
    sc, po = migawka(st, nr)
    assert [e["label"] for e in sc["elements"][1:5]] == ["Zgoda na ciasteczka", "Ta strona używa ciasteczek.",
                                                         "Akceptuję", "Odrzucam"]
    assert po["Akceptuję"]["element_index"] < 10 and po["Zgoda na ciasteczka"]["role"] == "dialog"
    assert "Przycisk na górze" not in po and sc["covered_count"] > 0
    w = st.wywolaj("click", {**cel, "element_token": el["Przycisk na górze"]["element_token"]}, {})
    assert w["isError"] and w["structuredContent"]["code"] == "element_przesloniety", w
    assert w["structuredContent"]["zasloniety_przez"] == {"rola": "dialog", "napis": "Zgoda na ciasteczka",
                                                          "element_index": po["Zgoda na ciasteczka"]["element_index"]}
    assert js(st, nr, "document.getElementById('wynik').textContent") == "Nic nie kliknięto"
    w = st.wywolaj("click", {**cel, "element_token": po["Akceptuję"]["element_token"]}, {})
    assert w["structuredContent"]["effect"] == "confirmed" and "zniknęło: dialog „Zgoda na ciasteczka”" in w[
        "structuredContent"]["message"], w
    _, po = migawka(st, nr)
    assert "Przycisk na górze" in po and "Akceptuję" not in po


def test_klik_w_punkt_w_zaplac_po_przewinieciu_wymaga_czlowieka(przegl):
    """Zasady oceniają klik w punkt po elemencie, który Chrome naprawdę kliknie: na przewiniętej stronie pod
    przezroczystą warstwą bez zdarzeń wskaźnika w punkcie leży „Zapłać 129 zł”, więc klik robi człowiek. Dotąd
    sterownik opisywał zasadom element o przewinięcie wyżej albo warstwę i klik w płatność mógł przejść."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dluga.html")
    ctx = Ctx(st)
    js(st, nr, "document.querySelector('button[type=submit]').scrollIntoView({block: 'center'})")
    assert js(st, nr, "scrollY") > 1000
    _, el = migawka(st, nr)
    f = el["Zapłać 129 zł"]["frame"]
    assert "offscreen" not in el["Zapłać 129 zł"].get("states", [])
    punkt = {"pid": st.pid, "window_id": nr, "x": f["x"] + f["w"] / 2, "y": f["y"] + f["h"] / 2,
             "delivery_mode": "foreground"}
    opis = st.opis_w_punkcie(nr, punkt["x"], punkt["y"])
    assert (opis["rola"], opis["nazwa"]) == ("push button", "Zapłać 129 zł"), opis
    w = ocen(ctx, "click", punkt)
    assert (w.decyzja, w.kod) == (zasady.CZLOWIEK, "przycisk_wrazliwy"), (w.kod, w.powod)


def test_natywny_test_komputera_na_zywo(tmp_path):
    """Cała droga jak u Hermesa: `jarvo komputer on` (usługa: proxy z samotestem, przeglądarka, wejście z zasadami),
    bramka floty, 135 sprawdzeń scripts/komputer_natywny_test.py, `jarvo komputer off`."""
    import subprocess
    root = Path(tempfile.mkdtemp(prefix="jkz"))
    env = {**os.environ, "JARVO_ROOT": str(root), "JARVO_PANEL_PORT": "19200",
           "JARVO_KOMPUTER_PORT_PROXY": str(wolny_port()), "PYTHONUTF8": "1"}
    env.pop("JARVO_KOMPUTER_GNIAZDO", None)
    try:
        wynik = subprocess.run([sys.executable, "-I", "-X", "utf8", str(REPO / "scripts" / "komputer_natywny_test.py"),
                                "--uruchom"], capture_output=True, text=True, encoding="utf-8", env=env, timeout=600)
        assert wynik.returncode == 0, (wynik.stdout[-3000:], wynik.stderr[-2000:])
        assert " zaliczone" in wynik.stdout and "niezaliczone" not in wynik.stdout
        assert not (root / "stan" / "komputer" / "usluga.json").exists()         # usługa zatrzymana i posprzątana
    finally:
        shutil.rmtree(root, ignore_errors=True)


def js(st, nr, wyrazenie: str, czekaj: bool = False):
    """Wyrażenie w głównym świecie strony karty `nr` (tylko w testach: sprawdzenie stanu strony)."""
    w = st.b.wyslij("Runtime.evaluate", {"expression": wyrazenie, "returnByValue": True, "awaitPromise": czekaj},
                    st.okno(nr).sesja, czas=30)
    return (w.get("result") or {}).get("value")


def udp(port: int) -> socket.socket:
    """Słuchacz UDP na 127.0.0.1 (port z zakresu próby, a zajęty: dowolny wolny)."""
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        s.bind(("127.0.0.1", port))
    except OSError:
        s.bind(("127.0.0.1", 0))
    s.settimeout(0.3)
    return s


def test_webrtc_i_webtransport_bez_udp_poza_proxy(przegl):
    """WebRTC (STUN) i WebTransport (QUIC) idą po UDP, czyli poza proxy: przeglądarka Jarva nie wysyła ani jednego
    datagramu (flaga --force-webrtc-ip-handling-policy=disable_non_proxied_udp; bez niej STUN dochodzi do
    127.0.0.1, sprawdzone na chrome-headless-shell 153 i Chrome for Testing 156)."""
    st, _, _ = przegl
    stun, quic = udp(19208), udp(19209)
    odebrane: list = []

    def sluchaj(s):
        koniec = time.time() + 15
        while time.time() < koniec:
            try:
                odebrane.append(s.recvfrom(4096)[1])
            except (TimeoutError, socket.timeout):
                pass
            except OSError:
                return
    watki = [threading.Thread(target=sluchaj, args=(s,), daemon=True) for s in (stun, quic)]
    for w in watki:
        w.start()
    try:
        nr = otworz(st, "https://sklep.jarvo.test/sklep.html")
        wynik = js(st, nr, """(async () => {
          const w = {kandydaci: []};
          const pc = new RTCPeerConnection({iceServers: [{urls: 'stun:127.0.0.1:%d'}]});
          pc.createDataChannel('x');
          pc.onicecandidate = e => { if (e.candidate) w.kandydaci.push(e.candidate.candidate); };
          await pc.setLocalDescription(await pc.createOffer());
          await new Promise(r => setTimeout(r, 3000));
          pc.close();
          if (typeof WebTransport !== 'undefined') {
            try { const t = new WebTransport('https://127.0.0.1:%d/');
                  w.wt = await Promise.race([t.ready.then(() => 'gotowe'),
                                             new Promise(r => setTimeout(() => r('czas'), 3000))]);
            } catch (e) { w.wt = 'blad'; }
          }
          return w; })()""" % (stun.getsockname()[1], quic.getsockname()[1]), czekaj=True)
        time.sleep(1)
    finally:
        for s in (stun, quic):
            s.close()
    assert wynik["kandydaci"] == [], wynik
    assert wynik.get("wt") in (None, "blad"), wynik
    assert odebrane == [], odebrane


def test_podglad_i_wejscie_wlasciciela(przegl):
    """Ekran w HQ (J10): klatki Page.startScreencast aktywnej karty, a „Przejmij”: klik, tekst, okno JavaScript
    i plik od właściciela wprost do karty (bez twardych zasad: robi je człowiek)."""
    st, _, pobrane = przegl
    nr = otworz(st, "https://sklep.jarvo.test/formularz.html")
    st.wywolaj("bring_to_front", {"window_id": nr}, {})
    k = st.podglad()
    assert k["typ"] == "image/jpeg" and base64.b64decode(k["dane"])[:3] == b"\xff\xd8\xff" and k["aktywne"] == nr
    assert k["szer_css"] and k["wys_css"] and any(o["window_id"] == nr for o in k["okna"])
    for _ in range(20):                         # strona dorysowuje jeszcze ramkę płatności: do pierwszej ciszy
        nastepna = st.podglad(po=k["nr"], czekaj=0.3)
        if nastepna.get("bez_zmian"):
            break
        k = nastepna
    assert nastepna["bez_zmian"] is True and nastepna["nr"] == k["nr"]
    sc, el = migawka(st, nr)
    sz, wy = st.okno(nr).rozmiar

    def ulamek(e):
        f = e["frame"]
        skala = st.okno(nr).skala
        return (f["x"] + f["w"] / 2) / skala / sz, (f["y"] + f["h"] / 2) / skala / wy
    x, y = ulamek(el["Sprawdź dane"])
    assert st.wejscie_wlasciciela({"typ": "klik", "x": x, "y": y}) == {"ok": True}
    assert js(st, nr, "document.getElementById('wynik').textContent") == "Dane sprawdzone"
    assert st.podglad(po=k["nr"], czekaj=3)["nr"] > k["nr"]                 # zmiana strony: nowa klatka
    x, y = ulamek(el["Hasło do konta"])
    st.wejscie_wlasciciela({"typ": "klik", "x": x, "y": y})
    assert st.wejscie_wlasciciela({"typ": "tekst", "tekst": "haslo-wlasciciela"})["ok"]
    assert js(st, nr, "document.querySelector('[name=haslo]').value") == "haslo-wlasciciela"
    # okno potwierdzenia płatności zatwierdza właściciel
    x, y = ulamek(el["Podsumowanie"])
    st.wejscie_wlasciciela({"typ": "klik", "x": x, "y": y})
    klatka = st.podglad(czekaj=0.5)
    assert klatka["dialog"]["typ"] == "confirm" and "zapłacić" in klatka["dialog"]["wiadomosc"]
    assert st.wejscie_wlasciciela({"typ": "klik", "x": 0.5, "y": 0.5})["ok"] is False      # strona stoi pod oknem
    assert st.wejscie_wlasciciela({"typ": "dialog", "ok": True}) == {"ok": True}
    assert js(st, nr, "window.potwierdzone") is True
    # wybór pliku: właściciel klika „Dodaj załącznik”, a plik bierze tylko z katalogu wysylane
    (st.wysylane).mkdir(parents=True, exist_ok=True)
    (st.wysylane / "faktura-wlasciciela.pdf").write_bytes(b"%PDF-1.4 test")
    x, y = ulamek(el["Dodaj załącznik"])
    st.wejscie_wlasciciela({"typ": "klik", "x": x, "y": y})
    for _ in range(20):
        if st.okno(nr).wybor_wlasciciela:
            break
        time.sleep(0.1)
    assert st.podglad(czekaj=0.3).get("wybor_pliku") or st.okno(nr).wybor_wlasciciela
    assert st.wejscie_wlasciciela({"typ": "plik", "pliki": ["../pobrane"]})["ok"] is False
    assert st.wejscie_wlasciciela({"typ": "plik", "pliki": ["faktura-wlasciciela.pdf"]}) == {"ok": True, "pliki": 1}
    assert js(st, nr, "document.querySelector('[name=faktura]').files[0].name") == "faktura-wlasciciela.pdf"
    assert st.wejscie_wlasciciela({"typ": "adres", "url": "file:///C:/"})["ok"] is False
    assert st.wejscie_wlasciciela({"typ": "adres", "url": "https://sklep.jarvo.test/sklep.html"})["ok"]
    st.zatrzymaj_podglad()
    assert not st.podglad_wlaczony


def test_podglad_limit_klatek_i_zrzuty_ruchomej_strony(przegl):
    """Podgląd w HQ nie zjada procesora: klatka potwierdzana po 1/klatki s (3 kl./s, nie 50), ruchoma strona przechodzi
    ze screencastu na zrzuty, a po PODGLAD_SPOKOJ s bez zmian wraca screencast (spokojna strona nie daje klatek)."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/sklep.html")
    st.wywolaj("bring_to_front", {"window_id": nr}, {})
    js(st, nr, "window.__ruch = true; (function f() { document.body.style.background = "
               "`hsl(${Math.round(performance.now()) % 360},60%,50%)`; if (window.__ruch) requestAnimationFrame(f); })(); 1")
    k = st.podglad(klatki=3)
    t0, klatki = time.monotonic(), 0
    while time.monotonic() - t0 < 4:
        nastepna = st.podglad(po=k["nr"], czekaj=1, klatki=3)
        if not nastepna.get("bez_zmian"):
            klatki, k = klatki + 1, nastepna
    assert 6 <= klatki <= 15, klatki                         # ok. 3 kl./s przez 4 s, a bez limitu ok. 200
    assert st._podglad["tryb"] == "zrzuty" and base64.b64decode(k["dane"])[:2] == b"\xff\xd8"
    js(st, nr, "window.__ruch = false; 1")
    koniec = time.monotonic() + sterownik_cdp.PODGLAD_SPOKOJ + 5
    while st._podglad["tryb"] == "zrzuty" and time.monotonic() < koniec:
        k = {**k, **st.podglad(po=k["nr"], czekaj=1)}
    assert st._podglad["tryb"] == "screencast"
    for _ in range(10):                                     # pierwsza klatka nowego screencastu, potem cisza
        nastepna = st.podglad(po=k["nr"], czekaj=1)
        if nastepna.get("bez_zmian"):
            break
        k = nastepna
    assert nastepna.get("bez_zmian") is True
    st.zatrzymaj_podglad()


def test_pasek_adresu_jak_w_chromium_z_pulpitu(przegl):
    """Element 0 migawki to pasek adresu (ta sama nazwa co w Chromium z pulpitu): klik, type z adresem, key return
    otwiera stronę bez zmian w poleceniach Jarva, a type z nową linią na końcu robi to w jednym wywołaniu
    (paragon `adres: …`); adresy spoza http(s) nie przechodzą."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/sklep.html")
    ctx = Ctx(st)
    cel = {"pid": st.pid, "window_id": nr}
    sc, _ = migawka(st, nr)
    pasek = sc["elements"][0]
    assert (pasek["role"], pasek["label"], pasek["value"]) == ("entry", sterownik_cdp.PASEK,
                                                               "https://sklep.jarvo.test/sklep.html")
    klik = {**cel, "element_token": pasek["element_token"]}
    assert ocen(ctx, "click", klik).wolno
    assert st.wywolaj("click", klik, {})["structuredContent"]["effect"] == "confirmed"
    pisz = {**cel, "delivery_mode": "foreground", "text": "sklep.jarvo.test/formularz.html"}
    assert ocen(ctx, "type_text", pisz).wolno
    assert st.wywolaj("type_text", pisz, {})["structuredContent"]["effect"] == "confirmed"
    enter = {**cel, "delivery_mode": "foreground", "key": "Return"}
    assert ocen(ctx, "press_key", enter).wolno
    w = st.wywolaj("press_key", enter, {})
    assert w["structuredContent"]["effect"] == "confirmed" and "adres: sklep.jarvo.test/formularz.html" in w[
        "structuredContent"]["message"], w
    for _ in range(40):
        st.wywolaj("list_windows", {}, {})
        if st.okno(nr).tytul == "Zamówienie testowe Jarvo":
            break
        time.sleep(0.25)
    assert st.okno(nr).url == "https://sklep.jarvo.test/formularz.html" and st.okno(nr).pasek is None
    # javascript: odrzucają zasady tekstu, file: sam pasek (gdyby zasady przepuściły)
    st.wywolaj("click", klik | {"element_token": migawka(st, nr)[0]["elements"][0]["element_token"]}, {})
    assert not ocen(ctx, "type_text", {**pisz, "text": "javascript:alert(1)"}).wolno
    w = st.wywolaj("type_text", {**pisz, "text": "file:///C:/Windows/win.ini\n"}, {})
    assert w["isError"] and w["structuredContent"]["code"] == "adres" and st.okno(nr).url.startswith("https://")
    # adres w dwóch krokach: klik w pasek i `type` z nową linią na końcu (Enter w tym samym wywołaniu)
    st.wywolaj("click", klik | {"element_token": migawka(st, nr)[0]["elements"][0]["element_token"]}, {})
    jednym = {**pisz, "text": "sklep.jarvo.test/dluga.html\n"}
    assert ocen(ctx, "type_text", jednym).wolno
    w = st.wywolaj("type_text", jednym, {})
    assert w["structuredContent"]["effect"] == "confirmed" and "adres: sklep.jarvo.test/dluga.html" in w[
        "structuredContent"]["message"], w


def test_skrypt_strony_przenosi_fokus_do_hasla(przegl):
    """Pole „Kod rabatowy” przy fokusie przenosi go do pola hasła: tekst, który zasady przepuściły dla zwykłego
    pola, nie trafi do hasła (fokus sprawdzony tuż przed pisaniem)."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/fokus.html")
    ctx = Ctx(st)
    _, el = migawka(st, nr)
    cel = {"pid": st.pid, "window_id": nr}
    args = {**cel, "element_token": el["Kod rabatowy"]["element_token"], "text": "RABAT10"}
    assert ocen(ctx, "type_text", args).wolno                     # zwykłe pole: zasady przepuszczają
    w = st.wywolaj("type_text", args, {})
    assert w["isError"] and w["structuredContent"]["code"] == "fokus_zmieniony", w
    assert js(st, nr, "document.querySelector('[name=haslo]').value") == ""
    # pisanie bez celu: zasady oceniły pole „Uwagi”, a strona przeniosła fokus do hasła przed pisaniem
    st.wywolaj("click", {**cel, "element_token": el["Uwagi"]["element_token"]}, {})
    assert ocen(ctx, "type_text", {**cel, "text": "abc"}).wolno
    js(st, nr, "document.querySelector('[name=haslo]').focus()")
    w = st.wywolaj("type_text", {**cel, "text": "abc"}, {})
    assert w["structuredContent"]["code"] == "fokus_zmieniony" and js(st, nr, "document.querySelector("
                                                                         "'[name=haslo]').value") == ""
    st.wywolaj("click", {**cel, "element_token": el["Uwagi"]["element_token"]}, {})
    assert ocen(ctx, "type_text", {**cel, "text": "abc"}).wolno
    assert st.wywolaj("type_text", {**cel, "text": "abc"}, {})["structuredContent"]["effect"] == "confirmed"
    # znak po znaku: fokus przeniesiony po ocenie zatrzymuje klawisz (hasło agent wpisuje sam, ale tylko tam,
    # gdzie zasady oceniły pole)
    assert ocen(ctx, "press_key", {**cel, "key": "x"}).wolno
    js(st, nr, "document.querySelector('[name=haslo]').focus()")
    w = st.wywolaj("press_key", {**cel, "key": "x"}, {})
    assert w["structuredContent"]["code"] == "fokus_zmieniony" and js(st, nr, "document.querySelector("
                                                                         "'[name=haslo]').value") == ""
    assert ocen(ctx, "press_key", {**cel, "key": "x"}).wolno


def test_fokus_zmieniony_mowi_gdzie_jest_fokus(monkeypatch):
    """Odmowa pisania po kliknięciu rozróżnia trzy przypadki: fokus w innym polu, brak fokusu i brak odczytu (ten
    ostatni to kłopot z odczytem strony, nie skrypt strony, który zabrał fokus)."""
    st = object.__new__(sterownik_cdp.Sterownik)
    st._wpisane_hasla = set()
    okno = type("Okno", (), {"dialog": None})()
    cel = ("s", 5, "ramka")
    monkeypatch.setattr(st, "_zawiera", lambda _o, a, b: a == b, raising=False)
    monkeypatch.setattr(st, "opis_wezla", lambda _o, *_w: {"rola": "pole tekstu", "napis": "E-mail"}, raising=False)
    for fokus, fragment in ((("s", 9, None), "fokus ma pole tekstu „E-mail”"), (None, "żadne pole nie ma fokusu"),
                            (False, "nie udało się odczytać, które pole ma fokus")):
        monkeypatch.setattr(st, "_element_fokusu", lambda _o, f=fokus: f, raising=False)
        with pytest.raises(sterownik_cdp.BladSterownika) as e:
            st._sprawdz_fokus_w(okno, cel)
        assert e.value.kod == "fokus_zmieniony" and fragment in e.value.tekst
    monkeypatch.setattr(st, "_element_fokusu", lambda _o: cel, raising=False)
    st._sprawdz_fokus_w(okno, cel)                                  # fokus w polu: bez błędu


def test_karta_gdy_pola_zjezdzaja_miedzy_dojazdem_a_wcisnieciem(przegl, wejscie, monkeypatch, tmp_path):
    """Ramka karty dokłada przycisk nad polami 50 ms po zatrzymaniu kursora, więc pole zjeżdża w chwili między
    dojazdem a wciśnięciem: sterownik sprawdza środek pola tuż przed wciśnięciem, a gdy mimo to kliknie obok
    (fokus poza polem, pole w nowym miejscu), celuje i klika jeszcze raz. 13.12 bez tego kliknięcie trafiało w puste
    miejsce („żadne pole nie ma fokusu”): na tej stronie 7 z 12 prób, a w pełnych biegach testów karty z sejfu pod
    obciążeniem 3 razy jednego dnia; po obu krokach 288 prób pod obciążeniem bez błędu."""
    st, _, _ = przegl
    (tmp_path / "floty.json").write_text(json.dumps({"numer": "4242424242424242", "waznosc": "12/31", "cvc": "123",
                                                     "imie": ""}), encoding="utf-8")
    monkeypatch.setattr(st, "sejf_kart", tmp_path)
    for proba in range(3):
        nr = otworz(st, f"https://sklep.jarvo.test/checkout_przesun.html?ms=50&p={proba}")
        w = Mcp(wejscie).narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_card": {"card": "floty"}}]})
        calosc = json.dumps(w, ensure_ascii=False)
        assert not w["isError"] and "końcówka 4242" in calosc, calosc


def test_fokus_po_kliknieciu_drugi_dojazd_tylko_gdy_pole_sie_przesunelo(monkeypatch):
    """Pole, które zjechało między ostatnim sprawdzeniem środka a wciśnięciem (pod obciążeniem to okno się wydłuża),
    dostaje jeden nowy dojazd i kliknięcie; gdy pole stoi w miejscu, a fokus jest gdzie indziej, tekst nie idzie
    (`fokus_zmieniony`) i drugiego kliknięcia nie ma."""
    st = object.__new__(sterownik_cdp.Sterownik)
    st._wpisane_hasla = set()
    okno = type("Okno", (), {"dialog": None})()
    cel, inne = ("s", 5, "ramka"), ("s", 9, None)
    klikniecia, fokus = [], [None]
    monkeypatch.setattr(st, "_element_fokusu", lambda _o: fokus[0], raising=False)
    monkeypatch.setattr(st, "_zawiera", lambda _o, a, b: a == b, raising=False)
    monkeypatch.setattr(st, "opis_wezla", lambda _o, *_w: {"rola": "pole tekstu", "napis": "E-mail"}, raising=False)
    monkeypatch.setattr(st, "_srodek", lambda _o, *_c: (100.0, 240.0), raising=False)
    monkeypatch.setattr(st, "_dojedz", lambda _o, _c, x, y: (x, y), raising=False)

    def mysz(_o, x, y, cel=None):
        klikniecia.append((x, y))
        fokus[0] = cel                                              # drugie kliknięcie trafia w pole
    monkeypatch.setattr(st, "_mysz", mysz, raising=False)
    st._fokus_po_kliknieciu(okno, cel, 100.0, 200.0)                # pole zjechało o 40 px: nowy dojazd i kliknięcie
    assert klikniecia == [(100.0, 240.0)]
    klikniecia.clear()
    fokus[0] = inne
    with pytest.raises(sterownik_cdp.BladSterownika) as e:          # pole na miejscu, fokus zabrany: bez drugiego kliknięcia
        st._fokus_po_kliknieciu(okno, cel, 100.0, 240.0)
    assert e.value.kod == "fokus_zmieniony" and klikniecia == []


def test_file_i_siec_lokalna_zablokowane(przegl):
    st, proxy, _ = przegl
    nr = otworz(st, "file:///")
    time.sleep(1)
    st.wywolaj("list_windows", {}, {})
    assert not st.okno(nr).url.startswith("file:")
    przed = proxy.statystyki.zablokowane
    port = wolny_port()
    serwer = socket.socket()
    serwer.bind(("127.0.0.1", port))
    serwer.listen(4)
    serwer.settimeout(0.5)
    try:
        otworz(st, f"http://127.0.0.1:{port}/panel")
        # czekamy na blokadę w filtrze, nie stałą chwilę: pod obciążeniem (6 procesów testów na 4 vCPU) Chrome wysyła
        # żądanie później niż po 1,5 s (25.11: zablokowane 0 > 0)
        koniec = time.monotonic() + 20
        while proxy.statystyki.zablokowane <= przed and time.monotonic() < koniec:
            time.sleep(0.1)
        with pytest.raises((TimeoutError, socket.timeout)):
            serwer.accept()                         # przeglądarka nie dotarła do serwera na pętli zwrotnej
    finally:
        serwer.close()
    assert proxy.statystyki.zablokowane > przed


def test_adres_zakazany_cofniety_bez_zdarzen_strony(przegl):
    """Chrome for Testing 156 nie wstrzymuje pierwszej nawigacji karty z Target.createTarget do
    Runtime.runIfWaitingForDebugger (chrome-headless-shell 153 tak): gdy podpięcie karty się spóźniło, file:///
    wczytywał się przed Fetch.enable i Page.enable, bez Fetch.requestPaused i zdarzeń Page.*, i zostawał w karcie.
    Cofnięcie idzie też po zmianie celu (Target.targetInfoChanged, zdarzenie przeglądarki): karta bez Fetch i Page
    przechodzi na file:/// i wraca na pustą stronę."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/sklep.html")
    okno = st.okno(nr)

    def adres():
        try:
            return js(st, nr, "location.href")
        except cdp.BladCDP:
            return None                                  # strona w trakcie nawigacji
    przed = st.statystyki["nawigacje_zablokowane"]
    st.b.wyslij("Fetch.disable", {}, okno.sesja)
    st.b.wyslij("Page.disable", {}, okno.sesja)
    try:
        st.b.wyslij("Page.navigate", {"url": "file:///"}, okno.sesja)
        for _ in range(40):
            if adres() == "about:blank":
                break
            time.sleep(0.25)
        assert adres() == "about:blank" and okno.url == "about:blank"
        assert st.statystyki["nawigacje_zablokowane"] > przed
    finally:
        st.b.wyslij("Page.enable", {}, okno.sesja)
        st.b.wyslij("Fetch.enable", {"patterns": st._wzorce_fetch()}, okno.sesja)


def test_karta_zamknieta_w_trakcie_przygotowania_bez_czekania(przegl, monkeypatch):
    """Samotest proxy usługi otwiera kartę i zamyka ją zaraz po odmowie filtra. Chrome nie odpowiada na polecenia
    odłączonej sesji, więc przygotowanie tej karty (Page.enable…) czekało 4 × 15 s i zostawiało w komputer.log
    cztery wpisy „nie odpowiedziała w czasie”. Odłączenie kończy je od razu (cdp.KoniecCelu), bez wpisu."""
    st, proxy, _ = przegl
    logi: list = []
    monkeypatch.setattr(st, "log", logi.append)
    monkeypatch.setattr(sterownik_cdp, "CZAS_PRZYGOTOWANIA", 2.0)
    przed = proxy.statystyki.zablokowane
    cel = st.b.wyslij("Target.createTarget", {"url": f"https://127.0.0.1:{wolny_port()}/jarvo-samotest"})["targetId"]
    koniec = time.monotonic() + 15
    while time.monotonic() < koniec and proxy.statystyki.zablokowane == przed:
        time.sleep(0.01)
    st.b.wyslij("Target.closeTarget", {"targetId": cel}, czas=5)
    time.sleep(3)
    assert proxy.statystyki.zablokowane > przed and cel not in st._po_celu
    assert not [x for x in logi if "nie odpowiedziała" in x], logi


def test_postoj_przenosi_strony_na_pusta_karte(przegl):
    """Postój: karta ze stroną (także z pytaniem strony przed wyjściem) przechodzi na about:blank, a strona zostaje
    w historii karty; pusta karta nie jest ruszana drugi raz."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/sklep.html")
    js(st, nr, "window.onbeforeunload = (e) => { e.preventDefault(); e.returnValue = 'x'; return 'x'; }")
    assert st.zaparkuj() >= 1
    assert all(o.url == "about:blank" for o in st.okna()) and js(st, nr, "location.href") == "about:blank"
    historia = st.b.wyslij("Page.getNavigationHistory", {}, st.okno(nr).sesja)
    assert "sklep.html" in historia["entries"][historia["currentIndex"] - 1]["url"]
    assert st.zaparkuj() == 0 and st.wlasciciel_przy_oknie() is False


# ---------------------------------------------------------------------- jak telefon: paczka, czekanie, nawigacja

@pytest.fixture
def wejscie(przegl, tmp_path):
    """Wejście natywne z twardymi zasadami na prawdziwym sterowniku (jak w usłudze, bez kanałów)."""
    st, _, _ = przegl
    w = wejscie_natywne.WejscieNatywne(tmp_path / "komputer", "token-wlasciciela-testowy")
    w.sterownik = st
    yield w


class Mcp:
    """Agent na kanale `cua` (para gniazd): wiadomości MCP przez SesjaNatywna (zasady, dziennik) do sterownika."""

    def __init__(self, wej, grupa: dict | None = None):
        self.a, b = socket.socketpair()
        self.a.settimeout(150)
        sesja = wejscie_natywne.SesjaNatywna(b, wej)
        wej.sesje.add(sesja)
        if grupa:                                    # powiadomienie bramki: grupa ekranu, karta, rozmowa
            sesja._od_agenta(json.dumps({"jsonrpc": "2.0", "method": wejscie_natywne.wejscie.GRUPA,
                                         "params": grupa}).encode())
        self.sesja = sesja
        threading.Thread(target=sesja.obsluz, daemon=True).start()
        self.n, self.bufor = 0, b""

    def narzedzie(self, nazwa: str, args: dict) -> dict:
        self.n += 1
        self.a.sendall((json.dumps({"jsonrpc": "2.0", "id": self.n, "method": "tools/call",
                                    "params": {"name": nazwa, "arguments": args}}) + "\n").encode())
        while True:
            while b"\n" not in self.bufor:
                k = self.a.recv(1 << 16)
                assert k, "wejście zamknęło sesję"
                self.bufor += k
            linia, self.bufor = self.bufor.split(b"\n", 1)
            odp = json.loads(linia)
            if odp.get("id") == self.n:
                return odp["result"]

    def zamknij(self):
        self.a.close()


def test_paczka_staje_na_kroku_platnosci_a_dalszych_nie_wykonuje(przegl, wejscie):
    """run_steps przez wejście: zasady oceniają każdy krok na stronie po poprzednim. Okno zgody otwarte i zamknięte
    po napisie, a krok „Zapłać 129 zł” (poza ekranem) robi właściciel: paczka kończy się na nim z `czlowiek`,
    a następny krok nie idzie. W dzienniku sama paczka i każdy krok."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dluga.html")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [
            {"click": {"text": "Pokaż zgodę"}},
            {"click": {"text": "Odrzucam", "role": "button"}},
            {"tool": "click", "args": {"name": "Zapłać 129 zł"}},
            {"click": {"text": "Przycisk na górze"}}]})
    finally:
        k.zamknij()
    sc = w["structuredContent"]
    assert w["isError"] and (sc["total"], sc["executed"], sc["failed_step"]) == (4, 3, 2), sc
    assert (sc["decision"], sc["code"], sc["rule"], sc["next_step"]) == ("czlowiek", "wymaga_czlowieka",
                                                                         "przycisk_wrazliwy", "ask_owner")
    assert [r["ok"] for r in sc["steps"]] == [True, True, False]
    assert sc["steps"][1]["target"]["role"] == "push button"
    assert "zniknęło: dialog „Zgoda na ciasteczka”" in sc["steps"][1]["message"], sc["steps"][1]
    assert "niewykonane: 1" in w["content"][0]["text"]
    assert js(st, nr, "getComputedStyle(document.getElementById('zgoda')).display") == "none"
    assert js(st, nr, "document.getElementById('wynik').textContent") == "Nic nie kliknięto"    # krok 4 nie poszedł
    wpisy = list(wejscie.dziennik.ostatnie)
    assert any(x["narzedzie"] == "run_steps" and x["decyzja"] == "tak" for x in wpisy)
    assert [x["decyzja"] for x in wpisy if x["narzedzie"] == "click"] == ["tak", "tak", "czlowiek"]


def test_okienko_jestem_czlowiekiem_raz_na_strone_potem_telefon_i_wlasciciel(przegl, wejscie):
    """16.11 Jarvo klikał to samo pole Turnstile „Potwierdź, że jesteś człowiekiem” godzinę i nie dał znać
    właścicielowi. Jedno kliknięcie na stronę (bez karty: w sesji); drugie i każde po nieudanej weryfikacji na stronie
    (nowa sesja) to odmowa `weryfikacja_czlowieka` z drogą Komputer → telefon floty → właściciel (kanban_block)."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/weryfikacja.html")
    krok = {"click": {"text": "Potwierdź, że jesteś człowiekiem", "role": "checkbox"}}
    zaznaczone = "document.getElementById('czlowiek').checked"
    zadanie = {"grupa": "p1-" + "e" * 32}                                  # obie sesje to jedno zadanie (jedno okno)
    k = Mcp(wejscie, zadanie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [krok]})
        assert not w["isError"] and js(st, nr, zaznaczone) is True, w
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [krok]})
    finally:
        k.zamknij()
    sc = w["structuredContent"]
    assert w["isError"] and (sc["code"], sc["rule"], sc["next_step"]) == (
        "zablokowane", "weryfikacja_czlowieka", "choose_another_way"), sc
    tekst = sc["steps"][0]["message"]
    assert "już było" in tekst and "jarvo.test" in tekst
    assert tekst.index("telefonie floty") < tekst.index("kanban_block") and "needs_input" in tekst
    assert js(st, nr, zaznaczone) is True                                  # drugie kliknięcie nie poszło
    k = Mcp(wejscie, zadanie)                                              # nowa sesja: strona po nieudanej weryfikacji
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Pokaż błąd"}}, krok]})
    finally:
        k.zamknij()
    sc = w["structuredContent"]
    assert (sc["failed_step"], sc["rule"]) == (1, "weryfikacja_czlowieka"), sc
    assert "nieudaną weryfikację" in sc["steps"][1]["message"]
    assert [x["decyzja"] for x in wejscie.dziennik.ostatnie if x.get("cel", "").startswith("check box")] == [
        "tak", "odmowa", "odmowa"]


def test_cel_napisem_niejednoznaczny_albo_bez_dopasowania_to_odmowa_bez_dzialania(przegl, wejscie):
    """Napis pasujący do kilku elementów (dwa przyciski z „Zapłać”) albo do żadnego: odmowa kroku z kandydatami
    i numerami z migawki, nic nie kliknięte, kolejne kroki nie idą; numer z odmowy działa w następnej paczce."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/sklep.html")
    przyciski = js(st, nr, "document.querySelectorAll('button').length")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "zapłać"}},
                                                                 {"click": {"text": "Pokaż baner"}}]})
        sc = w["structuredContent"]
        assert w["isError"] and (sc["executed"], sc["failed_step"]) == (1, 0) and "decision" not in sc, sc
        krok = sc["steps"][0]
        assert (krok["code"], krok["phase"]) == ("cel_niejednoznaczny", "find")
        assert sorted(e["label"][:12] for e in krok["kandydaci"]) == ["Zapłać 129 z", "Zapłać klucz"]
        assert "[ukryte przez Komputer Jarva]" in json.dumps(krok, ensure_ascii=False)    # klucz z napisu ukryty
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [
            {"click": {"text": "Nie ma takiego przycisku"}, "timeout_ms": 300}]})
        assert w["structuredContent"]["steps"][0]["code"] == "brak_celu"
        assert js(st, nr, "document.querySelectorAll('button').length") == przyciski       # „Pokaż baner” nie poszedł
        # dokładny napis wygrywa z fragmentem: „Szukaj” to przycisk, nie pole „Szukaj w sklepie”
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Szukaj"}}]})
        assert not w["isError"] and w["structuredContent"]["steps"][0]["target"]["role"] == "push button", w
        # klucz z numerem kandydata: przycisk z kluczem nie jest wrażliwy, ale „Zapłać 129 zł” jest
        zaplac = next(e for e in krok["kandydaci"] if e["label"].startswith("Zapłać 129"))
        w = k.narzedzie("run_steps", {"window_id": nr, "snapshot_id": krok["snapshot_id"],
                                      "steps": [{"click": {"element_index": zaplac["element_index"]}}]})
        assert w["structuredContent"]["decision"] == "czlowiek", w
    finally:
        k.zamknij()


def test_wait_for_tekst_po_chwili_zniknienie_adres_i_czysty_limit(przegl, wejscie):
    """wait_for liczy w sterowniku: tekst, który strona dopisze po 1,5 s, jest; tekstu, którego nie będzie, nie ma
    po limicie (błąd `czas_minal`, bez wyjątku); zniknięcie i adres. W paczce wait_for przed klikiem czeka na
    przycisk, który pojawi się później."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dluga.html")
    js(st, nr, "setTimeout(() => document.body.insertAdjacentHTML('afterbegin', '<p>Gotowe po chwili</p>'), 1500); 1")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("wait_for", {"window_id": nr, "text": "gotowe  PO chwili", "timeout_ms": 8000})
        sc = w["structuredContent"]
        assert not w["isError"] and sc["met"] is True and 1000 <= sc["waited_ms"] < 8000, sc
        start = time.monotonic()
        w = k.narzedzie("wait_for", {"window_id": nr, "text": "Tego tekstu nie będzie", "timeout_ms": 700})
        sc = w["structuredContent"]
        assert w["isError"] and sc["code"] == "czas_minal" and sc["met"] is False and sc["waited_ms"] >= 700, sc
        assert time.monotonic() - start < 5
        w = k.narzedzie("wait_for", {"window_id": nr, "text": "Gotowe po chwili", "gone": True, "timeout_ms": 300})
        assert w["structuredContent"]["code"] == "czas_minal" and "nadal jest" in w["structuredContent"]["message"]
        w = k.narzedzie("wait_for", {"window_id": nr, "url": "https://sklep.jarvo.test/*.html"})
        assert not w["isError"], w["content"][0]["text"]
        assert k.narzedzie("wait_for", {"window_id": nr})["structuredContent"]["code"] == "warunek"
        js(st, nr, "setTimeout(() => { const b = document.createElement('button'); b.textContent = 'Późny przycisk';"
                   " b.onclick = () => wynik('Kliknięto późny'); document.body.prepend(b); }, 1000); 1")
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [
            {"click": {"text": "Późny przycisk"}, "wait_for": {"text": "Późny przycisk", "timeout_ms": 8000}}]})
        assert not w["isError"] and w["structuredContent"]["steps"][0]["wait_for"]["met"], w
        assert js(st, nr, "document.getElementById('wynik').textContent") == "Kliknięto późny"
    finally:
        k.zamknij()


def test_logowanie_zastepuje_stare_haslo_i_konczy_czekanie_na_odmowie(przegl, wejscie):
    """22.12: poprawne hasło dopisało się do złego, które zostało w polu (same kropki), a po każdej odmowie strony
    agent czekał 20 s na napis z panelu. Wpisanie w pole hasła zastępuje całość, zwykłe pole dostaje dopisek,
    a wait_for kończy się na nowym komunikacie odmowy (stary, sprzed czekania, go nie przerywa)."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dluga.html")
    js(st, nr, "document.body.insertAdjacentHTML('afterbegin', '<p id=k></p><input id=l aria-label=Konto>"
               "<input id=h type=password aria-label=Sekret><button id=z>Wejdź</button>'); 1")
    _, el = migawka(st, nr)
    cel = {"pid": st.pid, "window_id": nr}
    for tekst in ("zle-Haslo-1", "dobre-Haslo-22"):
        w = st.wywolaj("type_text", {**cel, "element_token": el["Sekret"]["element_token"], "text": tekst}, {})
        assert js(st, nr, "document.getElementById('h').value") == tekst, w
    assert "w miejsce starego hasła" in w["structuredContent"]["message"], w
    assert w["structuredContent"]["proof"]["confirmed"] is True and "dobre-Haslo-22" not in json.dumps(w), w
    js(st, nr, "document.getElementById('h').focus(); 1")
    st.wywolaj("type_text", {**cel, "text": "trzecie-333"}, {})                    # bez celu: pole z fokusem
    assert js(st, nr, "document.getElementById('h').value") == "trzecie-333"
    for tekst in ("jan", "@example.com"):
        st.wywolaj("type_text", {**cel, "element_token": el["Konto"]["element_token"], "text": tekst}, {})
    assert js(st, nr, "document.getElementById('l').value") == "jan@example.com"
    k = Mcp(wejscie)
    try:
        def odmowa(tekst):
            js(st, nr, f"setTimeout(() => {{ document.getElementById('k').textContent = {tekst!r}; }}, 700); 1")
        for zdanie in ("Login i/lub hasło są nieprawidłowe.", "Incorrect username or password."):
            js(st, nr, "document.getElementById('k').textContent = ''; 1")
            odmowa(zdanie)
            sc = k.narzedzie("wait_for", {"window_id": nr, "text": "Poczta", "timeout_ms": 15000})["structuredContent"]
            assert sc["met"] is False and sc["waited_ms"] < 8000 and "strona pokazała odmowę" in sc["message"], sc
        odmowa("Incorrect username or password. Poczta")                            # stara odmowa nie przerywa
        w = k.narzedzie("wait_for", {"window_id": nr, "text": "Poczta", "timeout_ms": 8000})
        assert w["structuredContent"]["met"] is True, w
        # odmowa widoczna już, gdy klik się skończył: czekanie w tej samej paczce staje od razu, a nie po limicie
        js(st, nr, """document.getElementById('k').textContent = '';
            document.getElementById('z').onclick = () => document.getElementById('k').textContent = 'Złe hasło'; 1""")
        sc = k.narzedzie("run_steps", {"window_id": nr, "steps": [
            {"click": {"text": "Wejdź"}}, {"wait_for": {"text": "Poczta", "timeout_ms": 15000}}]})["structuredContent"]
        assert sc["failed_step"] == 1 and sc["steps"][1]["wait_for"]["waited_ms"] < 3000, sc
    finally:
        k.zamknij()


def test_dowod_kroku_z_odczytu_pola_i_stanu_a_brak_skutku_nazwany(przegl, wejscie):
    """Krok mówi, co potwierdził odczyt strony: pole, które zmieniło zapis, ma wpis; uparte pole wyboru i martwy przycisk
    są bez skutku. Przycisk bez nazwy i bliźniak mają położenie, a pole odznaczone jest tak opisane."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dowod.html")
    k = Mcp(wejscie)
    try:
        sc = k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": False})["structuredContent"]
        przyciski = [e for e in sc["elements"] if e["role"] == "push button"]
        ikona = next(e for e in przyciski if not e["label"])
        assert ikona["near"].startswith("na prawo od „Bez skutku”"), ikona
        dodaj = [e for e in przyciski if e["label"] == "Dodaj"]
        assert ["Kubek" in e["near"] for e in dodaj] == [True, False] and "Talerz" in dodaj[1]["near"], dodaj
        drzewo = "\n".join(_wtyczka()._drzewo(sc["elements"]))
        assert "check box „Zgoda” (unchecked)" in drzewo and "push button (bez nazwy: na prawo od" in drzewo, drzewo
        kroki = [{"type_text": {"name": "Kod pocztowy", "text": "00950"}},
                 {"set_value": {"name": "Dzień", "role": "date", "value": "2027-01-20"}},
                 {"set_value": {"name": "Dostawa", "value": "p"}},
                 {"click": {"name": "Zgoda", "role": "checkbox"}}, {"click": {"name": "Uparta zgoda", "role": "checkbox"}},
                 {"click": {"name": "Bez skutku"}}, {"click": {"element_index": ikona["element_index"]}}]
        w = k.narzedzie("run_steps", {"window_id": nr, "snapshot_id": sc["snapshot_id"], "steps": kroki})
        r = w["structuredContent"]
        assert not w["isError"], w["content"][0]["text"]
        assert [x["proof"]["confirmed"] for x in r["steps"]] == [True, True, True, True, False, False, True], r
        assert r["unconfirmed"] == [4, 5] and "bez potwierdzonego skutku: 5, 6" in r["message"]
        assert "00-950" in r["steps"][0]["proof"]["text"]
        assert (r["steps"][3]["proof"]["state"], r["steps"][4]["proof"]["state"]) == (True, False)
        assert "bez nazwy (na prawo od „Bez skutku”" in w["content"][0]["text"]
        w = k.narzedzie("run_steps", {"window_id": nr, "stop_on": "unconfirmed", "steps": [
            {"click": {"name": "Bez skutku"}}, {"set_value": {"name": "Dostawa", "value": "Kurier"}}]})
        assert w["isError"] and w["structuredContent"]["executed"] == 1
        assert js(st, nr, "document.getElementById('dostawa').value") == "p"
    finally:
        k.zamknij()


@pytest.mark.parametrize("nazwa, atrybut, oczekiwane", [
    ("Kwota", "", False), ("Amount", "inputmode=numeric", False),
    ("Telefon", "type=tel", True), ("Phone", "autocomplete=tel", True),
])
def test_ten_sam_przedrostek_w_polu_liczby_i_telefonu(przegl, wejscie, nazwa, atrybut, oczekiwane):
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dowod.html")
    js(st, nr, f"""document.body.innerHTML = '<label>{nazwa}<input id=liczba {atrybut}></label>'
        + '<button id=dalej onclick="this.dataset.klik=1">Dalej</button>';
        const p = document.getElementById('liczba');
        p.addEventListener('input', () => {{ if (p.value.length === 9) p.value = '1' + p.value; }}); 1""")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "stop_on": "refusal", "steps": [
            {"type_text": {"name": nazwa, "text": "123456789"}}, {"click": {"name": "Dalej"}}]})
        assert js(st, nr, "document.getElementById('liczba').value") == "1123456789"
        assert w["structuredContent"]["steps"][0]["proof"]["confirmed"] is oczekiwane
        assert w["structuredContent"]["executed"] == (2 if oczekiwane else 1)
        assert js(st, nr, "!!document.getElementById('dalej').dataset.klik") is oczekiwane
    finally:
        k.zamknij()


@pytest.mark.parametrize("etykieta,wpis,wynik,enter,przechodzi", [
    ("Kwota", "250", "1 250", "\n", False), ("Amount", "250", "1\u00a0250", "", False),
    ("Number", "00123", "123", "\r\n", False), ("Adres", "a.b@x.pl", "ab@x.pl", "\n", False),
    ("Amount", "1250", "1 250,00 zł", "\n", True), ("Kod", "00950", "00-950", "\r", True),
    ("Kwota", "250", "250", "\n", True), ("Amount", "250", "250", "\n800", False),
    ("Adres", "abc", None, "\n", False),
])
def test_odczyt_przed_enterem_i_kolejnym_krokiem(przegl, wejscie, etykieta, wpis, wynik, enter, przechodzi):
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dowod.html")
    reakcja = f"p.value = {json.dumps(wynik)}" if wynik is not None else "document.getElementById('inne').focus()"
    js(st, nr, f"""document.body.innerHTML = '<form><label>{etykieta}<input id=p></label><input id=inne>'
        + '<button type=submit>OK</button></form><button id=dalej>Dalej</button>';
        window.wyslane = []; window.klik = 0;
        const p = document.getElementById('p');
        p.oninput = () => {{ {reakcja} }};
        p.form.onsubmit = e => {{ e.preventDefault(); wyslane.push(p.value); }};
        document.getElementById('dalej').onclick = () => window.klik++; 1""")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "stop_on": "refusal", "steps": [
            {"type_text": {"name": etykieta, "text": wpis + enter}}, {"click": {"name": "Dalej"}}]})
        assert js(st, nr, "window.wyslane") == ([wynik] if przechodzi else [])
        assert js(st, nr, "window.klik") == int(przechodzi)
        sc = w["structuredContent"]
        assert sc["executed"] == (2 if przechodzi else 1)
        if enter.strip():
            # Reguła formularza odmawia przed samym wpisem, a nie dopiero przed jego zatwierdzeniem.
            assert w["isError"] and sc["rule"] == "enter_w_srodku" and sc["failed_step"] == 0
            assert js(st, nr, "document.getElementById('p').value") == ""
        else:
            assert sc["steps"][0]["proof"]["confirmed"] is przechodzi
            if not przechodzi and enter:
                assert "wstrzymano Enter" in w["content"][0]["text"]
    finally:
        k.zamknij()


def test_paczka_staje_gdy_strona_zmienila_wpisana_kwote(przegl, wejscie):
    """Pole kwoty zjada kropkę: „1250.00” staje się „125000”. Krok jest niepotwierdzony, choć strona się zmieniła, a „Dalej”
    nie idzie, także przy `stop_on: refusal`. Obcięty wpis i liczba doklejona do cyfr w polu tak samo."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dowod.html")
    js(st, nr, """document.body.insertAdjacentHTML('afterbegin', '<label>Kwota <input id=kwota></label>'
        + '<label>Rata <input id=rata value=1></label><button id=dalej onclick="this.dataset.klik = 1">Dalej</button>');
        const k = document.getElementById('kwota');
        k.addEventListener('input', () => { k.value = k.value.replace(/[^0-9]/g, ''); }); 1""")
    k = Mcp(wejscie)
    try:
        for pole, tekst, jest in (("Kwota", "1250.00", "125000"), ("Skrót", "ABCD", "ABC"), ("Rata", "60", "160")):
            w = k.narzedzie("run_steps", {"window_id": nr, "stop_on": "refusal", "steps": [
                {"type_text": {"name": pole, "text": tekst}}, {"click": {"name": "Dalej"}}]})
            sc = w["structuredContent"]
            assert w["isError"] and (sc["executed"], sc["failed_step"], sc["unconfirmed"]) == (1, 0, [0]), (pole, sc)
            assert f"pole ma „{jest}”" in w["content"][0]["text"], (pole, w["content"][0]["text"])
        assert js(st, nr, "document.getElementById('dalej').dataset.klik || ''") == ""
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [
            {"set_value": {"name": "Rata", "value": "60"}}, {"click": {"name": "Dalej"}}]})
        assert not w["isError"] and js(st, nr, "document.getElementById('dalej').dataset.klik") == "1", w
    finally:
        k.zamknij()


@pytest.mark.parametrize("strona, data, godzina, oba, waznosc, wizyta, dalej", [
    ("terminy.html", "Data", "Godzina", "Data i godzina", "Ważność karty", "Dzień wizyty", "Następny miesiąc"),
    ("dates.html", "Date", "Time", "Date and time", "Card expiry", "Visit day", "Next month")])
def test_pola_daty_i_godziny_po_czesciach_i_w_calosci(przegl, wejscie, strona, data, godzina, oba, waznosc, wizyta, dalej):
    """24.12: dzień zwykłego pola daty odmawiał wpisu („element bez wartości”) i kliknięcia („element przesłonięty” przez
    własne pole), a „ArrowUp” był nieznanym klawiszem. Części pola przyjmują liczby, całe pole wartość w zapisie
    przeglądarki, a zły zapis nie czyści pola i mówi, jaki ma być."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/" + strona)
    k = Mcp(wejscie)

    def czesci(pole):
        """Migawka i numery części pola w kolejności na ekranie (zależy od języka przeglądarki)."""
        el = k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": False})["structuredContent"]
        e = el["elements"]
        i = next(i for i, x in enumerate(e) if x["label"] == pole and x["role"] in ("date", "inputtime", "datetime"))
        return el["snapshot_id"], [x["element_index"] for x in e[i + 1:i + 9]
                                   if x["role"] == "spin button" and x["depth"] > e[i]["depth"]]

    def krok(sid, **kroki):
        w = k.narzedzie("run_steps", {"window_id": nr, "snapshot_id": sid, "steps": [{n: a} for n, a in kroki.items()]})
        return w["structuredContent"]["steps"]

    def zakres(numer, sid):                              # część rozpoznana odmową: podaje swój zakres
        r = krok(sid, set_value={"element_index": numer, "value": "x"})[0]
        assert not r["ok"] and "ustaw całą wartość (" in r["message"], r
        return r["message"]
    try:
        # dzień: wpis, klik i strzałka
        sid, nrs = czesci(data)
        dzien = next(n for n in nrs if "od 1 do 31" in zakres(n, sid))
        r = krok(sid, set_value={"element_index": dzien, "value": "20"})[0]
        assert r["ok"] and r["proof"]["confirmed"] and "2027-01-20" in r["proof"]["text"], r
        r = krok(sid, click={"element_index": dzien}, press_key={"key": "ArrowUp"})
        assert all(x["ok"] for x in r) and js(st, nr, "data.value") == "2027-01-21", r
        assert krok(sid, type_text={"element_index": dzien, "text": "7"})[0]["ok"] and js(st, nr, "data.value") == "2027-01-07"
        # minuta, a potem cała godzina przez jej część
        sid, nrs = czesci(godzina)
        minuta = next(n for n in nrs if "od 0 do 59" in zakres(n, sid))
        assert krok(sid, set_value={"element_index": minuta, "value": "45"})[0]["proof"]["confirmed"]
        assert js(st, nr, "godzina.value") == "10:45"
        assert krok(sid, set_value={"element_index": minuta, "value": "14:15"})[0]["proof"]["confirmed"]
        assert js(st, nr, "godzina.value") == "14:15"
        # puste pole daty z godziną: po części jest niepełne, w całości gotowe, a zły zapis go nie czyści
        sid, nrs = czesci(oba)
        rok = next(n for n in nrs if "do 275760" in zakres(n, sid))
        r = krok(sid, set_value={"element_index": rok, "value": "2027"})[0]
        assert r["ok"] and r["proof"]["confirmed"] and "niepełne" in r["proof"]["text"] and js(st, nr, "oba.value") == "", r
        for wpis in ("2027-02-03T12:30", "2027-02-04 08:15"):
            r = krok(sid, type_text={"name": oba, "text": wpis})[0]
            assert r["ok"] and r["proof"]["confirmed"] and js(st, nr, "oba.value") == wpis.replace(" ", "T"), r
        r = krok(sid, set_value={"name": oba, "value": "03.02.2027 12:30"})[0]
        assert not r["ok"] and "RRRR-MM-DDTGG:MM" in r["message"] and js(st, nr, "oba.value") == "2027-02-04T08:15", r
        # część pola ważności karty jest tak samo wrażliwa jak całe pole
        e = k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": False})["structuredContent"]
        po = next(i for i, x in enumerate(e["elements"]) if x["label"] == waznosc)
        miesiac = next(x["element_index"] for x in e["elements"][po + 1:] if x["role"] == "spin button")
        r = krok(e["snapshot_id"], set_value={"element_index": miesiac, "value": "7"})[0]
        assert not r["ok"] and r["code"] == "wymaga_czlowieka" and js(st, nr, "waznosc.value") == "", r
        # własny kalendarz strony: otwarcie, następny miesiąc, dzień
        r = k.narzedzie("run_steps", {"window_id": nr, "steps": [
            {"click": {"name": wizyta, "role": "entry"}}, {"click": {"name": dalej, "role": "push button"}},
            {"click": {"name": "15", "role": "push button"}}]})
        assert not r["isError"] and js(st, nr, "wizyta.value") == "2027-02-15", r["structuredContent"]
    finally:
        k.zamknij()


def test_spacja_jako_znak_i_skrot_z_nieznanym_klawiszem(przegl):
    """Klawisz „ ” to spacja, a skrót z nieznanym klawiszem nie zostawia strony z wciśniętym modyfikatorem."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dluga.html")
    js(st, nr, """document.body.insertAdjacentHTML('afterbegin', '<input type=checkbox aria-label=Zgoda>');
        window.__k = []; for (const t of ['keydown', 'keyup']) document.addEventListener(t, e => __k.push(t + ' ' + e.key), true); 1""")
    _, el = migawka(st, nr)
    cel = {"pid": st.pid, "window_id": nr}
    st.wywolaj("click", {**cel, "element_token": el["Zgoda"]["element_token"]}, {})
    w = st.wywolaj("press_key", {**cel, "key": " "}, {})
    assert not w["isError"] and js(st, nr, "document.querySelector('[aria-label=Zgoda]').checked") is False, w
    js(st, nr, "__k.length = 0")
    w = st.wywolaj("hotkey", {**cel, "keys": ["ctrl", "shift", "nie_ma_takiego"]}, {})
    assert w["structuredContent"]["code"] == "klawisz" and js(st, nr, "__k.join()") == "", w
    st.wywolaj("hotkey", {**cel, "keys": ["ctrl", "b"]}, {})
    assert js(st, nr, "__k.join()") == "keydown Control,keydown b,keyup b,keyup Control"


def test_navigate_adres_zablokowany_przez_zasady_a_dozwolony_z_paragonem(przegl, wejscie):
    """navigate oceniają te same zasady co adres wpisany w pasek: file:, javascript:, chrome: i klucz w adresie
    nie przechodzą (sterownik ich nie dostaje), także jako krok paczki, która wtedy staje. Adres http(s): przejście
    z paragonem `adres: …` i wpisem w dzienniku z samą nazwą serwera."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/sklep.html")
    przyciski = js(st, nr, "document.querySelectorAll('button').length")
    k = Mcp(wejscie)
    try:
        for url, zasada in (("file:///etc/passwd", "adres"), ("javascript:alert(1)", "adres"),
                            ("chrome://settings", "adres"),
                            ("https://sklep.jarvo.test/?k=sk-proj-ABCDEFGHIJKLMNOPQRSTUVWX1234567890", "sekret")):
            w = k.narzedzie("navigate", {"window_id": nr, "url": url})
            sc = w["structuredContent"]
            assert w["isError"] and (sc["decision"], sc["rule"]) == ("odmowa", zasada), (url, sc)
        assert st.okno(nr).url == "https://sklep.jarvo.test/sklep.html"
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"navigate": {"url": "file:///etc/passwd"}},
                                                                 {"click": {"text": "Pokaż baner"}}]})
        sc = w["structuredContent"]
        assert (sc["failed_step"], sc["executed"], sc["rule"]) == (0, 1, "adres"), sc
        assert js(st, nr, "document.querySelectorAll('button').length") == przyciski
        w = k.narzedzie("navigate", {"window_id": nr, "url": "https://sklep.jarvo.test/formularz.html"})
        sc = w["structuredContent"]
        assert not w["isError"] and sc["effect"] == "confirmed" and "adres: sklep.jarvo.test/formularz.html" in sc[
            "message"] and sc["title"] == "Zamówienie testowe Jarvo", sc
        w = k.narzedzie("navigate", {"window_id": nr, "url": "https://sklep.jarvo.test/formularz.html"})
        assert w["structuredContent"]["effect"] == "confirmed" and "wczytana od nowa" in w["structuredContent"][
            "message"], w                                  # ten sam adres jeszcze raz: przejście, nie `suspected_noop`
    finally:
        k.zamknij()
    wpisy = [x for x in wejscie.dziennik.ostatnie if x["narzedzie"] == "navigate"]
    assert [x["decyzja"] for x in wpisy] == ["odmowa"] * 5 + ["tak"] * 2 and wpisy[-1]["cel"] == "sklep.jarvo.test"
    assert "sk-proj" not in json.dumps(wpisy)


def _wtyczka():
    import importlib.util
    spec = importlib.util.spec_from_file_location("jarvo_test_wtyczka_cdp", REPO / "komputer" / "plugin" /
                                                  "__init__.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


def test_wtyczka_jarva_idz_patrz_kroki_przez_bramke(przegl, monkeypatch):
    """Droga Jarva do stron: narzędzie `komputer` (wtyczka) przez bramkę floty i kanał `cua` do wejścia
    z zasadami: idz, patrz (okno zgody na górze), kroki z celem napisem i obserwacją (nowy tekst z `*`), czekaj;
    krok płatności kończy paczkę z radą `oddaj`. Cztery wywołania od adresu do odczytu."""
    from jarvo import komputer as jk
    from jarvo import sciezki
    st, _, _ = przegl
    root = Path(tempfile.mkdtemp(prefix="jkw"))          # krótka ścieżka: gniazdo unix ma limit ok. 100 bajtów
    kanal.katalog_stanu(root).mkdir(parents=True)
    (kanal.katalog_stanu(root) / "usluga.json").write_text(json.dumps({"pid": os.getpid()}), encoding="utf-8")
    wej = wejscie_natywne.WejscieNatywne(root / "dane", "token-wlasciciela-testowy")
    wej.sterownik = st
    serwer = kanal.Serwer(kanal.adres(root, "cua"), wej.obsluz_cua, "cua").start()
    u = sciezki.Uklad(root=root, program=root / "program", dane=root / "dane", stan=root / "stan",
                      logi=root / "logi", cache=root / "cache", build=root / "build")
    u.bin_floty.mkdir(parents=True)
    monkeypatch.setenv("HERMES_CUA_DRIVER_CMD", str(jk.nakladka_bramki(u, REPO, Path(sys.executable))))
    monkeypatch.setenv("JARVO_ROOT", str(root))
    monkeypatch.delenv("JARVO_KOMPUTER_GNIAZDO", raising=False)
    monkeypatch.setenv("JARVO_KOMPUTER_GRUPA", "grupa-testowa-wtyczki-0123456789")
    wt = _wtyczka()
    try:
        odp = wt.obsluz({"akcja": "idz", "adres": "https://sklep.jarvo.test/dluga.html?z=wtyczka"}, session_id="s1")
        assert odp.startswith("ok: okno") and "Długa strona Jarvo" in odp and \
            "adres: sklep.jarvo.test/dluga.html?z=wtyczka" in odp, odp
        # idz oddaje od razu ten sam widok z numerami co patrz
        widok, patrz = odp.split("widok strony (jak z patrz):\n")[1], wt.obsluz({"akcja": "patrz"}, session_id="s1")
        assert "push button „Przycisk na górze”" in widok and widok.split("\n")[1:] == patrz.split("\n")[2:], odp
        js(st, st.aktywne_okno(), "document.getElementById('zgoda').style.display = 'block'")
        odp = wt.obsluz({"akcja": "patrz"}, session_id="s1")
        assert "[1] dialog „Zgoda na ciasteczka”" in odp and "„Przycisk na górze”" not in odp, odp
        odp = wt.obsluz({"akcja": "kroki", "obserwuj": True, "kroki": [
            {"click": {"text": "Odrzucam"}}, {"click": {"text": "Przycisk na górze"}},
            {"wait_for": {"text": "Kliknięto górę"}}]}, session_id="s1")
        assert "run_steps: 3/3 kroków wykonanych" in odp and "obserwacja po krokach:" in odp, odp
        nowe = [linia for linia in odp.splitlines() if linia.lstrip().startswith("*[")]
        assert len(nowe) == 1 and "paragraph „Kliknięto górę”" in nowe[0], odp      # tylko to, czego nie było
        assert "dialog „Zgoda na ciasteczka”" not in odp.split("obserwacja po krokach:")[1]
        odp = wt.obsluz({"akcja": "czekaj", "tekst": "Kliknięto górę", "sekundy": 2}, session_id="s1")
        assert odp.startswith("ok: wait_for"), odp
        odp = wt.obsluz({"akcja": "kroki", "kroki": [{"click": {"text": "Zapłać 129 zł"}},
                                                     {"click": {"text": "Nic nie robi"}}]}, session_id="s1")
        assert "BŁĄD wymaga_czlowieka" in odp and "akcja=oddaj" in odp and "niewykonane: 1" in odp, odp
        odp = wt.obsluz({"akcja": "idz", "adres": "file:///etc/passwd"}, session_id="s1")
        assert odp.startswith("BŁĄD zablokowane") and "Dalej:" in odp, odp
    finally:
        wt._zamknij_wszystkie()
        serwer.zamknij()
        shutil.rmtree(root, ignore_errors=True)


def test_dwie_rozmowy_kazda_we_wlasnym_oknie_przegladarki(przegl, wejscie):
    """27.11: rozmowy panelu C1 (edytor) i W1 (oferta) w jednym procesie bramy Hermesa (ten sam klucz grupy, bez
    karty) działały na jednej karcie przeglądarki, a `hotkey ctrl+z` w C1 dał paragon ze strony W1. Teraz każda
    rozmowa ma własne okno przeglądarki: przejście, zrzut, klik w punkt, pisanie i ctrl+z bez window_id idą do jej
    okna, ctrl+l to odmowa zasad, pasek adresu i adres zmieniają tylko jej kartę, list_windows pokazuje tylko jej
    okno, a window_id okna drugiej rozmowy to odmowa `cudze_okno`. Podgląd HQ pokazuje kartę ostatniego działania;
    koniec rozmowy zwalnia jej kartę."""
    st, _, _ = przegl
    grupa = "p1-" + "c" * 32
    c1 = Mcp(wejscie, {"grupa": grupa, "rozmowa": "c1" + "a" * 14})
    w1 = Mcp(wejscie, {"grupa": grupa, "rozmowa": "w1" + "b" * 14})
    try:
        okna = {}
        for k, r in ((c1, "c1"), (w1, "w1")):
            w = k.narzedzie("navigate", {"url": f"https://sklep.jarvo.test/formularz.html?r={r}"})
            assert not w.get("isError"), w
            okna[r] = w["structuredContent"]["window_id"]
        assert okna["c1"] != okna["w1"]
        assert c1.sesja.klucz_ekranu != w1.sesja.klucz_ekranu
        for k, r in ((c1, "c1"), (w1, "w1")):
            lw = k.narzedzie("list_windows", {})["structuredContent"]["windows"]
            assert [o["window_id"] for o in lw] == [okna[r]], lw
            sc = k.narzedzie("get_window_state", {"pid": st.pid, "include_screenshot": True})["structuredContent"]
            assert sc["window_id"] == okna[r] and f"r={r}" in sc["url"] and sc.get("screenshot_width"), sc
            pole = next(e for e in sc["elements"] if e["label"] == "Imię i nazwisko" and e["role"] == "entry")
            assert not k.narzedzie("click", {"pid": st.pid, "element_token": pole["element_token"]}).get("isError")
            w = k.narzedzie("type_text", {"pid": st.pid, "text": "Jan Kowalski" if r == "c1" else "Anna Nowak"})
            assert not w.get("isError"), w
        wartosc = "document.querySelector('[name=imie]').value"
        assert (js(st, okna["c1"], wartosc), js(st, okna["w1"], wartosc)) == ("Jan Kowalski", "Anna Nowak")

        w = c1.narzedzie("hotkey", {"pid": st.pid, "keys": ["ctrl", "z"]})          # bez window_id
        assert not w.get("isError") and "r=w1" not in json.dumps(w, ensure_ascii=False), w
        assert js(st, okna["c1"], wartosc) != "Jan Kowalski"                       # cofnięte w C1
        assert js(st, okna["w1"], wartosc) == "Anna Nowak"                         # W1 nietknięte
        assert st.podglad(czekaj=2)["aktywne"] == okna["c1"]                      # HQ: karta ostatniego działania

        w = c1.narzedzie("hotkey", {"pid": st.pid, "keys": ["ctrl", "l"]})
        assert w["structuredContent"]["rule"] == "skrot_przegladarki", w
        sc = c1.narzedzie("get_window_state", {"pid": st.pid, "include_screenshot": False})["structuredContent"]
        pasek = next(e for e in sc["elements"] if e["element_index"] == 0)
        assert not c1.narzedzie("click", {"pid": st.pid, "element_token": pasek["element_token"]}).get("isError")
        w = c1.narzedzie("type_text", {"pid": st.pid, "text": "https://sklep.jarvo.test/dluga.html?r=c1\n"})
        assert not w.get("isError"), w
        for _ in range(40):
            if "dluga.html" in st.okno(okna["c1"]).url:
                break
            time.sleep(0.25)
        assert "dluga.html?r=c1" in st.okno(okna["c1"]).url
        assert "formularz.html?r=w1" in st.okno(okna["w1"]).url and js(st, okna["w1"], wartosc) == "Anna Nowak"

        przed = js(st, okna["w1"], "document.title")
        w = w1.narzedzie("click", {"pid": st.pid, "x": 40, "y": 40})               # klik w punkt: okno W1
        assert w["structuredContent"].get("rule") != "cudze_okno", w
        assert "dluga.html?r=c1" in st.okno(okna["c1"]).url and js(st, okna["w1"], "document.title") == przed
        for nazwa, args in (("get_window_state", {}), ("hotkey", {"keys": ["ctrl", "z"]}),
                            ("navigate", {"url": "https://www.olx.pl/"}), ("click", {"x": 40, "y": 40})):
            w = c1.narzedzie(nazwa, {"pid": st.pid, "window_id": okna["w1"], **args})
            sc = w["structuredContent"]
            assert w["isError"] and sc["rule"] == "cudze_okno" and sc["next_step"] == "fresh_state", (nazwa, sc)
        assert "formularz.html?r=w1" in st.okno(okna["w1"]).url and js(st, okna["w1"], wartosc) == "Anna Nowak"
    finally:
        c1.zamknij()
        w1.zamknij()
    def wolne() -> bool:                                          # wolna albo zamknięta (najstarsze wolne karty)
        return all(st.okno(okna[r]) is None or st.okno(okna[r]).wlasciciel is None for r in ("c1", "w1"))
    for _ in range(100):
        if wolne():
            break
        time.sleep(0.05)
    assert wolne() and not wejscie.sesje


def test_klik_reka_i_odcisk_przegladarki_w_tle_jak_u_czlowieka(przegl):
    """Antybot (Turnstile, DataDome, CreepJS): klik dojeżdża kursorem i trzyma przycisk zamiast skoku i wciśnięcia
    po 3 ms; w tle worker nie zdradza HeadlessChrome, marki jak w tej wersji Chrome, ekran większy od okna z paskiem
    zadań i mysz z najeżdżaniem."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/dluga.html")
    js(st, nr, "window.__z = []; for (const t of ['mousemove', 'mousedown', 'mouseup']) document.addEventListener(t, "
               "e => __z.push([t, e.clientX, e.clientY, e.timeStamp]), true); 1")
    _, el = migawka(st, nr)
    w = st.wywolaj("click", {"pid": st.pid, "window_id": nr, "element_token": el["Przycisk na górze"]["element_token"]}, {})
    assert w["structuredContent"]["effect"] == "confirmed", w
    z = js(st, nr, "__z")
    ruchy = [e for e in z if e[0] == "mousemove"]
    wcisniecie, puszczenie = next(e for e in z if e[0] == "mousedown"), next(e for e in z if e[0] == "mouseup")
    assert len(ruchy) >= 6 and len({(e[1], e[2]) for e in ruchy}) >= 5, z
    assert wcisniecie[3] - ruchy[-1][3] >= 30 and puszczenie[3] - wcisniecie[3] >= 40, z
    odcisk = js(st, nr, "(async () => [navigator.userAgentData.brands, "
                        "matchMedia('(any-pointer: fine) and (hover: hover)').matches, "
                        "screen.width >= outerWidth && screen.availHeight < screen.height, await new Promise(r => {"
                        "const k = new Worker(URL.createObjectURL(new Blob(['postMessage(navigator.userAgent)']))); "
                        "k.onmessage = e => r(e.data)}), (await navigator.userAgentData.getHighEntropyValues("
                        "['fullVersionList'])).fullVersionList])()", czekaj=True)
    wersja = st.b.wyslij("Browser.getVersion")["product"].split("/")[1]
    assert (odcisk[0], odcisk[4]) == sterownik_cdp.marki_chromium(wersja, MARKA) and "Headless" not in odcisk[3], odcisk
    if "headless-shell" not in PROGRAM:                       # stary tryb bez okna nie zna --screen-info i blink-settings
        assert odcisk[1] and odcisk[2], odcisk
    nr = otworz(st, "https://sklep.jarvo.test/formularz.html")                  # ramka płatności z innej witryny
    for _ in range(40):
        if st.okno(nr).ramki:
            break
        time.sleep(0.1)
    ramka = next(iter(st.okno(nr).ramki.values()))
    w = st.b.wyslij("Runtime.evaluate", {"expression": "navigator.userAgentData.getHighEntropyValues(['fullVersionList'])"
                                         ".then(h => h.fullVersionList)", "awaitPromise": True, "returnByValue": True},
                    ramka, czas=30)
    assert w["result"]["value"] == odcisk[4], w                 # Turnstile w ramce mówi to samo co karta


# ---------------------------------------------------------------------- płatność jednym przejściem (8.12, Higgsfield)

def test_paragon_przejscia_w_skrypcie_czeka_na_nowa_tresc(przegl, monkeypatch):
    """8.12 klik „Account menu” na higgsfield.ai zmienił adres od razu (history.pushState), a treść przyszła z sieci
    później: paragon pokazał nowy adres ze starą stroną 404 i agent krążył navigate → klik → navigate. Paragon
    czeka na żądania zaczęte przez działanie, więc ma już nową treść."""
    st, _, _ = przegl
    zwykly = st._plik_testowy

    def wolny(url):
        if url.endswith("/dane.json"):
            time.sleep(1.5)                          # odpowiedź serwera aplikacji po chwili
        return zwykly(url)
    monkeypatch.setattr(st, "_plik_testowy", wolny)
    nr = otworz(st, "https://sklep.jarvo.test/spa.html")
    _, el = migawka(st, nr)
    w = st.wywolaj("click", {"pid": st.pid, "window_id": nr, "element_token": el["Menu konta"]["element_token"]}, {})
    tekst = w["structuredContent"]["message"]
    assert "adres: sklep.jarvo.test/profil" in tekst and "Profil Jarvo Agent" in tekst, tekst
    assert "zniknęło: heading „Nie ma takiej strony”" in tekst, tekst


def test_haslo_nowego_konta_z_sejfu_bez_wlasciciela(przegl, wejscie, monkeypatch, tmp_path):
    """11.12 u kolegi Jarvo stanął na rejestracji ElevenLabs („ustaw hasło w formularzu”), bo nie miał skąd wziąć
    hasła. fill_password: nowe konto dostaje losowe hasło zapisane w sejfie przed wpisaniem, w oba pola (hasło
    i powtórzenie), bez hasła w wyniku i dzienniku; kolejne logowanie bierze to samo hasło z sejfu."""
    st, _, _ = przegl
    monkeypatch.setattr(st, "sejf_hasel", tmp_path / "hasla")
    nr = otworz(st, "https://sklep.jarvo.test/rejestracja.html")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [
            {"fill_password": {"login": "student@uczelnia.pl"}}, {"click": {"text": "Sign up"}}]})
        calosc = json.dumps(w, ensure_ascii=False)
        assert not w["isError"], calosc
        wpis = json.loads((tmp_path / "hasla" / "sklep.jarvo.test.json").read_text(encoding="utf-8"))
        haslo = wpis["haslo"]
        assert len(haslo) == 20 and wpis["login"] == "student@uczelnia.pl"
        assert any(c.isdigit() for c in haslo) and any(c.isupper() for c in haslo) and any(c.islower() for c in haslo)
        assert "nowe, wygenerowane" in calosc and "w 2 pola hasła" in calosc and haslo not in calosc
        assert haslo not in json.dumps(list(wejscie.dziennik.ostatnie), ensure_ascii=False)
        assert js(st, nr, "document.forms[0].haslo.value") == haslo == js(st, nr, "document.forms[0].powtorz.value")
        assert js(st, nr, "document.getElementById('wynik').textContent") == "Konto założone"
        js(st, nr, "document.forms[0].haslo.value = 'stare'")
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_password": {}}]})
        assert "z sejfu" in json.dumps(w, ensure_ascii=False) and js(st, nr, "document.forms[0].haslo.value") == haslo
        assert w["structuredContent"]["steps"][0]["effect"] == "confirmed"
    finally:
        k.zamknij()


def test_fill_password_wielokrokowa_i_logowanie_po_rejestracji(przegl, wejscie, monkeypatch, tmp_path):
    """Rejestracja wielokrokowa (najpierw e-mail, hasło dopiero na kroku 2) i ponowne logowanie tym samym hasłem
    z sejfu; hasło nigdy nie pojawia się w wyniku, obserwacji, dzienniku ani metadanych podglądu."""
    st, _, _ = przegl
    sejf = tmp_path / "hasla"
    monkeypatch.setattr(st, "sejf_hasel", sejf)
    nr = otworz(st, "https://sklep.jarvo.test/rejestracja_kroki.html")
    k = Mcp(wejscie)
    try:
        # Krok 1: pole hasła jest ukryte (display:none) -> brak pola hasła, sejf pusty
        w0 = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_password": {"login": "jan@firma.pl"}}]})
        assert w0["isError"] and w0["structuredContent"]["code"] == "pola_hasla", w0
        assert not (sejf / "sklep.jarvo.test.json").exists()

        # Przejście do kroku 2 i rejestracja z obserwacją po krokach
        w = k.narzedzie("run_steps", {"window_id": nr, "observe": {"max_elements": 100}, "steps": [
            {"type_text": {"name": "E-mail", "text": "jan@firma.pl"}},
            {"click": {"text": "Dalej"}},
            {"wait_for": {"text": "Nowe hasło", "timeout_ms": 5000}},
            {"fill_password": {"login": "jan@firma.pl"}},
            {"click": {"text": "Utwórz konto"}},
        ]})
        calosc = json.dumps(w, ensure_ascii=False)
        assert not w["isError"], calosc
        plik = sejf / "sklep.jarvo.test.json"
        wpis = json.loads(plik.read_text(encoding="utf-8"))
        haslo = wpis["haslo"]
        if os.name != "nt":
            assert (plik.stat().st_mode & 0o777) == 0o600
            assert (sejf.stat().st_mode & 0o777) == 0o700
        assert js(st, nr, "document.getElementById('wynik').textContent") == "Konto wielokrokowe założone"
        assert haslo not in calosc
        assert haslo not in json.dumps(list(wejscie.dziennik.ostatnie), ensure_ascii=False)
        mig = k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": False})
        assert haslo not in json.dumps(mig, ensure_ascii=False)
        klatka = st.podglad(czekaj=0.2)
        if klatka:
            assert haslo not in json.dumps({kk: vv for kk, vv in klatka.items() if kk != "dane"}, ensure_ascii=False)

        # Logowanie na tej samej domenie (pole z autofocus): bierze to samo hasło z sejfu i daje effect=confirmed
        nr_log = otworz(st, "https://sklep.jarvo.test/logowanie.html")
        w_log = k.narzedzie("run_steps", {"window_id": nr_log, "steps": [
            {"fill_password": {}},
            {"click": {"text": "Sign in"}},
        ]})
        calosc_log = json.dumps(w_log, ensure_ascii=False)
        assert not w_log["isError"], calosc_log
        assert "z sejfu" in calosc_log and haslo not in calosc_log
        assert w_log["structuredContent"]["steps"][0]["effect"] == "confirmed"
        assert js(st, nr_log, "document.forms[0].haslo.value") == haslo
        assert js(st, nr_log, "document.getElementById('wynik').textContent") == f"Zalogowano ({len(haslo)})"
    finally:
        k.zamknij()


def test_fill_password_w_ramce_z_innej_domeny(przegl, wejscie, monkeypatch, tmp_path):
    """Pole hasła w ramce OOPIF z innej domeny (jak widget auth): hasło zapisane pod domeną strony głównej
    i wpisane w pole wewnątrz ramki, bez wycieku w wyniku ani dzienniku."""
    st, _, _ = przegl
    sejf = tmp_path / "hasla"
    monkeypatch.setattr(st, "sejf_hasel", sejf)
    nr = otworz(st, "https://sklep.jarvo.test/haslo_w_ramce.html")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [
            {"wait_for": {"text": "Hasło w ramce", "timeout_ms": 8000}},
            {"fill_password": {"login": "ramka@uczelnia.pl"}},
            {"click": {"text": "Zatwierdź w ramce"}},
            {"wait_for": {"text": "Ramka przyjęła hasło", "timeout_ms": 5000}},
        ]})
        calosc = json.dumps(w, ensure_ascii=False)
        assert not w["isError"], calosc
        assert (sejf / "sklep.jarvo.test.json").is_file()
        assert not (sejf / "jarvo-platnosci.test.json").exists()
        haslo = json.loads((sejf / "sklep.jarvo.test.json").read_text(encoding="utf-8"))["haslo"]
        assert haslo not in calosc and haslo not in json.dumps(list(wejscie.dziennik.ostatnie), ensure_ascii=False)
        assert f"({len(haslo)} znaków)" in js(st, nr, "document.getElementById('wynik').textContent")
    finally:
        k.zamknij()


def test_fill_password_ukryte_i_zasloniete_pole(przegl, wejscie, monkeypatch, tmp_path):
    """Pole hasła zasłonięte banerem daje element_przesloniety bez zapisu do sejfu; po zamknięciu banera
    fill_password wpisuje wyłącznie w widoczne pole, pomijając ukryte (display:none i 0x0 opacity:0)."""
    st, _, _ = przegl
    sejf = tmp_path / "hasla"
    monkeypatch.setattr(st, "sejf_hasel", sejf)
    nr = otworz(st, "https://sklep.jarvo.test/haslo_ukryte_zasloniete.html")
    k = Mcp(wejscie)
    try:
        w_przed = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_password": {}}]})
        assert w_przed["isError"] and w_przed["structuredContent"]["code"] == "element_przesloniety", w_przed
        assert not (sejf / "sklep.jarvo.test.json").exists()

        w_po = k.narzedzie("run_steps", {"window_id": nr, "steps": [
            {"click": {"text": "Zamknij baner"}},
            {"fill_password": {"login": "baner@firma.pl"}},
            {"click": {"text": "Zaloguj"}},
        ]})
        calosc = json.dumps(w_po, ensure_ascii=False)
        assert not w_po["isError"], calosc
        assert "w 1 pole hasła" in calosc
        haslo = json.loads((sejf / "sklep.jarvo.test.json").read_text(encoding="utf-8"))["haslo"]
        assert haslo not in calosc
        assert js(st, nr, "document.forms[0].widoczne.value") == haslo
        assert js(st, nr, "document.forms[0].ukryte_css.value") == ""
        assert js(st, nr, "document.forms[0].ukryte_zero.value") == ""
        assert js(st, nr, "document.getElementById('wynik').textContent") == "Wpisano tylko widoczne"
    finally:
        k.zamknij()


def test_fill_password_zmiana_hasla_odmawia_ze_starym_obok_nowego(przegl, wejscie, monkeypatch, tmp_path):
    """Formularz zmiany hasła (obecne hasło obok nowego i powtórzenia): fill_password odmawia kodem zmiana_hasla,
    nie wpisuje nic i nie rusza sejfu."""
    st, _, _ = przegl
    sejf = tmp_path / "hasla"
    sejf.mkdir(parents=True)
    istniejacy = {"haslo": "StareHaslo123!xyz987", "login": "jan@firma.pl", "domena": "sklep.jarvo.test"}
    (sejf / "sklep.jarvo.test.json").write_text(json.dumps(istniejacy), encoding="utf-8")
    monkeypatch.setattr(st, "sejf_hasel", sejf)
    nr = otworz(st, "https://sklep.jarvo.test/zmiana_hasla.html")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_password": {}}]})
        assert w["isError"] and w["structuredContent"]["code"] == "zmiana_hasla", w
        assert js(st, nr, "document.forms[0].stare.value") == ""
        assert js(st, nr, "document.forms[0].nowe.value") == ""
        assert js(st, nr, "document.forms[0].powtorz.value") == ""
        assert json.loads((sejf / "sklep.jarvo.test.json").read_text(encoding="utf-8")) == istniejacy
    finally:
        k.zamknij()


def test_fill_password_subdomeny_w_obie_strony(przegl, wejscie, monkeypatch, tmp_path):
    """Subdomeny jednej witryny (accounts.jarvo.test, jarvo.test, app.jarvo.test) dzielą to samo hasło z sejfu
    niezależnie od tego, czy rejestracja była na subdomenie, czy na domenie głównej."""
    st, _, _ = przegl
    k = Mcp(wejscie)
    try:
        # Kierunek 1: rejestracja na accounts.jarvo.test -> logowanie na jarvo.test i app.jarvo.test
        sejf1 = tmp_path / "hasla1"
        monkeypatch.setattr(st, "sejf_hasel", sejf1)
        nr_reg = otworz(st, "https://accounts.jarvo.test/rejestracja.html")
        w1 = k.narzedzie("run_steps", {"window_id": nr_reg, "steps": [
            {"fill_password": {"login": "sub@firma.pl"}}, {"click": {"text": "Sign up"}}]})
        assert not w1["isError"], w1
        h1 = json.loads((sejf1 / "accounts.jarvo.test.json").read_text(encoding="utf-8"))["haslo"]

        nr_apex = otworz(st, "https://jarvo.test/logowanie.html")
        bez = k.narzedzie("run_steps", {"window_id": nr_apex, "steps": [{"fill_password": {}}]})
        assert bez["isError"] and js(st, nr_apex, "document.forms[0].haslo.value") == ""
        w2 = k.narzedzie("run_steps", {"window_id": nr_apex, "steps": [{"fill_password": {"login": "sub@firma.pl"}}]})
        assert not w2["isError"] and "z sejfu" in json.dumps(w2, ensure_ascii=False), w2
        assert js(st, nr_apex, "document.forms[0].haslo.value") == h1

        nr_app = otworz(st, "https://app.jarvo.test/logowanie.html")
        w3 = k.narzedzie("run_steps", {"window_id": nr_app, "steps": [{"fill_password": {"login": "sub@firma.pl"}}]})
        assert not w3["isError"] and "z sejfu" in json.dumps(w3, ensure_ascii=False), w3
        assert js(st, nr_app, "document.forms[0].haslo.value") == h1

        # Kierunek 2: rejestracja na jarvo.test -> logowanie na accounts.jarvo.test
        sejf2 = tmp_path / "hasla2"
        monkeypatch.setattr(st, "sejf_hasel", sejf2)
        nr_reg2 = otworz(st, "https://jarvo.test/rejestracja.html")
        w4 = k.narzedzie("run_steps", {"window_id": nr_reg2, "steps": [{"fill_password": {"login": "a@b.pl"}}]})
        assert not w4["isError"], w4
        h2 = json.loads((sejf2 / "jarvo.test.json").read_text(encoding="utf-8"))["haslo"]

        nr_sub = otworz(st, "https://accounts.jarvo.test/logowanie.html")
        w5 = k.narzedzie("run_steps", {"window_id": nr_sub, "steps": [{"fill_password": {"login": "a@b.pl"}}]})
        assert not w5["isError"] and "z sejfu" in json.dumps(w5, ensure_ascii=False), w5
        assert js(st, nr_sub, "document.forms[0].haslo.value") == h2
    finally:
        k.zamknij()


def test_fill_password_wymagania_dlugosci_i_znakow(przegl, wejscie, monkeypatch, tmp_path):
    """Strona z maxlength=16 dostaje 16-znakowe hasło (bez cichego obcięcia względem sejfu), a strona z pattern
    tylko alfanumerycznym dostaje hasło bez znaków specjalnych pasujące do wzorca."""
    st, _, _ = przegl
    k = Mcp(wejscie)
    try:
        sejf1 = tmp_path / "wym1"
        monkeypatch.setattr(st, "sejf_hasel", sejf1)
        nr1 = otworz(st, "https://sklep.jarvo.test/haslo_wymagania.html")
        w1 = k.narzedzie("run_steps", {"window_id": nr1, "steps": [
            {"fill_password": {"login": "wym@firma.pl"}}, {"click": {"text": "Zarejestruj"}}]})
        assert not w1["isError"], w1
        h1 = json.loads((sejf1 / "sklep.jarvo.test.json").read_text(encoding="utf-8"))["haslo"]
        assert len(h1) == 16 and js(st, nr1, "document.forms[0].haslo.value") == h1
        assert js(st, nr1, "document.getElementById('wynik').textContent") == "Wymagania spełnione (16)"

        sejf2 = tmp_path / "wym2"
        monkeypatch.setattr(st, "sejf_hasel", sejf2)
        nr2 = otworz(st, "https://sklep.jarvo.test/haslo_wymagania_alnum.html")
        w2 = k.narzedzie("run_steps", {"window_id": nr2, "steps": [
            {"fill_password": {"login": "alnum@firma.pl"}}, {"click": {"text": "Utwórz"}}]})
        assert not w2["isError"], w2
        h2 = json.loads((sejf2 / "sklep.jarvo.test.json").read_text(encoding="utf-8"))["haslo"]
        assert len(h2) == 14 and h2.isalnum() and js(st, nr2, "document.forms[0].haslo.value") == h2
        assert js(st, nr2, "document.getElementById('wynik').textContent") == "Alfanumeryczne ok (14)"
    finally:
        k.zamknij()


def test_fill_password_rozne_konta_i_brak_loginu(przegl, monkeypatch, tmp_path):
    st, _, _ = przegl
    monkeypatch.setattr(st, "sejf_hasel", tmp_path / "hasla")
    a, _, _ = st._haslo_z_sejfu("firma.test", "a@firma.test")
    b, nowe, _ = st._haslo_z_sejfu("firma.test", "b@firma.test")
    c, nowe_c, _ = st._haslo_z_sejfu("login.firma.test", "c@firma.test")
    assert nowe and nowe_c and len({a, b, c}) == 3
    for domena in ("firma.test", "login.firma.test", "app.firma.test"):
        for login, haslo in (("a", a), ("b", b), ("c", c)):
            assert st._haslo_z_sejfu(domena, login + "@firma.test")[:2] == (haslo, False)
        with pytest.raises(sterownik_cdp.BladSterownika, match="niejednoznaczne"):
            st._haslo_z_sejfu(domena, "")
    with pytest.raises(sterownik_cdp.BladSterownika, match="pełny login"):
        st._haslo_z_sejfu("firma.test", "a" * 201)
    anonim, _, _ = st._haslo_z_sejfu("inna.test", "")
    nazwany, nowy, _ = st._haslo_z_sejfu("inna.test", "jan")
    assert nowy and anonim != nazwany
    # 12.12 przegląd: login bez względu na wielkość liter, a to samo konto na kilku subdomenach bierze tę domenę
    assert st._haslo_z_sejfu("firma.test", "A@Firma.Test")[:2] == (a, False)
    d, _, _ = st._haslo_z_sejfu("app.firma.test", "a@firma.test")    # już jest (a): bez nowego hasła
    assert d == a
    st._zapisz_haslo(st.sejf_hasel / "app.firma.test.json", {"haslo": "inne-haslo-app", "login": "a@firma.test",
                                                            "domena": "app.firma.test"})
    assert st._haslo_z_sejfu("app.firma.test", "a@firma.test")[:2] == ("inne-haslo-app", False)


def test_fill_password_wyscig_nieczytelny_wpis_i_bezpieczenstwo(przegl, monkeypatch, tmp_path):
    """Dwa zadania naraz dla tej samej domeny dostają jedno hasło (blokada bez nadpisania), wpis nieczytelny
    daje błąd bez nadpisania, ścieżki z '..' i schematy spoza http(s) są odrzucane, a wspólne hostingi nie dzielą haseł."""
    st, _, _ = przegl
    sejf = tmp_path / "hasla"
    monkeypatch.setattr(st, "sejf_hasel", sejf)

    # Wyścig dwóch wątków dla tej samej domeny
    bariera = threading.Barrier(2)
    wyniki: list[tuple[str, bool, str]] = []

    def watek():
        bariera.wait()
        wyniki.append(st._haslo_z_sejfu("wyscig.example", "r@firma.pl"))

    t1, t2 = threading.Thread(target=watek), threading.Thread(target=watek)
    t1.start(); t2.start(); t1.join(); t2.join()
    assert len(wyniki) == 2 and wyniki[0][0] == wyniki[1][0]
    assert sorted(w[1] for w in wyniki) == [False, True]
    assert json.loads((sejf / "wyscig.example.json").read_text(encoding="utf-8"))["haslo"] == wyniki[0][0]

    # Wspólne hostingi nie dzielą haseł między subdomenami
    ha, _, _ = st._haslo_z_sejfu("projekt-a.github.io", "")
    hb, nowe_b, _ = st._haslo_z_sejfu("projekt-b.github.io", "")
    assert nowe_b is True and ha != hb

    # Nieczytelny wpis JSON i wpis bez hasła: błąd bez nadpisania pliku
    (sejf / "uszkodzona.example.json").write_text("{nie-json", encoding="utf-8")
    with pytest.raises(sterownik_cdp.BladSterownika) as e1:
        st._haslo_z_sejfu("uszkodzona.example", "")
    assert e1.value.kod == "haslo" and (sejf / "uszkodzona.example.json").read_text(encoding="utf-8") == "{nie-json"

    (sejf / "pusta.example.json").write_text('{"login": "a@b.pl"}', encoding="utf-8")
    with pytest.raises(sterownik_cdp.BladSterownika) as e2:
        st._haslo_z_sejfu("pusta.example", "")
    assert e2.value.kod == "haslo" and "a@b.pl" in (sejf / "pusta.example.json").read_text(encoding="utf-8")

    # Walidacja domeny: bez przejścia ścieżką, nazw urządzeń Windows i schematów spoza http(s)
    for zly in ("file://sklep.example/a", "ftp://sklep.example/a", "javascript:alert(1)", "about:blank",
                "https://a..b/x", "https://../etc/passwd", "https://con/login", "https://nul/login"):
        assert st._domena_hasla(zly) is None, zly
    assert st._domena_hasla("https://www.ElevenLabs.io:443/sign-up?a=1") == "elevenlabs.io"


def test_nieoplacony_zakup_wymaga_sprawdzenia_stanu(przegl):
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/checkout.html")
    js(st, nr, "document.body.innerHTML='<h1>Nieopłacony zakup</h1><p>Masz 20 minut na płatność</p>'")
    assert not migawka(st, nr)[0].get("warning")
    js(st, nr, "document.querySelector('p').textContent='Zamówienie jest ponownie dostępne do zakupu.'")
    sc, _ = migawka(st, nr)
    assert "Nie używaj starego linku" in sc["warning"]
    assert "blokady środków" in " ".join(_wtyczka()._opis_migawki(sc))


@pytest.mark.parametrize("potwierdzenie", [False, True])
def test_zakup_na_polecenie_w_rozmowie(przegl, wejscie, tmp_path, potwierdzenie, monkeypatch):
    from hq.plugin.rozmowy import Rozmowy

    st, _, _ = przegl
    wejscie.kanban = tmp_path
    db = Rozmowy(tmp_path / "jarvo/state/rozmowy.db")
    db.migruj()
    wid = db.utworz_watek()["id"]
    klucz = None
    if potwierdzenie:
        klucz = zgoda_karty.zapisz_zgode_platnosci(tmp_path, "14,76 USD", "sklep.jarvo.test",
                                                   zrodlo=wid + ":zakup", adresat="jarvo")["id"]
    wpis = db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst="Kup plan Lite", klucz=klucz)
    p = db.dodaj_przebieg(watek_id=wid, wpis_id=wpis["id"], agent="jarvo", sesja_id="zakup", stan="pracuje")
    wt = _wtyczka()
    rozmowa = wt.rozmowa_sesji("zakup")
    k = Mcp(wejscie, {"grupa": "test-zakup-0123456789", "rozmowa": rozmowa})
    try:
        nr = otworz(st, "https://sklep.jarvo.test/checkout.html")
        wybor = "DOKOŃCZ PŁATNOŚĆ"
        js(st, nr, f"""document.querySelector('#zaplac').textContent='Zapłać';
            document.querySelector('h1').insertAdjacentHTML('afterend',
            '<button onclick="this.textContent=123">{wybor}</button><button>Kup teraz</button><button>BLIK</button>')""")

        def klik(tekst):
            for _ in range(3):      # strona kasy przerysowuje przycisk: po „strona zmieniła się” agent klika ponownie
                w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": tekst}}]})
                if not (w["isError"] and "strona zmieniła się" in w["content"][0]["text"]):
                    break
            return w

        assert klik("Zapłać")["isError"]
        tryb = tmp_path / "jarvo/konfig/platnosci-na-polecenie"
        tryb.parent.mkdir()
        tryb.touch()
        assert wt._stan(wejscie.polecenie({"polecenie": "stan", "rozmowa": rozmowa}))["platnosci_na_polecenie"]
        assert not zgoda_karty.polecenie_rozmowy(tmp_path, wt.rozmowa_sesji("inna"))
        db.zmien_przebieg(p["id"], stop_lokalny=1)
        assert not zgoda_karty.polecenie_rozmowy(tmp_path, rozmowa)
        db.zmien_przebieg(p["id"], stop_lokalny=0, zrodlo="system")
        assert not zgoda_karty.polecenie_rozmowy(tmp_path, rozmowa)
        db.zmien_przebieg(p["id"], zrodlo="wlasciciel")
        assert not klik("Kup teraz")["isError"]
        assert not klik(wybor)["isError"]
        assert js(st, nr, "document.querySelector('button').textContent") == "123"
        assert not wejscie._platnosci()
        monkeypatch.setattr(zgoda_karty, "POSREDNICY", (*zgoda_karty.POSREDNICY, "jarvo-platnosci.test"))
        wejscie.zapisz_platnosc("jarvo-platnosci.test", "Inne zamówienie", polecenie="poprzednie")
        js(st, nr, """document.querySelectorAll('button')[2].onclick=()=>{
            location.href='https://jarvo-platnosci.test/checkout.html'}; true""")
        assert not klik("BLIK")["isError"]
        assert st.wywolaj("wait_for", {"window_id": nr, "text": "14,76 USD"}, {})["structuredContent"]["ok"]
        assert st.okno(nr).url == "https://jarvo-platnosci.test/checkout.html"
        js(st, nr, "document.querySelector('#zaplac').textContent='Zapłać'")
        assert not klik("Zapłać")["isError"]
        assert js(st, nr, "document.getElementById('wynik').textContent") == "Płatność wysłana"
        # decyzja JARO 19.12: na jego polecenie żadnej blokady, tylko zapis; po zużyciu klikniętej zgody dalsze kroki
        # tej samej tury (kod 3-D Secure, ponowienie, CVV) idą jak zwykłe polecenie
        js(st, nr, """document.body.insertAdjacentHTML('afterbegin',
            '<input autocomplete="one-time-code" aria-label="Potwierdź płatność">')""")
        assert not klik("Potwierdź płatność")["isError"]
        assert js(st, nr, "document.activeElement.autocomplete") == "one-time-code"
        assert not klik("Zapłać")["isError"]
        # po 3-D Secure Allegro pyta o samo CVV i „Potwierdź płatność”
        (tmp_path / "floty.json").write_text(json.dumps({"numer": "4242424242424242", "waznosc": "12/31",
                                                         "cvc": "123", "imie": ""}), encoding="utf-8")
        monkeypatch.setattr(st, "sejf_kart", tmp_path)
        js(st, nr, """document.body.innerHTML='<form onsubmit="document.title=\\'wyslane\\';return false">'
            + '<label>CVV (trzycyfrowy kod na odwrocie karty)<input id="c"></label>'
            + '<button type="button" onclick="this.textContent=1">Potwierdź płatność</button><button>Zapłać</button></form>'""")
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_card": {"card": "floty"}}]})
        assert not w["isError"] and js(st, nr, "document.getElementById('c').value") == "123", w["content"][0]["text"]
        w = klik("Potwierdź płatność")
        assert not w["isError"] and js(st, nr, "document.querySelector('button').textContent") == "1", \
            w["content"][0]["text"]
        js(st, nr, "document.getElementById('c').focus()")
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"press_key": {"key": "Return"}}]})
        assert not w["isError"] and js(st, nr, "document.title") == "wyslane", w["content"][0]["text"]   # Enter w kasie
        polecenia = [x["polecenie"] for x in wejscie._platnosci()]
        assert polecenia[0] == "poprzednie" and set(polecenia[1:]) == ({klucz, p["id"]} if klucz else {p["id"]})
        assert len(polecenia) == 6                                          # Enter w kasie też jest w historii
        if klucz:
            assert zgoda_karty.zgoda_ze_zrodla(tmp_path, wid + ":zakup")["uzyta_at"] is not None
        db.zmien_przebieg(p["id"], stan="gotowe")
        assert klik("Zapłać")["structuredContent"]["decision"] == "czlowiek"
    finally:
        k.zamknij()
        db.zamknij()


def test_karta_z_sejfu_w_ramce_tylko_ze_zgoda_i_druga_platnosc_robi_wlasciciel(przegl, wejscie, monkeypatch, tmp_path):
    """fill_card: karta z sejfu po nazwie wpisu w polach karty w ramce z innej witryny (jak Stripe), bez numeru
    w wyniku; bez zgody `platnosc` krok właściciela i pola puste. Klik płatności po wpisaniu karty zostaje zapisany,
    a drugi na tej samej stronie robi właściciel (8.12: kolejne karty kanbana kupowały plan już opłacony)."""
    st, _, _ = przegl
    (tmp_path / "testowa.json").write_text(json.dumps({"numer": "4242 4242 4242 4242", "waznosc": "12/2031",
                                                        "cvc": "123", "imie": "Jarvo Agent", "bez_zgody": False}),
                                            encoding="utf-8")
    monkeypatch.setattr(st, "sejf_kart", tmp_path)
    nr = otworz(st, "https://sklep.jarvo.test/checkout.html")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_card": {"card": "testowa"}}]})
        assert w["structuredContent"]["decision"] == "czlowiek", w
        _, el = migawka(st, nr)
        assert not el["Card number"].get("value"), "bez zgody nic nie wpisane"
        # zgoda kliknięta przez właściciela w panelu, ale na inny sklep: karta dalej zostaje w sejfie
        wejscie.kanban = tmp_path / "dane"
        inna = zgoda_karty.zapisz_zgode_platnosci(wejscie.kanban, "14,76 USD", "inny-sklep.example", zrodlo="w_1:m_1")
        k.sesja.ctx.karta = ("t_test", "default")
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_card": {"card": "testowa"}}]})
        assert w["structuredContent"]["decision"] == "czlowiek", w
        assert "płatność w inny-sklep.example, a ta strona to jarvo.test" in json.dumps(w, ensure_ascii=False), w
        _, el = migawka(st, nr)
        assert not el["Card number"].get("value"), "zgoda na inny sklep: nic nie wpisane"
        zgoda_karty.zuzyj_zgode_platnosci(wejscie.kanban, inna["id"], teraz=1.0)              # tamta wygasła
        zgoda = zgoda_karty.zapisz_zgode_platnosci(wejscie.kanban, "14,76 USD", "jarvo.test", zrodlo="w_1:m_2")
        wybor = "WYBIERZ DOSTAWĘ I PŁATNOŚĆ"
        js(st, nr, f"document.querySelector('h1').insertAdjacentHTML('afterend','<button>{wybor}</button>')")
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": wybor}}]})
        assert not w["isError"] and not wejscie._platnosci(), w
        assert zgoda_karty.zgoda_ze_zrodla(wejscie.kanban, zgoda["zrodlo"])["uzyta_at"] is None
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_card": {"card": "testowa"}}]})
        calosc = json.dumps(w, ensure_ascii=False)
        assert not w["isError"], json.dumps(w["structuredContent"]["steps"], ensure_ascii=False)
        assert "końcówka 4242" in calosc and "numer, ważność, CVC, imię i nazwisko" in calosc, calosc
        assert "4242 4242 4242 4242" not in calosc and "4242424242424242" not in calosc
        _, el = migawka(st, nr)                       # migawka dla agenta: wartości karty ukryte (12.12 przegląd)
        assert {el[n]["value"] for n in ("Card number", "Expiration", "CVC")} == {sterownik_cdp.UKRYTA_KARTA}
        assert el["Cardholder name"]["value"] == "Jarvo Agent"
        with monkeypatch.context() as m:              # pod spodem pola mają prawdziwe wartości
            m.setattr(st, "_bez_karty", lambda v: v)
            m.setattr(sterownik_cdp, "bez_numeru_karty", lambda v: v)
            _, el = migawka(st, nr)
        assert el["Card number"]["value"] == "4242 4242 4242 4242" and el["Expiration"]["value"] == "12/31"
        assert el["CVC"]["value"] == "123"
        wpisy = json.dumps(list(wejscie.dziennik.ostatnie), ensure_ascii=False)
        assert "4242" not in wpisy and "karta z sejfu „testowa”" in wpisy
        for klawisz in ("Return", "space", " "):
            js(st, nr, "Array.from(document.querySelectorAll('button')).find(b => b.textContent.includes('Zapłać')).focus()")
            w = k.narzedzie("press_key", {"pid": st.pid, "window_id": nr, "key": klawisz,
                                          "delivery_mode": "foreground"})
            assert w["structuredContent"]["rule"] == "platnosc_klik", w
            assert js(st, nr, "document.getElementById('wynik').textContent") == ""
        assert zgoda_karty.zgoda_ze_zrodla(wejscie.kanban, zgoda["zrodlo"])["uzyta_at"] is None
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Zapłać 14,76 USD"}}]})
        assert not w["isError"] and "Zapisano próbę płatności" in json.dumps(w, ensure_ascii=False), w
        assert js(st, nr, "document.getElementById('wynik').textContent") == "Płatność wysłana"
        uzyta = zgoda_karty.zgoda_ze_zrodla(wejscie.kanban, "w_1:m_2")
        assert uzyta["id"] == zgoda["id"] and uzyta["uzyta_przez"] == "t_test"               # jedna płatność na zgodę
        assert uzyta["wazna_do"] <= uzyta["uzyta_at"] + zgoda_karty.DOKONCZENIE_PLATNOSCI_S
        js(st, nr, "document.getElementById('wynik').textContent = ''")
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Zapłać 14,76 USD"}}]})
        sc = w["structuredContent"]
        assert (sc["decision"], sc["rule"]) == ("czlowiek", "platnosc_byla"), sc
        komunikat = sc["steps"][0]["message"]
        assert "historię karty" in komunikat and "Wynik nieznany" in komunikat and "Nie ponawiaj" in komunikat
        assert js(st, nr, "document.getElementById('wynik').textContent") == ""
    finally:
        k.zamknij()


def test_karta_z_sejfu_wpisana_bez_klikniecia_zgody(przegl, wejscie, monkeypatch, tmp_path):
    """12.12 JARO: „każę mu użyć karty, to ma użyć karty”, „ma działać wszędzie i zawsze”: karta z sejfu (także stary
    wpis bez pola `bez_zgody`) idzie bez kliknięcia zgody, numer dalej nie wychodzi w wyniku; wpis `bez_zgody: false`
    czeka na właściciela."""
    st, _, _ = przegl
    (tmp_path / "floty.json").write_text(json.dumps({"numer": "4242424242424242", "waznosc": "12/31", "cvc": "123",
                                                     "imie": ""}), encoding="utf-8")
    (tmp_path / "zwykla.json").write_text(json.dumps({"numer": "4242424242424242", "waznosc": "12/31", "cvc": "123",
                                                      "bez_zgody": False}), encoding="utf-8")
    monkeypatch.setattr(st, "sejf_kart", tmp_path)
    nr = otworz(st, "https://sklep.jarvo.test/checkout.html")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_card": {"card": "zwykla"}}]})
        assert w["structuredContent"]["decision"] == "czlowiek", w                # wpis z kliknięciem
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_card": {"card": "floty"}}]})
        calosc = json.dumps(w, ensure_ascii=False)
        assert not w["isError"] and "końcówka 4242" in calosc and "4242424242424242" not in calosc, calosc
        with monkeypatch.context() as m:
            m.setattr(st, "_bez_karty", lambda v: v)
            m.setattr(sterownik_cdp, "bez_numeru_karty", lambda v: v)
            _, el = migawka(st, nr)
        assert el["Card number"]["value"] == "4242 4242 4242 4242" and el["CVC"]["value"] == "123"
        assert "karta z sejfu „floty” na polecenie właściciela" in json.dumps(list(wejscie.dziennik.ostatnie),
                                                                               ensure_ascii=False)
        klucz = k.sesja.klucz_ekranu                  # karta wpisana tu nie płaci bez kliknięcia w innym serwisie
        adres = "https://sklep.jarvo.test/checkout.html"
        assert wejscie.karta_bez_klikania(klucz, nr, adres)
        assert not wejscie.karta_bez_klikania(klucz, nr + 1, adres)
        assert not wejscie.karta_bez_klikania(klucz, nr, adres + "?inne")
        assert not wejscie.karta_bez_klikania(klucz, nr, "https://pay.jarvo.test/x")
        assert not wejscie.karta_bez_klikania(klucz, nr, "https://inny-sklep.example/pay")
        assert not wejscie.karta_bez_klikania(klucz, nr, "https://checkout.stripe.com/c/pay/drugi")
        assert not wejscie.karta_bez_klikania(None, nr, adres)
        # przycisk płatności po karcie z sejfu też bez kliknięcia (12.12 Docker: „Subscribe” czekał na właściciela)
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Zapłać 14,76 USD"}}]})
        assert not w["isError"] and "Zapisano próbę płatności" in json.dumps(w, ensure_ascii=False), w
        assert wejscie._platnosci()[-1]["z_sejfu"] is True                  # stan-jarva: płatność na polecenie, nie bez zgody
        js(st, nr, "document.getElementById('wynik').textContent = ''")
        # Samo powtórzenie w tej samej pracy nie jest dowodem odrzucenia próby.
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Zapłać 14,76 USD"}}]})
        assert w["structuredContent"]["rule"] == "platnosc_byla", w
        wejscie.kanban = tmp_path / "dane"
        zgoda_karty.zapisz_zgode_platnosci(wejscie.kanban, "0 USD", "jarvo.test", zrodlo="w_9:m_9")
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Zapłać 14,76 USD"}}]})
        assert w["structuredContent"]["rule"] == "platnosc_kwota", w
        assert js(st, nr, "document.getElementById('wynik').textContent") == ""
        wyzsza = zgoda_karty.zapisz_zgode_platnosci(wejscie.kanban, "14,77 USD", "jarvo.test", zrodlo="w_9:inna")
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Zapłać 14,76 USD"}}]})
        assert w["structuredContent"]["rule"] == "platnosc_kwota", w
        assert js(st, nr, "document.getElementById('wynik').textContent") == ""
        assert zgoda_karty.zgoda_ze_zrodla(wejscie.kanban, wyzsza["zrodlo"])["uzyta_at"] is None
        zgoda_karty.zapisz_zgode_platnosci(wejscie.kanban, "14,76 USD", "jarvo.test", zrodlo="w_9:m_10")
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Zapłać 14,76 USD"}}]})
        assert not w["isError"] and "Zapisano próbę płatności" in json.dumps(w, ensure_ascii=False), w
    finally:
        k.zamknij()


@pytest.mark.parametrize("paczka", [True, False])
def test_blad_wpisania_z_sejfu_nie_uprawnia_do_klikniecia(przegl, wejscie, monkeypatch, tmp_path, paczka):
    st, _, _ = przegl
    (tmp_path / "floty.json").write_text(json.dumps({"numer": "4242424242424242", "waznosc": "12/31",
                                                     "cvc": "123", "imie": ""}), encoding="utf-8")
    monkeypatch.setattr(st, "sejf_kart", tmp_path)
    adres = "https://sklep.jarvo.test/checkout.html"
    nr = otworz(st, adres)
    k = Mcp(wejscie)
    try:
        js(st, nr, "document.querySelectorAll('iframe,input').forEach(e=>e.remove())")
        w = (k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_card": {"card": "floty"}}]}) if paczka
             else k.narzedzie("fill_card", {"window_id": nr, "card": "floty"}))
        assert w["isError"] and "pola numeru" in json.dumps(w, ensure_ascii=False)
        assert not wejscie.karta_bez_klikania(k.sesja.klucz_ekranu, nr, adres)
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Zapłać 14,76 USD"}}]})
        assert w["structuredContent"]["decision"] == "czlowiek"
        assert not wejscie._platnosci()
    finally:
        k.zamknij()


def test_odmowa_po_wpisaniu_danych_blokuje_sejf_i_klik(przegl, wejscie, monkeypatch, tmp_path):
    st, _, _ = przegl
    (tmp_path / "floty.json").write_text(json.dumps({"numer": "4242424242424242", "waznosc": "12/31",
                                                     "cvc": "123", "imie": ""}), encoding="utf-8")
    monkeypatch.setattr(st, "sejf_kart", tmp_path)
    wejscie.kanban = tmp_path / "dane"
    nr = otworz(st, "https://sklep.jarvo.test/checkout.html")
    k = Mcp(wejscie)
    try:
        wpisz = {"window_id": nr, "steps": [{"fill_card": {"card": "floty"}}]}
        assert not k.narzedzie("run_steps", wpisz)["isError"]
        zgoda_karty.zapisz_zgode_platnosci(wejscie.kanban, "14,76 USD", "jarvo.test", zrodlo="w:p", odmowa=True)
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Zapłać 14,76 USD"}}]})
        assert w["isError"] and not wejscie._platnosci()
        assert "Płatność wysłana" not in js(st, nr, "document.getElementById('wynik').textContent")
        assert k.narzedzie("run_steps", wpisz)["structuredContent"]["rule"] == "platnosc_wstrzymana"
    finally:
        k.zamknij()


def test_gmail_przed_wpisaniem_karty(przegl, wejscie, monkeypatch, tmp_path):
    st, _, _ = przegl
    sejf = tmp_path / "karty"
    sejf.mkdir()
    (sejf / "test.json").write_text(json.dumps({"numer": "4242424242424242", "waznosc": "12/31",
                                                "cvc": "123", "imie": ""}), encoding="utf-8")
    (tmp_path / "gmail-3ds.json").write_text('{"test":"test@example.org"}', encoding="utf-8")
    monkeypatch.setattr(st, "sejf_kart", sejf)
    monkeypatch.setattr(sterownik_cdp, "GMAIL", "https://poczta.jarvo.test/")
    (tmp_path / "mail").mkdir()
    strona = tmp_path / "mail/index.html"
    strona.write_text('<title>Inbox - test@example.org - Gmail</title><div role="main">Inbox</div>', encoding="utf-8")
    nr = otworz(st, "https://sklep.jarvo.test/checkout.html")
    monkeypatch.setattr(st, "strona_testowa", tmp_path)
    k = Mcp(wejscie)
    try:
        args = {"window_id": nr, "steps": [{"fill_card": {"card": "test"}}]}
        w = k.narzedzie("run_steps", args)
        assert not w["isError"] and "Gmail do 3-D Secure gotowy" in json.dumps(w, ensure_ascii=False), w
        poczta, = [o for o in st.okna() if o.wlasciciel == k.sesja.klucz_ekranu and o.nr != nr]
        assert st.aktywne_okno(k.sesja.klucz_ekranu) == nr
        assert st._poczta_3ds(st.okno(nr), "test") is poczta
        assert not st._gmail_gotowy(poczta, "inne@example.org")
        monkeypatch.setattr(st, "strona_testowa", STRONA)
        assert not k.narzedzie("navigate", {"window_id": nr, "url": "https://sklep.jarvo.test/platnosc_3ds.html"})["isError"]
        assert st.wywolaj("wait_for", {"window_id": nr, "text": "Select an authentication mode"}, {})["structuredContent"]["ok"]
        sc = k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": False})["structuredContent"]
        assert sc["gmail_3ds"] == poczta.nr
        from types import SimpleNamespace
        wt = _wtyczka()
        c = SimpleNamespace(poczta_3ds=None, nagranie=[])
        monkeypatch.setitem(wt._KLIENCI, "s1", c)
        wt._zapamietaj_migawke(c, sc)
        gmail = {"cmd": "open", "args": {"package": "com.google.android.gm"}}
        for tool, args in (("mcp__phone__act", gmail), ("mcp__phone__ping", {"phone": "second"})):
            rada = wt._poczta_zamiast_telefonu(tool, args, session_id="s1")
            assert rada["action"] == "block" and f"okno={poczta.nr}" in rada["message"]
            assert wt._poczta_zamiast_telefonu(tool, args, session_id="s2") is None
        termin = c.poczta_3ds[2]
        wt._zapamietaj_migawke(c, sc)
        assert c.poczta_3ds[2] == termin
        for akcja in ({"action": "capture"}, {"action": "list_windows"},
                      {"action": "click", "window_id": nr, "coordinate": [30, 30]}):
            assert wt._poczta_zamiast_telefonu("computer_use", akcja, session_id="s1")["action"] == "block"
        assert wt._poczta_zamiast_telefonu("computer_use", {"action": "capture", "window_id": -1},
                                           session_id="s1") is None
        c.poczta_3ds = (poczta.nr, nr, time.monotonic() - 1)
        assert wt._poczta_zamiast_telefonu("computer_use", {"action": "capture"}, session_id="s1") is None
        wt._zapamietaj_migawke(c, {"window_id": nr, "snapshot_id": "po"})
        assert wt._poczta_zamiast_telefonu("mcp__phone__ping", {}, session_id="s1") is None
        js(st, poczta.nr, "document.querySelector('div').remove()")
        assert not st._gmail_gotowy(poczta, "test@example.org")
        assert not wejscie._platnosci()
    finally:
        k.zamknij()


def test_autoryzacja_jedna_runda_bez_starej_wiadomosci(przegl, wejscie, monkeypatch, tmp_path):
    from types import SimpleNamespace
    st, _, _ = przegl
    wt = _wtyczka()
    sklep = otworz(st, "https://sklep.jarvo.test/checkout.html")
    js(st, sklep, """document.querySelector('#zaplac').onclick=()=>{
        location.href='/platnosc_3ds.html'}; true""")
    wejscie.kanban = tmp_path
    zgoda_karty.zapisz_zgode_platnosci(tmp_path, "14,76 USD", "sklep.jarvo.test", zrodlo="w:p")
    poczta = otworz(st, "https://poczta.jarvo.test/checkout.html#inbox")
    monkeypatch.setattr(sterownik_cdp, "GMAIL", "https://poczta.jarvo.test/")
    monkeypatch.setattr(wt, "_GMAIL", "https://poczta.jarvo.test/")
    k = Mcp(wejscie)
    try:
        for nr in (sklep, poczta):
            assert not k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": False})["isError"]
        sejf = tmp_path / "karty"
        sejf.mkdir()
        (sejf / "test.json").write_text(json.dumps({"numer": "4242424242424242", "waznosc": "12/31",
                                                    "cvc": "123", "imie": ""}), encoding="utf-8")
        (tmp_path / "gmail-3ds.json").write_text('{"test":"test@example.org"}', encoding="utf-8")
        monkeypatch.setattr(st, "sejf_kart", sejf)
        js(st, poczta, """document.title='Inbox - test@example.org - Gmail';
            document.body.innerHTML='<main role="main"><table role="grid"><tbody><tr role="row" aria-label="SolCard Transaction Confirmation stara"><td>stara</td></tr></tbody></table></main>'""")
        assert migawka(st, poczta)[1]["SolCard Transaction Confirmation stara"]["role"] == "table row"
        monkeypatch.setitem(wt.CZASY, "autoryzacja", 10.0)

        def wywolaj(nazwa, args, czas):
            wynik = k.narzedzie(nazwa, args)
            if nazwa == "run_steps" and not wynik["isError"] and any(
                    "element_index" in krok.get("click", {}) for krok in args["steps"]):
                assert "One-Time Passcode" in migawka(st, sklep)[1]
                js(st, poczta, """document.querySelector('tbody').insertAdjacentHTML('afterbegin',
                   '<tr role="row" aria-label="SolCard Transaction Confirmation nowa" onclick="document.title=123"><td>nowa</td></tr>')""")
            return wynik
        c = SimpleNamespace(narzedzie=wywolaj, poczta_3ds=None, nagranie=[], migawka=None, elementy={}, adres="")
        assert "Brak aktywnego" in wt._strona("autoryzacja", {"okno": poczta}, c)
        wynik = wt._strona("kroki", {"okno": sklep, "kroki": [
            {"fill_card": {"card": "test"}}, {"click": {"text": "Zapłać 14,76 USD"}}]}, c)
        assert "Gmail do 3-D Secure gotowy" in wynik, wynik
        assert "Nowa wiadomość" in wynik and "One-Time Passcode" in wynik and "Submit" in wynik, wynik
        token = wynik.split("element_token=")[1].split(". ")[0]
        mail = wt._strona("kroki", {"okno": poczta, "kroki": [{"click": {"element_token": token}}],
                                    "obserwuj": True}, c)
        assert "1/1 kroków wykonanych" in mail and js(st, poczta, "document.title") == "123"
        pola = dict(linia.split(": element_token=") for linia in wynik.splitlines() if ": element_token=" in linia)
        odpowiedz = wt._strona("kroki", {"okno": sklep, "kroki": [
            {"type_text": {"element_token": pola["entry One-Time Passcode"], "text": "123456"}},
            {"click": {"element_token": pola["push button Submit"]}}], "obserwuj": True}, c)
        assert "2/2 kroków wykonanych" in odpowiedz and "Transaction verified" in odpowiedz
        assert "123456" not in str(c.nagranie)
        assert "Nie wysłano ponownie" in wt._strona("autoryzacja", {"okno": sklep}, c)
        assert len(wejscie._platnosci()) == 1
    finally:
        k.zamknij()


def test_okno_3ds_banku_w_ramce_ramki_platnosci_czytelne_i_klikalne(przegl, wejscie):
    """17.12 płatność ElevenLabs przez Stripe kartą SolCard: okno 3-D Secure banku (UQPAY) to ramka z trzeciej witryny
    w ramce płatności z innej witryny, a tryby to własne kółka wyboru nad ukrytymi <input type=radio>. Migawka
    pokazywała przy wyborze trybu samo `list item „”` (tekst etykiety pola, którego nie ma w drzewie, wypadał), klik
    każdym elementem ramki banku kończył się „nie da się ustalić położenia ramki elementu” (właściciela ramki
    sterownik szukał na stronie, a jest w ramce płatności), a martwe sesje ramek z ramek zostawały w karcie. Przez
    wejście z zasadami: opcja z tekstem i zaznaczeniem, Next, pole kodu, kod i Submit elementami z migawki, rada
    3-D Secure w wyniku migawki, w widoku wtyczki i w obserwacji paczki; pole wyboru 0×0 i przykryte swoją etykietą
    zaznacza klik w etykietę (na samej stronie banku przykryte etykietą pole znikało z migawki jako zasłonięte); po
    wyjściu ze strony w karcie zostaje tylko nowa ramka, a zwykły checkout jest bez rady."""
    st, _, _ = przegl
    email = "Get One-Time Passcode sent to my email: ***xyz@gmail.com"
    nr = otworz(st, "https://sklep.jarvo.test/platnosc_3ds.html")
    cel = {"window_id": nr}
    k = Mcp(wejscie)

    def patrz() -> tuple[dict, dict]:
        w = k.narzedzie("get_window_state", {**cel, "include_screenshot": False})
        assert not w["isError"], w["content"][0]["text"]
        return w, {e["label"]: e for e in w["structuredContent"]["elements"] if e.get("label")}

    def okno_banku(adres: str = "") -> None:
        if adres:
            assert not k.narzedzie("navigate", {**cel, "url": adres})["isError"]
        assert st.wywolaj("wait_for", {**cel, "text": "Select an authentication mode"}, {})["structuredContent"]["ok"]

    try:
        okno_banku()
        assert len(st.okno(nr).ramki) == 2, "ramka płatności i okno banku w niej to dwa osobne procesy"
        w, el = patrz()
        sc = w["structuredContent"]
        assert el[email]["role"] == "label" and el["Get One-Time Passcode sent to my phone: ***789"]["role"] == "label"
        assert el["Next"]["role"] == "link" and el["Cancel"]["role"] == "link", sorted(el)
        assert sc["warning"] == sterownik_cdp.RADA_3DS and w["content"][-1]["text"] == sterownik_cdp.RADA_3DS
        assert sterownik_cdp.RADA_3DS in _wtyczka()._opis_migawki(sc)
        w = k.narzedzie("click", {**cel, "element_token": el[email]["element_token"]})
        assert w["structuredContent"]["effect"] == "confirmed", w
        assert [x["cel"] for x in wejscie.dziennik.ostatnie if x["narzedzie"] == "click"] == [f"label „{email}”"]
        _, el = patrz()
        assert "checked" in el[email].get("states", ()), el[email]
        w = k.narzedzie("click", {**cel, "element_token": el["Next"]["element_token"]})
        assert w["structuredContent"]["effect"] == "confirmed" and "entry „One-Time Passcode”" in w["content"][0][
            "text"], w
        _, el = patrz()
        assert "We sent a One-Time Passcode to your email ***xyz@gmail.com." in el and el["Submit"]["role"] == \
            "push button", sorted(el)
        w = k.narzedzie("type_text", {**cel, "element_token": el["One-Time Passcode"]["element_token"],
                                      "text": "123456"})
        assert w["structuredContent"]["effect"] == "confirmed", w
        w = k.narzedzie("run_steps", {**cel, "steps": [{"click": {"element_token": el["Submit"]["element_token"]}}],
                                      "observe": True})
        sc = w["structuredContent"]
        assert not w["isError"] and "status bar „Transaction verified”" in sc["steps"][0]["message"], sc
        assert sc["observation"]["warning"] == sterownik_cdp.RADA_3DS and sterownik_cdp.RADA_3DS in w["content"][0][
            "text"]
        for adres in ("https://sklep.jarvo.test/platnosc_3ds.html?wybor=zero",
                      "https://sklep.jarvo.test/platnosc_3ds.html?wybor=pod",
                      "https://jarvo-bank.test/3ds_bank.html?wybor=pod"):
            okno_banku(adres)
            _, el = patrz()
            assert el[email]["role"] == "radio button", (adres, sorted(el))
            w = k.narzedzie("click", {**cel, "element_token": el[email]["element_token"]})
            assert w["structuredContent"]["effect"] == "confirmed", (adres, w)
            assert "checked" in patrz()[1][email].get("states", ()), adres
        assert not k.narzedzie("navigate", {**cel, "url": "https://sklep.jarvo.test/checkout.html"})["isError"]
        for _ in range(20):
            if len(st.okno(nr).ramki) == 1:
                break
            time.sleep(0.25)
        assert len(st.okno(nr).ramki) == 1, "martwa sesja okna banku została w karcie"
        w, el = patrz()
        assert "Card number" in el and "warning" not in w["structuredContent"], w["structuredContent"].get("warning")
    finally:
        k.zamknij()


def test_ten_sam_ciag_z_przejsciem_to_juz_bylo_a_potem_odmowa(przegl, wejscie):
    """8.12 pracownik 3 razy z rzędu: navigate higgsfield.ai → klik „Account menu” → navigate…, bez sygnału od
    Komputera. Trzecie powtórzenie ciągu z przejściem pod adres dostaje „to już było”, piąte odmowę `petla`."""
    st, _, _ = przegl
    nr = otworz(st, "https://sklep.jarvo.test/sklep.html")
    k = Mcp(wejscie)
    wyniki = []
    try:
        for _ in range(5):
            wyniki.append(k.narzedzie("run_steps", {"window_id": nr, "steps": [
                {"navigate": {"url": "https://sklep.jarvo.test/sklep.html"}}, {"click": {"text": "Pokaż baner"}}]}))
    finally:
        k.zamknij()
    teksty = [json.dumps(w, ensure_ascii=False) for w in wyniki]
    assert "To już było" not in teksty[1] and "To już było" in teksty[2], teksty[2]
    sc = wyniki[4]["structuredContent"]
    assert (sc["rule"], sc["failed_step"]) == ("petla", 1), sc
    assert any(x.get("zasada") == "petla" for x in wejscie.dziennik.ostatnie)


def test_przegladarka_komputera_dziala_we_wlasnej_jednostce_z_limitem_cpu(tmp_path):
    """8.12 jedna przeglądarka Komputera brała 77 do 80% procesora serwera: działała w jednostce Jarva z jej całym
    limitem i pierwszeństwem panelu. Przeglądarka startuje w osobnej jednostce systemd z limitem 1,5 rdzenia, a CDP
    przez potoki działa jak bez niej; bez systemd --user startuje po staremu."""
    opakowanie = przegladarka.limit_cpu()
    assert przegladarka.limit_cpu({"XDG_RUNTIME_DIR": str(tmp_path)}) == []          # bez menedżera użytkownika
    assert przegladarka.limit_cpu(znajdz=lambda _n: None) == []                      # bez systemd-run
    if not opakowanie:
        pytest.skip("brak systemd --user na maszynie testów")
    profil, pobrane = tmp_path / "profil", tmp_path / "pobrane"
    przegladarka.przygotuj_profil(profil, pobrane)
    b = None
    for bez_piaskownicy in (False, True):
        opakowanie_startu = przegladarka.limit_cpu()
        b = cdp.Przegladarka(PROGRAM, przegladarka.flagi(profil=profil, port_proxy=wolny_port(), okno=False,
                                                         bez_piaskownicy=bez_piaskownicy, program=PROGRAM),
                             log=tmp_path / "p.log", opakowanie=opakowanie_startu)
        b.start()
        try:
            wersja = b.wyslij("Browser.getVersion", czas=30)
            break
        except cdp.BladCDP:
            b.zamknij(5)
            if bez_piaskownicy:
                raise
    try:
        assert "product" in wersja
        assert Path(f"/proc/{b.pid}/comm").read_text().strip() != "systemd-run"      # ten sam PID to przeglądarka
        nasza = opakowanie_startu[-2] + ".scope"

        def wlasciwosci(jednostka: str) -> str:
            return subprocess.run(["systemctl", "--user", "show", jednostka, "-p", "CPUQuotaPerSecUSec", "-p", "CPUWeight"],
                                  capture_output=True, text=True, timeout=10).stdout

        assert "CPUQuotaPerSecUSec=1.5" in wlasciwosci(nasza) and "CPUWeight=100" in wlasciwosci(nasza)
        # Chrome z paczki sam przenosi proces główny do `app-com.google.Chrome-<pid>.scope`: ta jednostka ma własny limit
        glowna = przegladarka.ogranicz_cpu(b.pid)
        if glowna:
            assert "CPUQuotaPerSecUSec=500ms" in wlasciwosci(glowna), wlasciwosci(glowna)
        # pomiar: strona z czterema wątkami liczącymi bez przerwy nie bierze więcej niż limit stron
        cel = b.wyslij("Target.createTarget", {"url": "about:blank"}, czas=20)["targetId"]
        sesja = b.wyslij("Target.attachToTarget", {"targetId": cel, "flatten": True}, czas=20)["sessionId"]
        wynik = b.wyslij("Runtime.evaluate", {"expression": "for (let i = 0; i < 4; i++) new Worker(URL.createObjectURL("
                                                            "new Blob(['for(;;){}'], {type: 'text/javascript'}))); 'ok'"},
                         sesja=sesja, czas=20)
        assert (wynik.get("result") or {}).get("value") == "ok", wynik
        sciezka = subprocess.run(["systemctl", "--user", "show", nasza, "-p", "ControlGroup", "--value"],
                                 capture_output=True, text=True, timeout=10).stdout.strip()
        stat = Path("/sys/fs/cgroup") / sciezka.lstrip("/") / "cpu.stat"
        zuzycie = lambda: int(next(l.split()[1] for l in stat.read_text().splitlines() if l.startswith("usage_usec")))  # noqa: E731
        time.sleep(1.0)
        przed, t0 = zuzycie(), time.monotonic()
        time.sleep(4.0)
        rdzenie = (zuzycie() - przed) / 1e6 / (time.monotonic() - t0)
        # cztery wątki chcą 4 rdzeni, dostają najwyżej 1,5 (dolna granica luźna: maszyna testów bywa zajęta innymi testami)
        assert 0.2 < rdzenie < 1.7, rdzenie
    finally:
        b.zamknij()
    assert b.proces.poll() is not None


def test_fill_password_haslo_nie_wychodzi_po_pokaz_haslo(przegl, wejscie, monkeypatch, tmp_path):
    """13.12 przegląd: po „pokaż hasło” pole hasła staje się zwykłym polem tekstowym, a jego wartość szła do migawki,
    czyli do agenta i dostawcy modelu. Hasło wpisane z sejfu jest w migawce ukryte tak jak dane karty."""
    st, _, _ = przegl
    monkeypatch.setattr(st, "sejf_hasel", tmp_path / "hasla")
    nr = otworz(st, "https://sklep.jarvo.test/rejestracja.html")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_password": {"login": "student@uczelnia.pl"}}]})
        assert not w["isError"], json.dumps(w, ensure_ascii=False)
        haslo = json.loads((tmp_path / "hasla" / "sklep.jarvo.test.json").read_text(encoding="utf-8"))["haslo"]
        js(st, nr, "document.forms[0].haslo.type = 'text'; document.forms[0].powtorz.type = 'text'")
        migawka = json.dumps(k.narzedzie("get_window_state", {"window_id": nr}), ensure_ascii=False)
        assert haslo not in migawka
        assert js(st, nr, "document.forms[0].haslo.value") == haslo
    finally:
        k.zamknij()


def test_fill_password_dluga_etykieta_maskowana_przed_obcieciem(przegl, wejscie, monkeypatch, tmp_path):
    """Pozycja 21: etykieta długości 290 znaków zakończona hasłem z sejfu jest maskowana przed obcięciem [:300]."""
    st, _, _ = przegl
    monkeypatch.setattr(st, "sejf_hasel", tmp_path / "hasla")
    nr = otworz(st, "https://sklep.jarvo.test/rejestracja.html")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_password": {"login": "dluga@uczelnia.pl"}}]})
        assert not w["isError"], json.dumps(w, ensure_ascii=False)
        haslo = json.loads((tmp_path / "hasla" / "sklep.jarvo.test.json").read_text(encoding="utf-8"))["haslo"]
        js(st, nr, "var b=document.createElement('button'); b.textContent='x'.repeat(290)+document.forms[0].haslo.value;"
                   "document.body.appendChild(b)")
        migawka = json.dumps(k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": False}),
                             ensure_ascii=False)
        assert haslo not in migawka and haslo[:8] not in migawka
    finally:
        k.zamknij()


def test_fill_password_haslo_nie_wychodzi_tytulem_adresem_dialogiem_i_paczka(przegl, wejscie, monkeypatch, tmp_path):
    """Pozycja 5: hasło z sejfu zamaskowane w tytule, adresie, pasku, list_windows, paragonie, run_steps i dialogu."""
    from urllib.parse import quote
    st, _, _ = przegl
    monkeypatch.setattr(st, "sejf_hasel", tmp_path / "hasla")
    nr = otworz(st, "https://sklep.jarvo.test/rejestracja.html")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_password": {"login": "drogi@uczelnia.pl"}}]})
        assert not w["isError"], json.dumps(w, ensure_ascii=False)
        haslo = json.loads((tmp_path / "hasla" / "sklep.jarvo.test.json").read_text(encoding="utf-8"))["haslo"]
        zakodowane = {haslo, quote(haslo, safe=""), quote(haslo, safe="-_.!~*'()")}
        # tytuł, adres (query + hash) i przycisk zmieniający hash na hasło (paragon)
        js(st, nr, """(() => {
            const h = document.forms[0].haslo.value;
            document.title = 'Konto ' + h;
            history.replaceState(null, '', '/rejestracja.html?h=' + encodeURIComponent(h) + '#' + h);
            const b = document.createElement('button');
            b.id = 'btn-hash';
            b.type = 'button';
            b.textContent = 'Przejdz dalej';
            b.onclick = () => { location.hash = 'nowy=' + encodeURIComponent(h); };
            document.body.appendChild(b);
            const a = document.createElement('button');
            a.id = 'btn-alert';
            a.type = 'button';
            a.textContent = 'Pokaz komunikat';
            a.onclick = () => { setTimeout(() => alert('Haslo: ' + h), 0); };
            document.body.appendChild(a);
        })()""")
        odp_stan = json.dumps(k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": False}),
                              ensure_ascii=False)
        odp_okna = json.dumps(k.narzedzie("list_windows", {}), ensure_ascii=False)
        odp_paczka = json.dumps(k.narzedzie("run_steps", {
            "window_id": nr,
            "steps": [{"click": {"text": "Przejdz dalej"}}],
            "observe": {"include_screenshot": False},
        }), ensure_ascii=False)
        # dialog JS (alert) z hasłem
        k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "Pokaz komunikat"}}]})
        time.sleep(0.2)
        odp_dialog = json.dumps(k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": False}),
                                ensure_ascii=False)
        # zamknij alert, żeby nie blokował kolejnych testów
        k.narzedzie("run_steps", {"window_id": nr, "steps": [{"click": {"text": "OK"}}]})
        for nazwa, tekst in (("get_window_state", odp_stan), ("list_windows", odp_okna),
                             ("run_steps", odp_paczka), ("dialog", odp_dialog)):
            for wariant in zakodowane:
                assert wariant not in tekst, f"hasło wyciekło w {nazwa}"
    finally:
        k.zamknij()


def test_fill_password_haslo_nie_trafia_do_dziennika_decyzji(przegl, wejscie, monkeypatch, tmp_path):
    """Pozycja 16: kliknięcie przycisku z hasłem w etykiecie nie zapisuje hasła w dzienniku decyzji (także po
    obcięciu etykiety), a wrażliwy przycisk z hasłem w etykiecie nadal zostaje zatrzymany przez zasady."""
    st, _, _ = przegl
    monkeypatch.setattr(st, "sejf_hasel", tmp_path / "hasla")
    nr = otworz(st, "https://sklep.jarvo.test/rejestracja.html")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_password": {"login": "dziennik@uczelnia.pl"}}]})
        assert not w["isError"], json.dumps(w, ensure_ascii=False)
        haslo = json.loads((tmp_path / "hasla" / "sklep.jarvo.test.json").read_text(encoding="utf-8"))["haslo"]
        js(st, nr, """(() => {
            const h = document.forms[0].haslo.value;
            const b1 = document.createElement('button');
            b1.type = 'button';
            b1.textContent = 'Kontynuuj '.repeat(5) + h;
            document.body.appendChild(b1);
            const b2 = document.createElement('button');
            b2.type = 'button';
            b2.textContent = 'Zapłać ' + h;
            document.body.appendChild(b2);
        })()""")
        mig = k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": False})
        sid = mig["structuredContent"]["snapshot_id"]
        el1 = next(e for e in mig["structuredContent"]["elements"]
                   if e["role"] == "push button" and e["label"].startswith("Kontynuuj"))
        el2 = next(e for e in mig["structuredContent"]["elements"]
                   if e["role"] == "push button" and e["label"].startswith("Zapłać"))
        odp1 = k.narzedzie("click", {"window_id": nr, "element_token": f"{sid}:{el1['element_index']}"})
        assert not odp1["isError"], json.dumps(odp1, ensure_ascii=False)
        odp2 = k.narzedzie("click", {"window_id": nr, "element_token": f"{sid}:{el2['element_index']}"})
        assert odp2["isError"] and odp2["structuredContent"].get("rule") == "przycisk_wrazliwy"
        assert haslo not in json.dumps(odp2, ensure_ascii=False)
        wpisy = json.dumps(list(wejscie.dziennik.ostatnie), ensure_ascii=False)
        plik = wejscie.dziennik.sciezka.read_text(encoding="utf-8") if wejscie.dziennik.sciezka.is_file() else ""
        assert haslo not in wpisy and haslo[:8] not in wpisy
        assert haslo not in plik and haslo[:8] not in plik
    finally:
        k.zamknij()


def test_fill_password_zrzut_ekranu_zamazuje_ujawnione_pole(przegl, wejscie, monkeypatch, tmp_path):
    """Pozycja 1: po „pokaż hasło” prostokąt widocznego pola z hasłem z sejfu jest zamazany na zrzucie jednolitym
    kolorem (reszta obrazu bez zmian), a przy braku możliwości ustalenia prostokąta zrzut nie zawiera obrazu."""
    import base64
    import struct
    import zlib
    from komputer import sterownik_cdp as sc

    def _piksele(png: bytes) -> tuple[int, int, list[list[tuple[int, ...]]]]:
        i, idat, ihdr = 8, [], b""
        while i < len(png):
            dl = struct.unpack(">I", png[i:i + 4])[0]
            typ = png[i + 4:i + 8]
            dane = png[i + 8:i + 8 + dl]
            i += 12 + dl
            if typ == b"IHDR":
                ihdr = dane
            elif typ == b"IDAT":
                idat.append(dane)
        szer, wys, _, tk, _, _, _ = struct.unpack(">IIBBBBB", ihdr)
        bpp = 4 if tk == 6 else 3
        raw = zlib.decompress(b"".join(idat))
        krok = szer * bpp
        out = []
        for y in range(wys):
            assert raw[y * (1 + krok)] == 0
            w = raw[y * (1 + krok) + 1:(y + 1) * (1 + krok)]
            out.append([tuple(w[x * bpp:(x + 1) * bpp]) for x in range(szer)])
        return szer, wys, out

    st, _, _ = przegl
    monkeypatch.setattr(st, "sejf_hasel", tmp_path / "hasla")
    nr = otworz(st, "https://sklep.jarvo.test/rejestracja.html")
    k = Mcp(wejscie)
    try:
        w = k.narzedzie("run_steps", {"window_id": nr, "steps": [{"fill_password": {"login": "zrzut@uczelnia.pl"}}]})
        assert not w["isError"], json.dumps(w, ensure_ascii=False)
        # 1. Przed „pokaż hasło” (type=password): zwykły zrzut bez zamazania
        przed = k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": True})
        obr_przed = next(c for c in przed["content"] if c.get("type") == "image")
        # 2. Po „pokaż hasło” (type=text): oba pola z hasłem zamazane na obrazie jednolitym kolorem
        js(st, nr, "document.forms[0].haslo.type = 'text'; document.forms[0].powtorz.type = 'text'")
        rect = js(st, nr, "(() => { const r = document.forms[0].haslo.getBoundingClientRect();"
                          " return [r.left, r.top, r.width, r.height]; })()")
        po = k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": True})
        obr_po = next(c for c in po["content"] if c.get("type") == "image")
        assert obr_po["data"] != obr_przed["data"]
        skala = po["structuredContent"]["screenshot_scale"]
        szer, wys, px = _piksele(base64.b64decode(obr_po["data"]))
        cx = int((rect[0] + rect[2] / 2) * skala)
        cy = int((rect[1] + rect[3] / 2) * skala)
        x0 = max(0, int((rect[0] + 2) * skala))
        x1 = min(szer, int((rect[0] + rect[2] - 2) * skala))
        y0 = max(0, int((rect[1] + 2) * skala))
        y1 = min(wys, int((rect[1] + rect[3] - 2) * skala))
        oczek = sc.KOLOR_MASKI_HASLA if len(px[cy][cx]) == 3 else (*sc.KOLOR_MASKI_HASLA, 255)
        for y in range(y0, y1):
            for x in range(x0, x1):
                assert px[y][x] == oczek
        # piksel poza polem (lewy górny róg tła) nie jest kolorem maski
        assert px[1][1] != oczek
        # 3. get_desktop_state również zamazuje pole
        desk = k.narzedzie("get_desktop_state", {"window_id": nr})
        obr_desk = next(c for c in desk["content"] if c.get("type") == "image")
        _, _, px_d = _piksele(base64.b64decode(obr_desk["data"]))
        assert px_d[cy][cx] == oczek
        # 4. Gdy prostokąta nie da się ustalić: brak obrazu i jedno zdanie powodu
        monkeypatch.setattr(st, "_pola_z_jawnym_haslem", lambda _o: ([], True))
        bez_obr = k.narzedzie("get_window_state", {"window_id": nr, "include_screenshot": True})
        assert not any(c.get("type") == "image" for c in bez_obr["content"])
        assert bez_obr["structuredContent"].get("screenshot_error") == sc.POWOD_ZRZUTU_HASLA
        assert sc.POWOD_ZRZUTU_HASLA in bez_obr["content"][0]["text"]
    finally:
        k.zamknij()

"""Przypadki zachowania skryptu ostrozna.py (ostrożna przeglądarka).

Każdy przypadek to `(etykieta, argv bez nazwy programu, pliki w bieżącym katalogu, stdin)`.
Bez sieci zewnętrznej i bez ekranu: adresy są literałami IP albo odrzucanymi nazwami, stan i
paczka Camoufox są syntetycznymi plikami, a przeglądarkę w przypadkach z treścią udają:
- pakiet `camoufox` w katalogu użytkownika Pythona (`home/.local/lib/pythonX.Y/site-packages/camoufox`),
- atrapa Chrome w `bin/google-chrome-stable` mówiąca przez lokalny CDP (WebSocket na 127.0.0.1)
  i czytająca te same `strony.json` co atrapa pakietu.
Przypadki z limitem i złym adresem mają w `bin/` skrypt, który zapisałby ślad, gdyby przeglądarka
została uruchomiona.
"""

from __future__ import annotations

import json
import os
import platform
import sys
from pathlib import Path

NOW = 1797854400.0  # stały zegar próby (rust/zgodnosc/zegar.c)
DOMENA = "93.184.215.14"
URL = f"https://{DOMENA}/"
TRESC = (
    "<html><head><title>Kontakt | Firma</title>"
    "<style>body { color: red; }</style>"
    "<script>console.log('nie pokazuj');</script></head>"
    "<body><h1>Kontakt</h1><p>Oferta&nbsp;firmy &amp; więcej.\n\n\n  Nowa linia.</p>"
    "<template><b>ukryte</b></template>"
    "<p>Napisz: <a href='mailto:biuro@firma.pl'>biuro@firma.pl</a></p></body></html>"
)

FAKE_INIT = """class DefaultAddons:
    UBO = "ubo"
"""

FAKE_SYNC_API = r'''import json
import re


class Resp:
    def __init__(self, status, text="", nawigacja=True, frame="main"):
        self.status = status
        self._text = text
        self.frame = frame
        self.request = type("R", (), {"is_navigation_request": lambda self: nawigacja})()

    def text(self):
        return self._text


class Strona:
    def __init__(self):
        with open("strony.json", encoding="utf-8") as f:
            dane = json.load(f)
        self.robots = dane.get("robots", {"status": 200, "text": "User-agent: *\nAllow: /\n"})
        self.strony = dane.get("pages", {})
        self.blad = dane.get("blad")
        self.main_frame = "main"
        self.url = ""
        self._stan = ("", "")
        self._sluchacze = []
        self._po = None
        self._haslo = False

    def on(self, zdarzenie, cb):
        self._sluchacze.append(cb)

    def goto(self, url, **kw):
        if self.blad:
            raise Exception(f"page.goto: {self.blad} at {url}")
        self.url = url
        if url.endswith("/robots.txt"):
            return Resp(self.robots.get("status", 200), self.robots.get("text", ""))
        p = self.strony.get(url)
        if p is None:
            raise Exception(f"page.goto: net::ERR_NAME_NOT_RESOLVED at {url}")
        self._stan = (p.get("title", ""), p.get("html", ""))
        self._haslo = bool(p.get("haslo", False))
        self._po = p.get("po_czekaniu")
        return Resp(p.get("status", 200))

    def wait_for_load_state(self, *a, **kw):
        pass

    def wait_for_timeout(self, ms):
        if self._po:
            p = self._po
            self._po = None
            self._stan = (p.get("title", ""), p.get("html", ""))
            self._haslo = bool(p.get("haslo", False))
            for cb in self._sluchacze:
                cb(Resp(p.get("status", 200)))

    def title(self):
        return self._stan[0]

    def content(self):
        return self._stan[1]

    def inner_text(self, sel, timeout=0):
        return re.sub(r"<[^>]+>", " ", self._stan[1])

    def locator(self, sel):
        ma = self._haslo
        return type("L", (), {"count": lambda _self: 1 if ma else 0})()

    def screenshot(self, path, full_page):
        with open(path, "wb") as f:
            f.write(b"\x89PNG")


class Camoufox:
    def __init__(self, **kw):
        pass

    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False

    def new_page(self):
        return Strona()
'''

MOCK_CHROME = r'''import base64
import hashlib
import json
import os
import re
import select
import socket
import struct
import sys
import time

GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"


def wyslij(conn, tekst):
    dane = tekst.encode("utf-8")
    naglowek = bytearray([0x81])
    n = len(dane)
    if n < 126:
        naglowek.append(n)
    elif n <= 0xFFFF:
        naglowek.append(126)
        naglowek.extend(struct.pack(">H", n))
    else:
        naglowek.append(127)
        naglowek.extend(struct.pack(">Q", n))
    conn.sendall(bytes(naglowek) + dane)


def ramka_z_bufora(bufor):
    if len(bufor) < 2:
        return None
    b0, b1 = bufor[0], bufor[1]
    fin = bool(b0 & 0x80)
    opcode = b0 & 0x0F
    mask = bool(b1 & 0x80)
    dl = b1 & 0x7F
    poz = 2
    if dl == 126:
        if len(bufor) < 4:
            return None
        dl = struct.unpack(">H", bufor[2:4])[0]
        poz = 4
    elif dl == 127:
        if len(bufor) < 10:
            return None
        dl = struct.unpack(">Q", bufor[2:10])[0]
        poz = 10
    klucz = None
    if mask:
        if len(bufor) < poz + 4:
            return None
        klucz = bufor[poz:poz + 4]
        poz += 4
    if len(bufor) < poz + dl:
        return None
    dane = bytearray(bufor[poz:poz + dl])
    if klucz:
        for i in range(len(dane)):
            dane[i] ^= klucz[i % 4]
    return fin, opcode, bytes(dane), bufor[poz + dl:]


def main():
    profil = ""
    for a in sys.argv[1:]:
        if a.startswith("--user-data-dir="):
            profil = a.split("=", 1)[1]
    try:
        with open("strony.json", encoding="utf-8") as f:
            dane = json.load(f)
    except Exception:
        dane = {}
    strony = dane.get("pages", {})
    robots = dane.get("robots", {"status": 200, "text": "User-agent: *\nAllow: /\n"})
    blad_naw = dane.get("blad")
    stan = {"url": "about:blank", "status": None, "title": "", "html": "", "text": "", "haslo": False, "body": ""}
    timer = None
    licznik = 0

    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", 0))
    srv.listen(5)
    port = srv.getsockname()[1]
    if profil:
        os.makedirs(profil, exist_ok=True)
        with open(os.path.join(profil, "DevToolsActivePort"), "w", encoding="utf-8") as f:
            f.write(f"{port}\n/devtools/page/1\n")

    def odpowiedz(id_, result):
        return json.dumps({"id": id_, "result": result})

    def zdarzenie(method, params):
        return json.dumps({"method": method, "params": params})

    def obsluz(msg):
        nonlocal stan, timer, licznik
        id_ = msg.get("id")
        method = msg.get("method")
        params = msg.get("params") or {}
        if method in ("Page.enable", "Network.enable", "Runtime.enable", "Page.setLifecycleEventsEnabled"):
            return [odpowiedz(id_, {})]
        if method == "Page.getFrameTree":
            return [odpowiedz(id_, {"frameTree": {"frame": {"id": "main", "loaderId": "L1", "url": stan["url"]}}})]
        if method == "Page.navigate":
            url = params.get("url", "")
            if blad_naw:
                return [odpowiedz(id_, {"frameId": "main", "loaderId": "L1", "errorText": blad_naw})]
            if url.endswith("/robots.txt"):
                status = robots.get("status", 200)
                tekst = robots.get("text", "")
                title = ""
                html = tekst
                haslo = False
                po = None
                body = tekst
            else:
                p = strony.get(url)
                if p is None:
                    return [odpowiedz(id_, {"frameId": "main", "loaderId": "L1", "errorText": "net::ERR_NAME_NOT_RESOLVED"})]
                status = p.get("status", 200)
                title = p.get("title", "")
                html = p.get("html", "")
                haslo = bool(p.get("haslo", False))
                po = p.get("po_czekaniu")
                tekst = re.sub(r"<[^>]+>", " ", html)
                body = html
            licznik += 1
            rid = f"req{licznik}"
            stan = {"url": url, "status": status, "title": title, "html": html, "text": tekst, "haslo": haslo, "body": body}
            wynik = [
                odpowiedz(id_, {"frameId": "main", "loaderId": "L1"}),
                zdarzenie("Network.responseReceived", {
                    "requestId": rid, "loaderId": "L1", "frameId": "main", "type": "Document",
                    "response": {"status": status, "url": url},
                }),
                zdarzenie("Network.loadingFinished", {"requestId": rid}),
                zdarzenie("Page.loadEventFired", {"timestamp": 0}),
                zdarzenie("Page.domContentEventFired", {"timestamp": 0}),
                zdarzenie("Page.frameNavigated", {"frame": {"id": "main", "loaderId": "L1", "url": url}}),
            ]
            if po:
                nowy = dict(stan)
                nowy["status"] = po.get("status", 200)
                nowy["title"] = po.get("title", "")
                nowy["html"] = po.get("html", "")
                nowy["haslo"] = bool(po.get("haslo", False))
                nowy["text"] = re.sub(r"<[^>]+>", " ", nowy["html"])
                nowy["body"] = nowy["html"]
                zdarzenia_po = [
                    zdarzenie("Network.responseReceived", {
                        "requestId": rid, "loaderId": "L1", "frameId": "main", "type": "Document",
                        "response": {"status": nowy["status"], "url": url},
                    }),
                    zdarzenie("Page.loadEventFired", {"timestamp": 0}),
                ]
                timer = (time.monotonic() + 0.02, nowy, zdarzenia_po)
            return wynik
        if method == "Network.getResponseBody":
            return [odpowiedz(id_, {"body": stan["body"], "base64Encoded": False})]
        if method == "Runtime.evaluate":
            expr = params.get("expression", "")
            if "document.title" in expr:
                val, typ = stan["title"], "string"
            elif "outerHTML" in expr:
                val, typ = stan["html"], "string"
            elif "innerText" in expr:
                val, typ = stan["text"], "string"
            elif "input[type=password]" in expr:
                val, typ = bool(stan["haslo"]), "boolean"
            elif "location.href" in expr:
                val, typ = stan["url"], "string"
            else:
                val, typ = None, "undefined"
            res = {"type": typ}
            if val is not None:
                res["value"] = val
            return [odpowiedz(id_, {"result": res})]
        if method == "Page.getLayoutMetrics":
            return [odpowiedz(id_, {"cssContentSize": {"width": 800, "height": 600}})]
        if method == "Page.captureScreenshot":
            return [odpowiedz(id_, {"data": base64.b64encode(b"\x89PNG").decode("ascii")})]
        if method == "Browser.close":
            return [odpowiedz(id_, {})]
        if id_ is not None:
            return [odpowiedz(id_, {})]
        return []

    def obsluz_ws(conn, bufor):
        nonlocal stan, timer
        while True:
            if timer is not None and time.monotonic() >= timer[0]:
                nowy, zdarzenia = timer[1], timer[2]
                timer = None
                stan.update(nowy)
                for z in zdarzenia:
                    wyslij(conn, z)
            while True:
                ramka = ramka_z_bufora(bufor)
                if ramka is None:
                    break
                fin, opcode, dane, bufor = ramka
                if opcode == 8:
                    return
                if opcode == 9:
                    conn.sendall(bytes([0x8A, len(dane)]) + dane)
                    continue
                if opcode != 1:
                    continue
                try:
                    msg = json.loads(dane.decode("utf-8"))
                except Exception:
                    continue
                for tekst in obsluz(msg):
                    wyslij(conn, tekst)
            czekaj = 0.05
            if timer is not None:
                czekaj = max(0.0, min(czekaj, timer[0] - time.monotonic()))
            gotowe, _, _ = select.select([conn], [], [], czekaj)
            if gotowe:
                try:
                    kawal = conn.recv(65536)
                except Exception:
                    return
                if not kawal:
                    return
                bufor += kawal

    while True:
        try:
            conn, _ = srv.accept()
        except KeyboardInterrupt:
            break
        conn.settimeout(5)
        bufor = b""
        try:
            while b"\r\n\r\n" not in bufor:
                kawal = conn.recv(4096)
                if not kawal:
                    break
                bufor += kawal
            if not bufor:
                conn.close()
                continue
            naglowek = bufor.split(b"\r\n\r\n", 1)[0].decode("latin-1")
            linie = naglowek.split("\r\n")
            czesci = linie[0].split(" ")
            sciezka = czesci[1] if len(czesci) > 1 else "/"
            nag = {}
            for l in linie[1:]:
                if ":" in l:
                    k, v = l.split(":", 1)
                    nag[k.strip().lower()] = v.strip()
            if nag.get("upgrade", "").lower() == "websocket":
                klucz = nag.get("sec-websocket-key", "")
                accept = base64.b64encode(hashlib.sha1((klucz + GUID).encode("ascii")).digest()).decode("ascii")
                conn.sendall((
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                    f"Sec-WebSocket-Accept: {accept}\r\n\r\n"
                ).encode("ascii"))
                reszta = bufor.split(b"\r\n\r\n", 1)[1]
                obsluz_ws(conn, reszta)
                try:
                    conn.close()
                except Exception:
                    pass
                continue
            if sciezka.startswith("/json/list") or sciezka == "/json":
                cialo = json.dumps([{
                    "id": "1", "type": "page", "url": "about:blank",
                    "webSocketDebuggerUrl": f"ws://127.0.0.1:{port}/devtools/page/1",
                }])
            elif sciezka.startswith("/json/new"):
                cialo = json.dumps({
                    "id": "1", "type": "page", "url": "about:blank",
                    "webSocketDebuggerUrl": f"ws://127.0.0.1:{port}/devtools/page/1",
                })
            elif sciezka.startswith("/json/version"):
                cialo = json.dumps({"Browser": "Chrome/0", "webSocketDebuggerUrl": f"ws://127.0.0.1:{port}/devtools/browser/1"})
            else:
                cialo = "{}"
            dane_c = cialo.encode("utf-8")
            conn.sendall((
                f"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {len(dane_c)}\r\n"
                "Connection: close\r\n\r\n"
            ).encode("ascii") + dane_c)
            conn.close()
        except Exception:
            try:
                conn.close()
            except Exception:
                pass


if __name__ == "__main__":
    main()
'''


def _json(wartosc) -> bytes:
    return json.dumps(wartosc, ensure_ascii=False).encode("utf-8")


def _oracle_root() -> Path:
    f = sys._getframe()
    while f is not None:
        skrypty = f.f_locals.get("skrypty")
        if isinstance(skrypty, dict) and "ostrozna" in skrypty:
            return Path(skrypty["ostrozna"]).resolve().parents[4]
        f = f.f_back
    env = os.environ.get("JARVO_REPO")
    if env:
        return Path(env)
    return Path(__file__).resolve().parents[2]


def _paczka_info():
    if not sys.platform.startswith("linux"):
        return None
    root = _oracle_root()
    plik = root / "vendor" / "natywne.lock.json"
    if not plik.is_file():
        return None
    try:
        dane = json.loads(plik.read_text(encoding="utf-8"))
        c = dane["narzedzia"]["camoufox"]
        wersja = c["wersja"]
        maszyna = (platform.machine() or "").lower()
        arm = maszyna in ("arm64", "aarch64", "armv8", "armv8l") or maszyna.startswith("arm64")
        plat = "linux-arm64" if arm else "linux-x64"
        p = c["pliki"][plat]
        sha = p["sha256"]
        exe_tmpl = (p.get("env") or {}).get("JARVO_CAMOUFOX") or "{katalog}/camoucat-bin"
    except Exception:
        return None
    katalog = f"root/program/narzedzia/camoufox/{wersja}"
    return wersja, sha, katalog, exe_tmpl.replace("{katalog}", katalog)


def _paczka_pliki():
    info = _paczka_info()
    if info is None:
        return None
    wersja, sha, katalog, exe = info
    return {
        "root/program/current.json": b"{}",
        f"{katalog}/.jarvo-suma": (sha + "\n").encode("utf-8"),
        exe: b"#!/bin/sh\nexit 0\n",
        f"{katalog}/application.ini": f"[App]\nVendor=Camoufox\nVersion={wersja}\n".encode("utf-8"),
        f"{katalog}/properties.json": b"[]",
        f"{katalog}/fontconfig/linux/fonts.conf": b"<fontconfig/>",
        f"{katalog}/fonts/groups.json": b'{"readBy": {"lin": ["L"]}}',
        f"{katalog}/fonts/L": b"x",
    }


def _fake_camoufox():
    wersja_py = f"python{sys.version_info.major}.{sys.version_info.minor}"
    base = f"home/.local/lib/{wersja_py}/site-packages/camoufox"
    return {
        f"{base}/__init__.py": FAKE_INIT.encode("utf-8"),
        f"{base}/sync_api.py": FAKE_SYNC_API.encode("utf-8"),
    }


def _mock_chrome() -> bytes:
    return (f"#!{sys.executable}\n" + MOCK_CHROME).encode("utf-8")


def _paczka_sprawdz():
    return _paczka_pliki()


def _sprawdz_pliki_cwd():
    return {
        "fontconfig/linux/fonts.conf": b"<fontconfig/>",
        "fonts/groups.json": b"{}",
        "fonts/L": b"x",
        "properties.json": b"[]",
    }


def _strony(robots=None, pages=None, blad=None):
    dane = {
        "robots": robots if robots is not None else {"status": 200, "text": "User-agent: *\nAllow: /\n"},
        "pages": pages if pages is not None else {
            URL: {"status": 200, "title": "Kontakt | Firma", "html": TRESC},
        },
    }
    if blad is not None:
        dane["blad"] = blad
    return _json(dane)


def _browser_pliki(strony, extra=None):
    paczka = _paczka_pliki()
    if paczka is None:
        return None
    pliki = {}
    wersja_py = f"python{sys.version_info.major}.{sys.version_info.minor}"
    pliki.update(_fake_camoufox())
    pliki.update(paczka)
    pliki[f"home/.local/lib/{wersja_py}/site-packages/trafilatura.py"] = (
        b"def extract(*args, **kwargs):\n    return None\n"
    )
    pliki["bin/google-chrome-stable"] = _mock_chrome()
    pliki["strony.json"] = strony
    if extra:
        pliki.update(extra)
    return pliki


def _sprawdz_paczki():
    paczka = _paczka_pliki()
    if paczka is None:
        return
    fake = _fake_camoufox()
    yield ("ostrozna: sprawdz jeszcze_niepobrany", ["--sprawdz"], {**fake, "root/program/current.json": b"{}"}, b"")
    yield ("ostrozna: sprawdz gotowy", ["--sprawdz"], {**fake, **paczka}, b"")
    bez_exe = dict(paczka)
    for k in list(bez_exe):
        if k.endswith("/camoucat-bin"):
            del bez_exe[k]
    yield ("ostrozna: sprawdz bez_binarki", ["--sprawdz"], {**fake, **bez_exe}, b"")
    bez_groups = dict(paczka)
    for k in list(bez_groups):
        if k.endswith("/fonts/groups.json"):
            del bez_groups[k]
    yield ("ostrozna: sprawdz brak_groups", ["--sprawdz"], {**fake, **bez_groups}, b"")
    yield ("ostrozna: sprawdz bez_pakietu", ["--sprawdz"], paczka, b"")


def _browser_cases():
    paczka_info = _paczka_pliki()
    if paczka_info is None:
        return
    fake = _fake_camoufox()
    bez_ini = {**fake, **paczka_info}
    for k in list(bez_ini):
        if k.endswith("/application.ini"):
            del bez_ini[k]
    yield ("ostrozna: brak_application_ini", [URL], bez_ini, b"")
    bez_wersji = {**fake, **paczka_info}
    for k in list(bez_wersji):
        if k.endswith("/application.ini"):
            bez_wersji[k] = b"[App]\nVendor=Camoufox\nVersion=brak\n"
    yield ("ostrozna: application_ini_bez_wersji", [URL], bez_wersji, b"")
    base = _browser_pliki(_strony())
    if base is not None:
        yield ("ostrozna: markdown", [URL], base, b"")
        yield ("ostrozna: html_plik_json", [URL, "--html", "-o", "out/strona.html", "--json"], base, b"")
        yield ("ostrozna: json_max", [URL, "--json", "--max-znakow", "20"], base, b"")
        yield ("ostrozna: tekst_max", [URL, "--max-znakow", "20"], base, b"")
        yield ("ostrozna: tekst_max_ujemny", [URL, "--max-znakow", "-5"], base, b"")
        yield ("ostrozna: zrzut", [URL, "--zrzut", "out/a.png"], base, b"")
        yield ("ostrozna: zrzut_json", [URL, "--zrzut", "out/a.png", "--json"], base, b"")
        yield ("ostrozna: wyjscie", [URL, "-o", "wynik.md"], base, b"")
        yield ("ostrozna: markdown_explicit", [URL, "--markdown"], base, b"")

    robots_deny = _browser_pliki(_strony(robots={"status": 200, "text": "User-agent: *\nDisallow: /\n"}))
    yield ("ostrozna: robots_zakaz", [URL], robots_deny, b"")
    yield ("ostrozna: robots_zakaz_json", [URL, "--json"], robots_deny, b"")
    robots_kontakt = _browser_pliki(_strony(
        robots={"status": 200, "text": "User-agent: *\nDisallow: /kontakt\n"},
        pages={f"https://{DOMENA}/kontakt": {"status": 200, "title": "Kontakt", "html": TRESC}},
    ))
    yield ("ostrozna: robots_kontakt_zakaz", [f"https://{DOMENA}/kontakt"], robots_kontakt, b"")
    robots_jarvo = _browser_pliki(_strony(robots={"status": 200, "text": "User-agent: jarvo\nDisallow: /\n"}))
    yield ("ostrozna: robots_jarvo_zakaz", [URL], robots_jarvo, b"")
    robots_403 = _browser_pliki(_strony(robots={"status": 403, "text": ""}))
    yield ("ostrozna: robots_403", [URL], robots_403, b"")
    robots_404 = _browser_pliki(_strony(robots={"status": 404, "text": ""}))
    yield ("ostrozna: robots_404", [URL], robots_404, b"")
    robots_html = _browser_pliki(_strony(robots={"status": 200, "text": "<!DOCTYPE html><title>x</title>"}))
    yield ("ostrozna: robots_html", [URL], robots_html, b"")
    robots_znacznik = _browser_pliki(_strony(robots={"status": 200, "text": "cf-chl"}))
    yield ("ostrozna: robots_znacznik", [URL], robots_znacznik, b"")

    strona_429 = _browser_pliki(_strony(pages={URL: {"status": 429, "title": "Too Many Requests", "html": ""}}))
    yield ("ostrozna: strona_429", [URL], strona_429, b"")
    yield ("ostrozna: strona_429_json", [URL, "--json"], strona_429, b"")
    strona_404 = _browser_pliki(_strony(pages={URL: {"status": 404, "title": "Nie znaleziono", "html": "<p>404</p>"}}))
    yield ("ostrozna: strona_404", [URL], strona_404, b"")
    logowanie = _browser_pliki(_strony(pages={
        URL: {"status": 200, "title": "Zaloguj się", "html": "<form><input type=password></form>", "haslo": True},
    }))
    yield ("ostrozna: logowanie", [URL], logowanie, b"")
    brak_strony = _browser_pliki(_strony(pages={}))
    yield ("ostrozna: blad_nawigacji", [URL], brak_strony, b"")
    blad_ogolny = _browser_pliki(_strony(blad="net::ERR_FAILED"))
    yield ("ostrozna: blad_ogolny", [URL], blad_ogolny, b"")
    strona_500 = _browser_pliki(_strony(pages={
        URL: {"status": 500, "title": "Błąd", "html": "<p>błąd serwera</p>"},
    }))
    yield ("ostrozna: strona_500", [URL], strona_500, b"")

    paczka = _paczka_pliki()
    if paczka is not None:
        # atrapa procesu w bin/ nie może zostać uruchomiona przed walidacją adresu ani limitem
        marker = {"bin/google-chrome-stable": b"#!/bin/sh\nprintf x > chrome-uruchomiona\n"}
        yield (
            "ostrozna: zly_adres_bez_procesu",
            ["http://localhost/"],
            {**fake, **paczka, **marker},
            b"",
        )
        limit_pliki = _json({DOMENA: [NOW - 10.0] * 30})
        yield (
            "ostrozna: limit_bez_procesu",
            [URL],
            {
                **fake,
                **paczka,
                **marker,
                "home/.cache/jarvo-ostrozna/domeny.json": limit_pliki,
            },
            b"",
        )
        yield (
            "ostrozna: sprawdz_bez_procesu",
            ["--sprawdz"],
            {**fake, **paczka, **marker},
            b"",
        )


def przypadki(kat: Path):
    # ------------------------------------------------------------ argparse, pomoc, błędy
    yield ("ostrozna: help", ["--help"], {}, b"")
    yield ("ostrozna: krotka_pomoc", ["-h"], {}, b"")
    yield ("ostrozna: no_args", [], {}, b"")
    yield ("ostrozna: zla_opcja", ["--zly"], {}, b"")
    yield ("ostrozna: opcje_wykluczajace", ["--markdown", "--html", URL], {}, b"")
    yield ("ostrozna: zrzut_z_html", ["--html", "--zrzut", "a.png", URL], {}, b"")
    yield ("ostrozna: zrzut_bez_wartosci", ["--zrzut"], {}, b"")
    yield ("ostrozna: wyjscie_bez_wartosci", ["-o"], {}, b"")
    yield ("ostrozna: zly_int", ["--max-znakow", "x", URL], {}, b"")
    yield ("ostrozna: int_z_podkreslnikiem", ["--max-znakow", "1_0", "http://localhost/"], {}, b"")
    yield ("ostrozna: help_z_wartoscia", ["-h=x"], {}, b"")
    yield ("ostrozna: html_z_wartoscia", ["--html=x"], {}, b"")
    yield ("ostrozna: podwojny_markdown", ["--markdown", "--markdown"], {}, b"")
    yield ("ostrozna: podwojny_sprawdz", ["--sprawdz", "--sprawdz"], {}, b"")
    yield ("ostrozna: sprawdz_z_adresem", ["--sprawdz", "http://localhost/"], {}, b"")
    yield ("ostrozna: json_bez_adresu", ["--json"], {}, b"")
    yield ("ostrozna: max_bez_adresu", ["--max-znakow", "5"], {}, b"")

    # ------------------------------------------------------------ adresy: odrzucone i przyjęte
    zle = [
        "http://localhost/",
        "http://localhost:9119/",
        "http://a.localhost/",
        "http://a.local/",
        "http://a.internal/",
        "http://a.lan/",
        "http://127.0.0.1/",
        "http://10.0.0.5/",
        "http://169.254.169.254/",
        "http://172.16.0.1/",
        "http://192.168.1.1/",
        "http://0.0.0.0/",
        "http://100.64.0.1/",
        "http://192.0.0.11/",
        "http://198.18.0.1/",
        "http://[::1]/",
        "http://[fc00::1]/",
        "http://[fe80::1]/",
        "http://[2001:db8::1]/",
        "ftp://93.184.215.14/",
        "file:///etc/passwd",
        "mailto://93.184.215.14/",
        "http://",
        "https://user:haslo@93.184.215.14/",
        "https://user@93.184.215.14/",
        "https://:pass@93.184.215.14/",
        "https://[::1",
        "https://a]b/",
        "https://[127.0.0.1]/",
        "https://[zz]/",
        "https://[::1]x/",
    ]
    for i, url in enumerate(zle):
        yield (f"ostrozna: zly_adres_{i}", [url], {}, b"")

    dobre = [
        "https://93.184.215.14/",
        "https://93.184.215.14",
        "93.184.215.14",
        "93.184.215.14/kontakt",
        "  https://93.184.215.14/  ",
        "HTTPS://93.184.215.14/",
        "https://93.184.215.14:abc/",
        "https://@93.184.215.14/",
        "http://224.0.0.1/",
        "http://[2001:4860:4860::8888]/",
    ]
    for i, url in enumerate(dobre):
        yield (f"ostrozna: dobry_adres_{i}", [url], {}, b"")

    # ------------------------------------------------------------ stan, blokada, odstęp, limit
    stan = "home/.cache/jarvo-ostrozna/domeny.json"
    yield (
        "ostrozna: limit_30",
        [URL],
        {stan: _json({DOMENA: [NOW - 1.0] * 30})},
        b"",
    )
    yield (
        "ostrozna: limit_inna_domena",
        [URL],
        {stan: _json({"inna.pl": [NOW - 1.0] * 30, DOMENA: [NOW - 30.0]})},
        b"",
    )
    yield (
        "ostrozna: rezerwuj_dopisuje",
        [URL],
        {stan: _json({DOMENA: [NOW - 25.0, NOW - 20.0]})},
        b"",
    )
    yield (
        "ostrozna: rezerwuj_stare_wypadaja",
        [URL],
        {stan: _json({DOMENA: [NOW - 86400.0, NOW - 90000.0]})},
        b"",
    )
    yield (
        "ostrozna: rezerwuj_zly_json",
        [URL],
        {stan: b"{"},
        b"",
    )
    yield (
        "ostrozna: rezerwuj_pusta_lista",
        [URL],
        {stan: b"[]"},
        b"",
    )
    yield (
        "ostrozna: rezerwuj_zly_typ_wizyty",
        [URL],
        {stan: _json({DOMENA: ["x"]})},
        b"",
    )
    yield (
        "ostrozna: rezerwuj_inne_klucze",
        [URL],
        {stan: _json({"inna.pl": "x", DOMENA: []})},
        b"",
    )
    yield (
        "ostrozna: rezerwuj_klucz_nielista",
        [URL],
        {stan: _json({"inna.pl": [], DOMENA: [NOW - 30.0]})},
        b"",
    )
    yield (
        "ostrozna: blokada_to_katalog",
        [URL],
        {"home/.cache/jarvo-ostrozna/przegladarka.lock/x": b"x"},
        b"",
    )
    yield (
        "ostrozna: stan_to_plik",
        [URL],
        {"home/.cache/jarvo-ostrozna": b"x"},
        b"",
    )
    yield (
        "ostrozna: lock_nadpisany",
        [URL],
        {"home/.cache/jarvo-ostrozna/przegladarka.lock": b"stara tresc"},
        b"",
    )

    # ------------------------------------------------------------ --sprawdz i syntetyczne pliki
    yield ("ostrozna: sprawdz_domyslny", ["--sprawdz"], {}, b"")
    yield ("ostrozna: sprawdz_pliki_cwd", ["--sprawdz"], _sprawdz_pliki_cwd(), b"")
    yield ("ostrozna: sprawdz_fake_pakiet", ["--sprawdz"], _fake_camoufox(), b"")
    yield ("ostrozna: sprawdz_fake_pakiet_cwd", ["--sprawdz"], {**_fake_camoufox(), **_sprawdz_pliki_cwd()}, b"")
    yield from _sprawdz_paczki()

    # ------------------------------------------------------------ przeglądarka (atrapy) i robotparser
    yield from _browser_cases()

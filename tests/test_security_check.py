"""security_check.py: próby `atak` na dwóch lokalnych aplikacjach (dziurawej i poprawnej), klucze w JS strony,
zależności z rejestru (podstawiony, bez sieci)."""
import base64
import datetime as dt
import json
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "profiles" / "jarvo-web" / "scripts"))

from skrypty_cli import skrypt  # noqa: E402

KLUCZ = "sk_live_" + "Q7w" * 8                     # sklejony, żeby skanery repo nie widziały klucza w pliku


def jwt(rola: str) -> str:
    b = lambda d: base64.urlsafe_b64encode(json.dumps(d).encode()).decode().rstrip("=")
    return f"{b({'alg': 'HS256', 'typ': 'JWT'})}.{b({'iss': 'supabase', 'role': rola, 'ref': 'abcdefghijklmnop'})}.{'s' * 43}"


def aplikacja(dziurawa: bool):
    stan = {"proby": 0, "sesje": {"A", "B"}}

    class H(BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def odp(self, kod, tresc=b"", typ="application/json", **nag):
            self.send_response(kod)
            self.send_header("Content-Type", typ)
            for k, v in nag.items():
                self.send_header(k.replace("_", "-"), v)
            self.end_headers()
            self.wfile.write(tresc)

        def sesja(self):
            c = self.headers.get("Cookie", "")
            s = c.partition("sid=")[2] or None
            return s if s in stan["sesje"] else None

        def do_GET(self):
            p = self.path
            if p == "/":
                cache = ({"Set_Cookie": "sid=gosc; Path=/", "Cache_Control": "public, max-age=300"} if dziurawa
                         else {"Set_Cookie": "sid=gosc; Path=/; Secure; HttpOnly; SameSite=Lax", "Cache_Control": "private, no-store"})
                return self.odp(200, b'<html><script src="/assets/app.js"></script><script src="https://cdn.obca.pl/x.js">'
                                     b'</script></html>', "text/html", **cache)
            if p == "/assets/app.js":
                js = f'const a="{jwt("anon")}";' + (f'const s="{KLUCZ}";const r="{jwt("service_role")}";' if dziurawa else "")
                js += "\n//# sourceMappingURL=app.js.map" if dziurawa else ""
                return self.odp(200, js.encode(), "application/javascript")
            if p == "/assets/app.js.map" and dziurawa:
                mapa = {"version": 3, "sources": ["webpack://app/./src/lib/platnosci.ts", "webpack://app/./node_modules/react/index.js"],
                        "sourcesContent": [f'// TODO usunąć\nconst klucz = "{KLUCZ}";', "module.exports = {}"], "mappings": "AAAA"}
                return self.odp(200, json.dumps(mapa).encode())
            if p == "/api/admin":
                return self.odp(200, b'{"users":[]}') if dziurawa or self.sesja() else self.odp(401)
            if p == "/api/orders/1":
                s = self.sesja()
                if dziurawa or s == "A":
                    return self.odp(200, b'{"id":1,"owner":"A","adres":"ul. Tajna 1"}',
                                    Cache_Control="public, s-maxage=60" if dziurawa else "private, no-store")
                return self.odp(404 if s else 401)
            if p == "/uploads/obrazek.jpg":
                return self.odp(200, b"<html>x</html>", "text/html")
            if p == "/api/search":
                stan["proby"] += 1
                return self.odp(429 if not dziurawa and stan["proby"] > 5 else 200, b"[]")
            return self.odp(200, b"<html>SPA</html>", "text/html")          # SPA: każda nieznana ścieżka to index

        def do_POST(self):
            self.rfile.read(int(self.headers.get("Content-Length") or 0))
            if self.path == "/api/login":
                stan["proby"] += 1
                return self.odp(429 if not dziurawa and stan["proby"] > 5 else 401, b"{}", Retry_After="60")
            if self.path == "/api/upload":
                return self.odp(200, b'{"url":"/uploads/obrazek.jpg"}') if dziurawa else self.odp(415)
            if self.path == "/api/logout":
                if not dziurawa:
                    stan["sesje"].discard(self.sesja())
                return self.odp(204)
            return self.odp(404)

    srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, f"http://127.0.0.1:{srv.server_address[1]}"


ARGS = ["--chronione", "/api/admin", "/panel", "--sesja-a", "Cookie: sid=A", "--sesja-b", "Cookie: sid=B",
        "--zasob-a", "/api/orders/1", "--logowanie", "/api/login", "--upload", "/api/upload:plik", "--wyloguj", "/api/logout"]


def test_atak_finds_holes_in_vulnerable_app():
    srv, base = aplikacja(dziurawa=True)
    try:
        txt = skrypt("security_check", "atak", base, *ARGS, "--json", kod=1)
    finally:
        srv.shutdown()
    out = json.loads(txt)
    co = " | ".join(x["co"] for x in out["ustalenia"])
    assert "/api/admin odpowiada bez logowania" in co
    assert "konto B czyta zasób konta A" in co and "dostępny bez logowania" in co
    assert "logowanie bez limitu prób" in co
    assert "serwuje go jako stronę" in co and any(x["waga"] == "KRYTYCZNE" for x in out["ustalenia"])
    assert "stara sesja działa po wylogowaniu" in co
    assert "odpowiedź dla zalogowanego może trafić do cache CDN i do innej osoby (Cache-Control: public, s-maxage=60)" in co
    assert any("/panel" in x and "SPA" in x for x in out["nie_ocenione"])      # widok SPA to nie dziura


def test_atak_passes_correct_app():
    srv, base = aplikacja(dziurawa=False)
    try:
        txt = skrypt("security_check", "atak", base, *ARGS, "--json", kod=0)
    finally:
        srv.shutdown()
    out = json.loads(txt)
    assert out["ustalenia"] == []
    ok = " | ".join(out["sprawdzone"])
    assert "/api/admin bez sesji: 401" in ok and "sesją konta B: 404" in ok and "limit prób działa (429" in ok
    assert "odrzucony (415)" in ok and "po wylogowaniu stara sesja nie działa" in ok
    assert "/api/orders/1 sesją konta A: private, no-store (poza wspólnym cache)" in ok


def test_url_finds_server_keys_in_page_js():
    srv, base = aplikacja(dziurawa=True)
    try:
        txt = skrypt("security_check", "url", base, "--json", kod=1)
    finally:
        srv.shutdown()
    wyn = [x for x in json.loads(txt)["ustalenia"] if "JS wysyłanym do przeglądarki" in x["co"]]
    assert {x["co"].split(" w JS")[0] for x in wyn} == {"klucz Stripe (live)", "klucz Supabase service_role / JWT"}
    assert all(x["gdzie"].endswith("/assets/app.js") for x in wyn)
    assert KLUCZ not in txt                                                    # sekret nigdy w raporcie
    mapy = {x["co"]: x for x in json.loads(txt)["ustalenia"] if "map" in x["co"]}
    assert mapy["publiczna mapa źródeł z kodem źródłowym (1 własnych plików, np. src/lib/platnosci.ts)"]["waga"] == "ŚREDNIE"
    zmapy = mapy["klucz Stripe (live) w kodzie z publicznej mapy źródeł"]
    assert zmapy["waga"] == "KRYTYCZNE" and zmapy["gdzie"].endswith("/assets/app.js.map → src/lib/platnosci.ts")
    srv, base = aplikacja(dziurawa=False)
    try:
        txt = skrypt("security_check", "url", base, "--json", kod=1)
    finally:
        srv.shutdown()
    czyste = json.loads(txt)["ustalenia"]
    assert not [x for x in czyste if "JS" in x["co"] or "map" in x["co"]]     # klucz anon jest publiczny; bez odnośnika .map nie zgadujemy


def licznik(skryptow: int = 30):
    """Strona z 30 skryptami, zdjęciem i łańcuchem przekierowań /r1 → /r2 → /; zapisuje każde żądanie."""
    zadania = []

    class H(BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def odp(self):
            zadania.append((self.command, self.path, self.headers.get("User-Agent"), self.headers.get("Origin")))
            nag, tresc = {"Content-Type": "text/html"}, b"<html>404</html>"
            if self.path in ("/r1", "/r2"):
                kod, nag["Location"] = (301, "/r2") if self.path == "/r1" else (302, "/")
            elif self.path == "/":
                kod, nag["Access-Control-Allow-Origin"] = 200, self.headers.get("Origin", "")
                tresc = ("".join(f'<script src="/s{i}.js"></script>' for i in range(skryptow)) + '<img src="/img/a.jpg">').encode()
            elif self.path.endswith(".js"):
                kod, nag, tresc = 200, {"Content-Type": "application/javascript"}, b"x()"
            else:
                kod = 404
            self.send_response(kod)
            for k, v in {**nag, "Content-Length": str(len(tresc))}.items():
                self.send_header(k, v)
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(tresc)

        do_GET = do_HEAD = odp

    srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, f"http://127.0.0.1:{srv.server_address[1]}", zadania


# ------------------------------------------------------------------ GPS w zdjęciach

def _tiff_gps(e="<", szer=(52, 13, 48.5), dl=(21, 0, 36), ns="N", ew="E"):
    """Minimalny EXIF (TIFF) z GPS IFD: 52°13'48.5"N 21°0'36"E = 52.23014, 21.01."""
    import struct
    asc = lambda c: c.encode() + b"\0\0\0"
    ifd0 = struct.pack(e + "H", 1) + struct.pack(e + "HHII", 0x8825, 4, 1, 26) + struct.pack(e + "I", 0)
    wpisy = [(1, 2, 2, asc(ns)), (2, 5, 3, struct.pack(e + "I", 80)), (3, 2, 2, asc(ew)), (4, 5, 3, struct.pack(e + "I", 104))]
    gps = struct.pack(e + "H", 4) + b"".join(struct.pack(e + "HHI", t, ty, n) + v for t, ty, n, v in wpisy) + struct.pack(e + "I", 0)
    dane = b"".join(struct.pack(e + "II", int(x * 10), 10) for x in (*szer, *dl))
    return (b"II*\0" if e == "<" else b"MM\0*") + struct.pack(e + "I", 8) + ifd0 + gps + dane


def _jpg(tiff=None):
    import struct
    app1 = b"\xff\xe1" + struct.pack(">H", len(tiff) + 8) + b"Exif\0\0" + tiff if tiff else b""
    return b"\xff\xd8" + app1 + b"\xff\xda" + b"\0" * 64 + b"\xff\xd9"



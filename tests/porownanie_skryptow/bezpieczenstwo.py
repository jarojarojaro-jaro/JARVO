"""Przypadki porównania skryptu security_check.py (bez sieci zewnętrznej).

Każdy przypadek to (nazwa, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
Repo działa na syntetycznym katalogu z atrapą git w `bin/`, a `naglowki` i `url` na lokalnej
atrapie HTTP 127.0.0.1. Klucze testowe są składane z części.
"""

from __future__ import annotations

import base64
import json
import struct
import threading
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

KLUCZ_STRIPE = "sk_live_" + "Q7w" * 8
KLUCZ_AWS = "AKIA" + "Z7Q3M9X2P5R8T4W6"


def _jwt(rola: str) -> str:
    def b(d):
        return base64.urlsafe_b64encode(json.dumps(d).encode()).decode().rstrip("=")
    return f"{b({'alg': 'HS256', 'typ': 'JWT'})}.{b({'iss': 'supabase', 'role': rola, 'ref': 'abcdefghijklmnop'})}.{'s' * 43}"


JWT_ANON = _jwt("anon")
JWT_SERVICE = _jwt("service_role")


# ------------------------------------------------------------------ syntetyczne repo

def _git_stub(tracked=()) -> bytes:
    linie = "".join(f"    printf '%s\\n' '{nazwa}'\n" for nazwa in tracked)
    return f"""#!/bin/sh
if [ "$1" = "-C" ]; then
  cd "$2" || exit 1
  shift 2
fi
case "$1" in
  ls-files)
{linie}    exit 0;;
  rev-parse)
    pwd
    exit 0;;
  *)
    exit 0;;
esac
""".encode("utf-8")


def _repo(pliki: dict[str, bytes], tracked=()) -> dict[str, bytes]:
    return {"bin/git": _git_stub(tracked), **pliki}


def _tiff_gps(e="<", szer=(52, 13, 48.5), dl=(21, 0, 36), ns="N", ew="E"):
    asc = lambda c: c.encode() + b"\0\0\0"
    ifd0 = struct.pack(e + "H", 1) + struct.pack(e + "HHII", 0x8825, 4, 1, 26) + struct.pack(e + "I", 0)
    wpisy = [
        (1, 2, 2, asc(ns)),
        (2, 5, 3, struct.pack(e + "I", 80)),
        (3, 2, 2, asc(ew)),
        (4, 5, 3, struct.pack(e + "I", 104)),
    ]
    gps = struct.pack(e + "H", 4) + b"".join(struct.pack(e + "HHI", t, ty, n) + v for t, ty, n, v in wpisy) + struct.pack(e + "I", 0)
    dane = b"".join(struct.pack(e + "II", int(x * 10), 10) for x in (*szer, *dl))
    return (b"II*\0" if e == "<" else b"MM\0*") + struct.pack(e + "I", 8) + ifd0 + gps + dane


def _jpg(tiff=None) -> bytes:
    app1 = b"\xff\xe1" + struct.pack(">H", len(tiff) + 8) + b"Exif\0\0" + tiff if tiff else b""
    return b"\xff\xd8" + app1 + b"\xff\xda" + b"\0" * 64 + b"\xff\xd9"


def _png(tiff) -> bytes:
    def chunk(typ, d):
        return struct.pack(">I", len(d)) + typ + d + struct.pack(">I", zlib.crc32(typ + d))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", b"\0" * 13) + chunk(b"eXIf", tiff) + chunk(b"IDAT", b"x") + chunk(b"IEND", b"")


def _webp(tiff) -> bytes:
    exif = b"Exif\0\0" + tiff
    return (
        b"RIFF" + struct.pack("<I", 0) + b"WEBP" + b"VP8X" + struct.pack("<I", 10) + b"\0" * 10
        + b"EXIF" + struct.pack("<I", len(exif)) + exif
    )


XMP_GPS = (
    b"\0\0\0\x1cftypheic"
    b'<x:xmpmeta><rdf:Description exif:GPSLatitude="50,3.6N" exif:GPSLongitude="19,56.4E"/></x:xmpmeta>'
)


def _przypadki_repo():
    # sekrety, .env, wzorce ryzyka, testy, POMIN, --offline
    pliki = {
        "projekt/.gitignore": b"node_modules\ndist\n",
        "projekt/.env": ("STRIPE_KEY=" + KLUCZ_STRIPE + "\n").encode("utf-8"),
        "projekt/.env.example": b"STRIPE_KEY=example-placeholder\n",
        "projekt/app.js": (
            "const a = 1;\n"
            "localStorage.setItem('token', 'abc');\n"
            "eval(a);\n"
            "dangerouslySetInnerHTML={__html:a};\n"
            "const haslo = 'BardzoTajne123';\n"
            "password = 'BardzoTajne123';\n"
            "productionBrowserSourceMaps: true;\n"
        ).encode("utf-8"),
        "projekt/server.js": (
            "const key = process.env.API_SECRET || 'dev-secret';\n"
            "process.env.REQUIRE_AUTH || 'false';\n"
            "verify = False;\n"
            "algorithms = ['none'];\n"
            'password = "admin";\n'
            "jsonify(traceback.format_exc());\n"
            "introspection: true;\n"
            "chmod 777 plik;\n"
            "md5(password);\n"
        ).encode("utf-8"),
        "projekt/config.test.js": (
            "const key = process.env.API_SECRET || 'dev-secret';\n"
            "productionBrowserSourceMaps: true;\n"
        ).encode("utf-8"),
        "projekt/package.json": b'{"dependencies": {"react": "^19.0.0"}}\n',
        "projekt/requirements.txt": b"requests==2.32.0\n# komentarz\n-r inne.txt\n",
        "projekt/logo.png": b"\x89PNG\r\n\x1a\n",
        "projekt/node_modules/x.js": b"eval(x);\n",
        "projekt/node_modules/x.jpg": _jpg(_tiff_gps()),
    }
    yield ("security_check: repo_sekrety_wzorce_offline", ["repo", "projekt", "--offline"], _repo(pliki), b"")
    yield ("security_check: repo_sekrety_wzorce_offline_json", ["repo", "projekt", "--offline", "--json"], _repo(pliki), b"")

    # .env w git ls-files, wykluczenia .example/.sample/.template, JSON
    pliki_env = {
        "projekt/.gitignore": b"node_modules\n",
        "projekt/.env": ("STRIPE_KEY=" + KLUCZ_STRIPE + "\n").encode("utf-8"),
        "projekt/.env.example": b"STRIPE_KEY=example-placeholder\n",
        "projekt/.env.local": ("AWS_KEY=" + KLUCZ_AWS + "\n").encode("utf-8"),
        "projekt/app.js": b"const x = 1;\n",
    }
    tracked = (".env", ".env.example", ".env.local", "app.js")
    yield (
        "security_check: repo_env_w_gicie_json",
        ["repo", "projekt", "--offline", "--json"],
        _repo(pliki_env, tracked),
        b"",
    )

    # brak .gitignore przy śledzonych plikach
    pliki_brak = {"projekt/app.js": b"const x = 1;\n"}
    yield (
        "security_check: repo_brak_gitignore",
        ["repo", "projekt", "--offline"],
        _repo(pliki_brak, ("app.js",)),
        b"",
    )

    # SQL RLS i EXIF/XMP w obrazach, POMIN
    pliki_gps = {
        "projekt/.gitignore": b"node_modules\n",
        "projekt/001_zle.sql": (
            "create table orders (id bigint, user_id uuid);\n"
            "alter table orders enable row level security;\n"
            "create policy wlasne on orders for select to authenticated\n"
            "  using (auth.uid() = user_id);\n"
            "create policy rola on orders using (auth.jwt() ->> 'role' = 'admin');\n"
        ).encode("utf-8"),
        "projekt/002_dobre.sql": (
            "create policy wlasne on notes for select to authenticated\n"
            "  using ((select auth.uid()) = user_id);\n"
            "create index on notes (user_id);\n"
        ).encode("utf-8"),
        "projekt/003_bez_polityk.sql": b"select auth.uid();\n",
        "projekt/zespol.JPG": _jpg(_tiff_gps()),
        "projekt/png_exif.png": _png(_tiff_gps()),
        "projekt/webp_exif.webp": _webp(_tiff_gps()),
        "projekt/xmp.heic": XMP_GPS,
        "projekt/bez_gps.jpg": _jpg(),
        "projekt/node_modules/ukryty.jpg": _jpg(_tiff_gps()),
    }
    yield ("security_check: repo_rls_sql_exif", ["repo", "projekt", "--offline"], _repo(pliki_gps), b"")

    # czysty projekt, bez manifestów (bez --offline nie pyta rejestrów)
    pliki_czyste = {
        "projekt/.gitignore": b"node_modules\n",
        "projekt/app.js": b"const x = 1;\n",
        "projekt/README.md": b"# Projekt\n",
    }
    yield ("security_check: repo_czysty_offline", ["repo", "projekt", "--offline"], _repo(pliki_czyste), b"")
    yield ("security_check: repo_czysty_bez_manifestow", ["repo", "projekt"], _repo(pliki_czyste), b"")


# ------------------------------------------------------------------ atrapa HTTP 127.0.0.1

_BEZPIECZNE = {
    "Strict-Transport-Security": "max-age=31536000; includeSubDomains",
    "Content-Security-Policy": "default-src 'self'; frame-ancestors 'none'",
    "X-Content-Type-Options": "nosniff",
    "Referrer-Policy": "strict-origin-when-cross-origin",
    "Permissions-Policy": "camera=(), microphone=(), geolocation=()",
}
_HTML_STRONA = (
    '<html><head><script src="/assets/app.js"></script>'
    '<script src="https://cdn.obca.pl/x.js"></script>'
    '<link rel="modulepreload" href="/mod.js"></head><body>'
    f'<script>const wbudowany = "{KLUCZ_STRIPE}";</script></body></html>'
)
_MAPA_WBUDOWANA = {"version": 3, "sources": ["../src/main.ts"], "sourcesContent": ["const x = 1;"], "mappings": ""}
_DATA_MAP = base64.b64encode(json.dumps(_MAPA_WBUDOWANA).encode()).decode()
_MAPA_BEZ_KODU = json.dumps({"version": 3, "sources": ["a.ts", "b.ts"], "mappings": ""})
_MAPA_APP = json.dumps(
    {
        "version": 3,
        "sources": ["webpack://app/./src/lib/platnosci.ts", "webpack://app/./node_modules/react/index.js"],
        "sourcesContent": [f'// TODO usunąć\nconst klucz = "{KLUCZ_STRIPE}";', "module.exports = {}"],
        "mappings": "AAAA",
    },
    ensure_ascii=False,
)
_MAPA_Z_NAGLOWKA = json.dumps(
    {
        "version": 3,
        "sources": ["webpack://app/./src/main.ts"],
        "sourcesContent": ["const y = 1;"],
        "mappings": "AAAA",
    },
    ensure_ascii=False,
)


class _Atrapa(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def _wyslij(self, kod, tresc=b"", typ="text/html; charset=utf-8", nag=None):
        self.close_connection = True
        self.send_response_only(kod)
        self.send_header("Content-Type", typ)
        self.send_header("Content-Length", "0" if self.command == "HEAD" else str(len(tresc)))
        for k, v in (nag or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD" and tresc:
            self.wfile.write(tresc)

    def _obsluz(self):
        p = self.path
        if p == "/":
            nag = {
                "Set-Cookie": "sid=abc; Path=/",
                "Cache-Control": "public, max-age=300",
                "Access-Control-Allow-Origin": self.headers.get("Origin", ""),
                "Server": "demo/1.2",
                "X-Powered-By": "Express/4.1",
            }
            return self._wyslij(200, _HTML_STRONA.encode("utf-8"), "text/html; charset=utf-8", nag)
        if p == "/assets/app.js":
            js = (
                f'const a="{JWT_ANON}";const s="{KLUCZ_STRIPE}";const r="{JWT_SERVICE}";x();\n'
                "//# sourceMappingURL=app.js.map\n"
            )
            return self._wyslij(200, js.encode("utf-8"), "application/javascript")
        if p == "/assets/app.js.map":
            return self._wyslij(200, _MAPA_APP.encode("utf-8"), "application/json")
        if p == "/mod.js":
            return self._wyslij(200, b"x()", "application/javascript")
        if p == "/prywatna":
            nag = {
                **_BEZPIECZNE,
                "Set-Cookie": "session=abc; Secure; HttpOnly; SameSite=Lax",
                "Cache-Control": "private, no-store",
            }
            return self._wyslij(200, b"<html>ok</html>", "text/html; charset=utf-8", nag)
        if p == "/cdn":
            nag = {
                **_BEZPIECZNE,
                "Set-Cookie": "sid=abc; Secure; HttpOnly; SameSite=Lax",
                "Cache-Control": "public, max-age=300",
                "CF-Cache-Status": "HIT",
            }
            return self._wyslij(200, b"<html>ok</html>", "text/html; charset=utf-8", nag)
        if p == "/cdn-naglowek":
            nag = {
                **_BEZPIECZNE,
                "Set-Cookie": "sid=abc; Secure; HttpOnly; SameSite=Lax",
                "Cache-Control": "private",
                "CDN-Cache-Control": "max-age=3600",
            }
            return self._wyslij(200, b"<html>ok</html>", "text/html; charset=utf-8", nag)
        if p == "/debug":
            return self._wyslij(
                200,
                b"<html>Traceback (most recent call last):\n  File \"x.py\", line 1\nRuntimeError: x</html>",
                "text/html; charset=utf-8",
                _BEZPIECZNE,
            )
        if p == "/bez-mapy":
            return self._wyslij(
                200,
                b'<html><script src="/nocode.js"></script></html>',
                "text/html; charset=utf-8",
                _BEZPIECZNE,
            )
        if p == "/nocode.js":
            return self._wyslij(200, b"x();\n//# sourceMappingURL=nocode.js.map\n", "application/javascript")
        if p == "/nocode.js.map":
            return self._wyslij(200, _MAPA_BEZ_KODU.encode("utf-8"), "application/json")
        if p == "/z-naglowkiem":
            return self._wyslij(
                200,
                b'<html><script src="/h.js"></script></html>',
                "text/html; charset=utf-8",
                _BEZPIECZNE,
            )
        if p == "/h.js":
            return self._wyslij(200, b"x();", "application/javascript", {"SourceMap": "/h.js.map"})
        if p == "/h.js.map":
            return self._wyslij(200, _MAPA_Z_NAGLOWKA.encode("utf-8"), "application/json")
        if p == "/data-map":
            return self._wyslij(
                200,
                b'<html><script src="/data.js"></script></html>',
                "text/html; charset=utf-8",
                _BEZPIECZNE,
            )
        if p == "/data.js":
            return self._wyslij(
                200,
                f"x();\n//# sourceMappingURL=data:application/json;base64,{_DATA_MAP}\n".encode("utf-8"),
                "application/javascript",
            )
        if p == "/duzo":
            skrypty = "".join(f'<script src="/s{i}.js"></script>' for i in range(25))
            return self._wyslij(
                200,
                f"<html><body>{skrypty}</body></html>".encode("utf-8"),
                "text/html; charset=utf-8",
                _BEZPIECZNE,
            )
        if p.startswith("/s") and p.endswith(".js"):
            return self._wyslij(200, b"x()", "application/javascript")
        if p == "/r1":
            return self._wyslij(301, b"", "text/html", {"Location": "/r2"})
        if p == "/r2":
            return self._wyslij(302, b"", "text/html", {"Location": "/"})
        if p == "/405":
            if self.command == "HEAD":
                return self._wyslij(405, b"", "text/html", {"Allow": "GET"})
            return self._wyslij(200, b"<html>ok</html>")
        if p == "/.env":
            return self._wyslij(200, b"SECRET=1\n", "application/octet-stream")
        return self._wyslij(404, b"<html>404</html>")

    do_GET = _obsluz
    do_HEAD = _obsluz


_SERWER = None
_BAZA = None


def _serwer() -> str:
    global _SERWER, _BAZA
    if _BAZA is None:
        srv = ThreadingHTTPServer(("127.0.0.1", 0), _Atrapa)
        srv.daemon_threads = True
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        _SERWER = srv
        _BAZA = f"http://127.0.0.1:{srv.server_address[1]}"
    return _BAZA


def _przypadki_http():
    baza = _serwer()
    yield ("security_check: naglowki_tekst", ["naglowki", baza + "/"], {}, b"")
    yield ("security_check: naglowki_json", ["naglowki", baza + "/", "--json"], {}, b"")
    yield ("security_check: naglowki_przekierowanie", ["naglowki", baza + "/r1", "--json"], {}, b"")
    yield ("security_check: naglowki_405", ["naglowki", baza + "/405", "--json"], {}, b"")
    yield ("security_check: url_strona_tekst", ["url", baza + "/"], {}, b"")
    yield ("security_check: url_strona_json", ["url", baza + "/", "--json"], {}, b"")
    yield ("security_check: url_przekierowanie", ["url", baza + "/r1", "--json"], {}, b"")
    yield ("security_check: url_prywatna_cache", ["url", baza + "/prywatna", "--json"], {}, b"")
    yield ("security_check: url_cdn_hit", ["url", baza + "/cdn", "--json"], {}, b"")
    yield ("security_check: url_cdn_naglowek", ["url", baza + "/cdn-naglowek", "--json"], {}, b"")
    yield ("security_check: url_debug", ["url", baza + "/debug", "--json"], {}, b"")
    yield ("security_check: url_mapa_bez_kodu", ["url", baza + "/bez-mapy", "--json"], {}, b"")
    yield ("security_check: url_mapa_z_naglowka", ["url", baza + "/z-naglowkiem", "--json"], {}, b"")
    yield ("security_check: url_mapa_wbudowana", ["url", baza + "/data-map", "--json"], {}, b"")
    yield ("security_check: url_limit_zadan", ["url", baza + "/duzo", "--json"], {}, b"")
    yield ("security_check: url_odstep", ["url", baza + "/bez-mapy", "--odstep", "0.05", "--json"], {}, b"")


def _przypadki_cli():
    yield ("security_check: help", ["--help"], {}, b"")
    yield ("security_check: help_krotki", ["-h"], {}, b"")
    yield ("security_check: no_args", [], {}, b"")
    yield ("security_check: zly_tryb", ["skan", "projekt"], {}, b"")
    yield ("security_check: brak_celu", ["repo"], {}, b"")
    yield ("security_check: zly_odstep", ["url", "http://127.0.0.1:1", "--odstep", "x"], {}, b"")
    yield ("security_check: nieznana_opcja", ["repo", "projekt", "--zle"], {}, b"")
    yield ("security_check: nadmiarowy_arg", ["repo", "projekt", "extra"], {}, b"")
    yield ("security_check: chronione_bez_wartosci", ["atak", "https://x.pl", "--chronione"], {}, b"")
    yield ("security_check: json_z_wartoscia", ["repo", "projekt", "--json=1"], {}, b"")
    yield ("security_check: repo_brak_katalogu", ["repo", "nie-ma"], {}, b"")
    yield ("security_check: repo_brak_katalogu_json", ["repo", "nie-ma", "--json"], {}, b"")
    yield ("security_check: atak_bez_zgody", ["atak", "https://sklep-klienta.pl", "--chronione", "/admin"], {}, b"")
    yield ("security_check: url_zgoda_poza_podgladem", ["url", "https://jarvo.pl", "--zgoda-wlasciciela"], {}, b"")
    yield (
        "security_check: url_zgoda_poza_podgladem_json",
        ["url", "https://jarvo.pl", "--zgoda-wlasciciela", "--json"],
        {},
        b"",
    )


def przypadki():
    yield from _przypadki_cli()
    yield from _przypadki_repo()
    yield from _przypadki_http()

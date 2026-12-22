"""Przełącznik testów pytest na Axum.

Jeden przełącznik: ``JARVO_PANEL_AXUM=1`` i plugin pytest ``-p axum_przelacznik``
(z ``PYTHONPATH=tests/porownanie_panelu``). Wtedy ``TestClient(app)`` z FastAPI
uruchamia prawdziwy ``jarvo-panel`` (Axum) na kopii środowiska testu i wysyła
żądania HTTP do niego zamiast do aplikacji ASGI. Prefiksy tras testowych
(``/p``, ``/api/plugins/jarvo-hq``, ``/api/plugins/jarvo-wiedza``) są mapowane
na prefiksy panelu, a nagłówek sesji panelu jest dokładany bez zmiany jawnych
nagłówków testu (CSRF i ``x-jarvo-silnik`` zostają takie, jak w teście).
"""
from __future__ import annotations

import os
import secrets
import socket
import subprocess
from pathlib import Path

HQ = "/api/plugins/jarvo-hq"
WIEDZA = "/api/plugins/jarvo-wiedza"
_KLUCZ_ENV = "JARVO_PANEL_AXUM"
_ORYGINALNY_TESTCLIENT = None


def _binarka() -> Path:
    podane = os.environ.get("JARVO_PANEL_BIN")
    kandydaci = [podane] if podane else [
        str(Path(__file__).resolve().parents[2] / "rust" / "target" / "debug" / "jarvo-panel"),
        "/data/home/rs-serwer/target/debug/jarvo-panel",
    ]
    for k in kandydaci:
        if k and Path(k).is_file():
            return Path(k)
    raise RuntimeError("brak jarvo-panel: ustaw JARVO_PANEL_BIN")


def _trasy(app):
    """Wszystkie trasy, także schowane w _IncludedRouter nowego FastAPI."""
    widziane = set()
    stos = list(getattr(app, "routes", ()))
    while stos:
        r = stos.pop(0)
        if id(r) in widziane:
            continue
        widziane.add(id(r))
        if hasattr(r, "effective_candidates"):
            try:
                for ctx in r.effective_candidates():
                    if getattr(ctx, "path", "").startswith("/") and getattr(ctx, "endpoint", None) is not None:
                        from types import SimpleNamespace
                        yield SimpleNamespace(path=ctx.path, endpoint=ctx.endpoint)
            except Exception:
                pass
            continue
        if hasattr(r, "endpoint") and getattr(r, "path", "").startswith("/"):
            yield r
            continue
        for atrybut in ("routes", "router", "original_router"):
            pod = getattr(r, atrybut, None)
            if pod is not None and not isinstance(pod, (str, bytes)):
                stos.extend(list(getattr(pod, "routes", ()) or []))


def _prefix_z_aplikacji(app) -> tuple[str, str]:
    """(prefiks_wejsciowy, prefiks_panelu) dla tras aplikacji testowej."""
    trasy = []
    moduly = set()
    domyslne = ("/openapi.json", "/docs", "/docs/oauth2-redirect", "/redoc")
    for r in _trasy(app):
        sciezka = getattr(r, "path", "")
        if not sciezka.startswith("/") or sciezka in domyslne:
            continue
        endpoint = getattr(r, "endpoint", None)
        plik = ""
        if endpoint is not None:
            g = getattr(endpoint, "__globals__", {})
            plik = str(g.get("__file__", "")).replace("\\", "/")
        trasy.append((sciezka, plik))
        if endpoint is not None:
            moduly.add(str(getattr(endpoint, "__module__", "")))
    if not trasy:
        return "", HQ
    czy_wiedza = any("wiedza/plugin" in p or "wiedza/plugin" in m or p.endswith("/wiedza.py") for _, p in trasy for m in moduly)
    if any(s.startswith(HQ + "/") or s == HQ for s, _ in trasy):
        return "", HQ
    if any(s.startswith(WIEDZA + "/") or s == WIEDZA for s, _ in trasy):
        return "", WIEDZA
    if czy_wiedza:
        # test_wiedza_mozg.py montuje router pod /p
        prefiks = trasy[0][0].split("/")[1]
        if len(prefiks) <= 2 and all(s == f"/{prefiks}" or s.startswith(f"/{prefiks}/") for s, _ in trasy):
            return f"/{prefiks}", WIEDZA
        return "", WIEDZA
    pierwszy = trasy[0][0].split("/")[1] if len(trasy[0][0].split("/")) > 1 else ""
    if len(pierwszy) <= 2 and all(s == f"/{pierwszy}" or s.startswith(f"/{pierwszy}/") for s, _ in trasy):
        return f"/{pierwszy}", HQ
    return "", HQ


def _otoczenie_z_aplikacji(app, baza: Path) -> dict[str, str]:
    """Odczytaj z globals endpointów ścieżki, które test podmienił na module."""
    wynik: dict[str, str] = {}
    for r in _trasy(app):
        endpoint = getattr(r, "endpoint", None)
        if endpoint is None:
            continue
        g = getattr(endpoint, "__globals__", {})
        korzenie = g.get("ROOTS")
        if korzenie is not None:
            jd = getattr(korzenie, "jarvo_dir", None)
            if jd is not None:
                wynik["JARVO_DATA_DIR"] = str(jd)
        zasoby = g.get("ZASOBY")
        if isinstance(zasoby, Path):
            home = Path(os.environ.get("HERMES_HOME") or zasoby.parents[1])
            cel = home / "plugins/jarvo-hq/dashboard/dist/zasoby"
            if not cel.exists():
                cel.parent.mkdir(parents=True, exist_ok=True)
                try:
                    cel.symlink_to(zasoby.resolve(), target_is_directory=True)
                except OSError:
                    pass
            wynik.setdefault("HERMES_HOME", str(home))
        for nazwa in ("home", "HOME", "dane"):
            wart = g.get(nazwa)
            if isinstance(wart, Path) and "HERMES_HOME" not in os.environ and "HERMES_HOME" not in wynik:
                wynik["HERMES_HOME"] = str(wart)
    return wynik


class _Serwer:
    def __init__(self, env: dict[str, str], cwd: Path | None = None):
        self.klucz = env.get("JARVO_PANEL_KEY") or secrets.token_hex(32)
        env = dict(env)
        env.update({
            "JARVO_PANEL_KEY": self.klucz,
            "JARVO_PANEL_PORT": "0",
            "JARVO_HERMES_PORT": str(_wolny_port()),
            "PYTHONUTF8": "1",
        })
        self.env = env
        self.proc = subprocess.Popen(
            [str(_binarka())],
            cwd=str(cwd or os.getcwd()),
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        linia = self.proc.stdout.readline().strip()
        if not linia:
            blad = self.proc.stderr.read() if self.proc.stderr else ""
            self.stop()
            raise RuntimeError(f"jarvo-panel nie wystartował: {blad[:500]}")
        self.adres = linia
        if not self.adres.startswith("127.0.0.1:"):
            self.stop()
            raise RuntimeError(f"jarvo-panel: nieoczekiwany adres {self.adres!r}")
        self.url = f"http://{self.adres}"

    def stop(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)
        for strumien in (self.proc.stdin, self.proc.stdout, self.proc.stderr):
            try:
                strumien.close()
            except Exception:
                pass


def _wolny_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def _istotne_env() -> tuple[str, ...]:
    return tuple(sorted(
        (k, v) for k, v in os.environ.items()
        if k.startswith(("JARVO_", "HERMES_", "WIEDZA_")) or k in
        ("PATH", "HOME", "TZ", "LANG", "DISPLAY", "PI_CODING_AGENT_DIR", "PYTHONPATH", "PYTHONUTF8")
    ))


class _KlientAxum:
    def __init__(self, app, base_url="http://testserver", headers=None, **kwargs):
        import httpx

        self._app = app
        self._prefix_wej, self._prefix_panelu = _prefix_z_aplikacji(app)
        self._baza = Path(os.environ.get("HERMES_HOME") or os.getcwd())
        self._wymuszone = _otoczenie_z_aplikacji(app, self._baza)
        self._naglowki_testu = dict(headers or {})
        self._serwer: _Serwer | None = None
        self._env_snapshot = None
        self._klient: httpx.Client | None = None
        self._httpx = httpx
        self._start()

    def _env_biezace(self) -> dict[str, str]:
        env = dict(os.environ)
        env.update(self._wymuszone)
        return env

    def _start(self):
        if self._serwer is not None:
            self._serwer.stop()
        env = self._env_biezace()
        self._env_snapshot = _istotne_env()
        self._serwer = _Serwer(env, cwd=self._baza if self._baza.is_dir() else None)
        self._klient = self._httpx.Client(base_url=self._serwer.url, follow_redirects=True)
        self._auth = {"X-Hermes-Session-Token": self._serwer.klucz}

    def _moze_restart(self):
        if _istotne_env() != self._env_snapshot:
            self._start()

    def _sciezka(self, url: str) -> str:
        if not isinstance(url, str) or "://" in url:
            return url
        if self._prefix_wej and (url == self._prefix_wej or url.startswith(self._prefix_wej + "/")):
            url = url[len(self._prefix_wej):] or "/"
        if url.startswith("/api/plugins/"):
            return url
        return self._prefix_panelu + (url if url.startswith("/") else "/" + url)

    def request(self, method, url, *args, **kwargs):
        self._moze_restart()
        url = self._sciezka(url)
        naglowki = dict(self._naglowki_testu)
        naglowki.update(kwargs.pop("headers", None) or {})
        naglowki.update(self._auth)
        return self._klient.request(method, url, *args, headers=naglowki, **kwargs)

    def get(self, url, *a, **kw):
        return self.request("GET", url, *a, **kw)

    def post(self, url, *a, **kw):
        return self.request("POST", url, *a, **kw)

    def put(self, url, *a, **kw):
        return self.request("PUT", url, *a, **kw)

    def patch(self, url, *a, **kw):
        return self.request("PATCH", url, *a, **kw)

    def delete(self, url, *a, **kw):
        return self.request("DELETE", url, *a, **kw)

    def options(self, url, *a, **kw):
        return self.request("OPTIONS", url, *a, **kw)

    def head(self, url, *a, **kw):
        return self.request("HEAD", url, *a, **kw)

    def close(self):
        if self._klient is not None:
            self._klient.close()
        if self._serwer is not None:
            self._serwer.stop()
            self._serwer = None

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
        return False

    def __getattr__(self, nazwa):
        return getattr(self._klient, nazwa)

    def __del__(self):
        try:
            self.close()
        except Exception:
            pass


def pytest_configure(config):
    if os.environ.get(_KLUCZ_ENV) != "1":
        return
    global _ORYGINALNY_TESTCLIENT
    if _ORYGINALNY_TESTCLIENT is not None:
        return
    import fastapi.testclient
    import starlette.testclient

    _ORYGINALNY_TESTCLIENT = fastapi.testclient.TestClient
    fastapi.testclient.TestClient = _KlientAxum
    starlette.testclient.TestClient = _KlientAxum


def pytest_unconfigure(config):
    global _ORYGINALNY_TESTCLIENT
    if _ORYGINALNY_TESTCLIENT is not None:
        import fastapi.testclient
        import starlette.testclient

        fastapi.testclient.TestClient = _ORYGINALNY_TESTCLIENT
        starlette.testclient.TestClient = _ORYGINALNY_TESTCLIENT
        _ORYGINALNY_TESTCLIENT = None

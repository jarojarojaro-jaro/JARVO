"""Panel w sieci Tailscale (docs/HQ.md „Panel w sieci”, docs/NATYWNIE.md H10 i I11): drugi nasłuch tego samego
dashboardu na adresie Tailscale, z logowaniem kluczem jednorazowym.

Dlaczego drugi nasłuch w tym samym procesie, a nie drugi dashboard: bramka logowania Hermesa włącza się dla całego
procesu (`app.state.auth_required` przy bindzie spoza pętli zwrotnej albo z `dashboard.public_url`), więc panel na
127.0.0.1 straciłby tryb bez hasła. Drugi proces dashboardu miałby drugi silnik rozmów Jarvo HQ (silnik.py: jeden
na proces, jedno połączenie piszące rozmowy.db) i drugą usługę pokojów Hermesa na tych samych bazach. Dlatego
dashboard słucha dalej na 127.0.0.1 bez zmian (bez hasła), a ten moduł dokłada w tym samym procesie i na tej samej
pętli zdarzeń serwer uvicorn na `<adres Tailscale>:<port panelu>`, który przed aplikacją Hermesa stawia `Bramka`:

  1. Host: dokładnie adres z ustawień albo nazwa MagicDNS (z portem albo bez), inaczej 400 jak strażnik Hosta
     Hermesa (DNS rebinding, GHSA-ppp5-vxwm-4cf7). Origin, gdy jest, wskazuje ten sam serwer, inaczej 403.
  2. Bez sesji przechodzą tylko logowanie (`/login`, `/auth/password-login`, `/auth/logout`) i statyczne zasoby
     (strona HTML z nich = 404: brakujący plik w /fonts/ Hermes odsyła jako index.html SPA z tokenem sesji
     loopbacku); reszta: `/api/…` = 401 JSON, strona = 302 na `/login?next=…`, WebSocket = odmowa
     przed przyjęciem. Sesja to ciasteczka o nazwach Hermesa (`hermes_session_at`, `hermes_session_rt`), wydane
     przez bramkę (`POST /auth/password-login`; dashboard Hermesa na 127.0.0.1 nie loguje ciasteczkami),
     podpisane HMAC sekretem z `<dane>/jarvo/konfig/panel-siec.sekret`. Dostęp 12 h, odświeżenie 30 dni
     (przesuwane przy każdym odświeżeniu, jak ciasteczko RT Hermesa), więc zalogowany Mac zostaje zalogowany.
  3. Zalogowane żądanie idzie do aplikacji Hermesa jak lokalne: Host i Origin = `127.0.0.1:<port>` (strażnik
     Hosta Hermesa i ochrona zapisu HQ porównują je ze sobą), bez nagłówków X-Forwarded-* i Forwarded od klienta;
     WebSocket dostaje też adres klienta 127.0.0.1 (Hermes przyjmuje WebSocket loopbacku tylko z pętli zwrotnej).
     Dalej działa zwykła ochrona trybu loopback: token sesji z index.html, CSRF HQ, limity.
  4. Szybkość: sesja = jeden HMAC bez zapytań do Hermesa; pełne odpowiedzi tekstowe z Content-Length idą gzipem
     (front Hermesa nie jest kompresowany, ok. 2,7 MB), pliki /assets/ skompresowane raz; strumienie bez zmian.

Logowanie: `jarvo panel klucz` wydaje klucz JRV-XXXX-XXXX-XXXX (alfabet Crockforda, 60 bitów) z ważnością
(domyślnie 1 h); na dysku zostaje tylko skrót SHA-256 z czasem wygaśnięcia w `<dane>/jarvo/wejscie` (katalog 700,
pliki 600, jak dawny infra/bin/jarvo-klucz). Pierwsze użycie przenosi plik skrótu atomowo, więc klucz działa raz,
także przy dwóch równoczesnych próbach. Stronę `GET /login` podaje sama bramka: `logowanie.html` z buildu wtyczki
(scripts/hqbuild.py z branding/panel-siec/logowanie.html, wygląd jarvo.pl, jeden plik bez innych zasobów); wysyła
klucz do `/auth/password-login` bramki. Bez tego pliku idzie prosty formularz (PROSTE_LOGOWANIE). Link
`http://<adres>:<port>/login#klucz=…`: klucz jest w części po #, nie idzie do serwera z adresem; skrypt strony
wpisuje go i wysyła. Złe klucze: najwyżej PROBY_LOGOWANIA na minutę z jednego adresu, potem 429.
`jarvo panel siec wyloguj` zmienia sekret: każda sesja traci ważność od razu (sekret czytamy przy zmianie pliku).

Włączenie: `<dane>/jarvo/konfig/panel-siec.json` (`jarvo panel siec on|off|https`): {"wlaczony", "adres", "nazwa",
"https"}; `https` = panel też pod https://<nazwa>/ przez `tailscale serve`, a strony z http dostają 302 tam.
Pętla `_petla` sprawdza go co 5 s: włączony = rejestracja dostawcy i nasłuch, wyłączony albo inny adres =
zatrzymanie (bez restartu panelu, więc bez przerwy w rozmowach). Adres niedostępny (Tailscale jeszcze nie wstał)
= ponowienie co 5 s. Stan nasłuchu: `<dane>/jarvo/state/panel-siec.json` (czyta go `jarvo panel siec status`).
Wpięcie: `zahacz()` owija `uvicorn.Server.startup` (jak silnik.zahacz_uvicorn owija handle_exit): po starcie
serwera dashboardu pętla rusza na jego pętli zdarzeń, a kończy się razem z nim.

Moduł działa bez Hermesa i bez FastAPI przy imporcie (czysty ASGI, biblioteka standardowa): ten sam plik czyta
`jarvo/panel_siec.py` (wydanie klucza, sekret, ustawienia), a testy wołają Bramkę wprost.
"""

from __future__ import annotations

import asyncio
import base64
import gzip
import hashlib
import hmac
import ipaddress
import json
import logging
import os
import re
import secrets
import socket
import tempfile
import time
from pathlib import Path
from typing import Any, Callable
from urllib.parse import quote, urlsplit

USTAWIENIA = "panel-siec.json"          # <dane>/jarvo/konfig: {"wlaczony", "adres", "nazwa", "kiedy"}
SEKRET = "panel-siec.sekret"            # <dane>/jarvo/konfig: 32 bajty hex, tylko właściciel
KLUCZE = "wejscie"                      # <dane>/jarvo/wejscie/<sha256 klucza>: {"wygasa"}
STAN = "panel-siec.json"                # <dane>/jarvo/state: stan nasłuchu z procesu panelu
DOSTAWCA = "jarvo"                      # wartość ciasteczka hermes_session_provider
ZNAKI = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"     # Crockford: bez I, L, O, U
WZOR_KLUCZA = re.compile(r"JRV(-[0-9A-HJKMNP-TV-Z]{4}){3}")
NAJWIECEJ_KLUCZY = 5                    # tyle naraz ważnych kluczy
WAZNOSC_KLUCZA = 3600                   # s: domyślnie 1 h (operator wysyła klucz właścicielowi)
WAZNOSC_MAKS = 24 * 3600
CZAS_DOSTEPU = 12 * 3600                # s: token dostępu (ciasteczko hermes_session_at)
CZAS_ODSWIEZENIA = 30 * 24 * 3600       # s: token odświeżenia, jak _RT_MAX_AGE ciasteczka Hermesa
CO_ILE = 5.0                            # s: ustawienia i ponowienie nasłuchu
ZAMKNIECIE = 5                          # s: łagodne zamknięcie nasłuchu sieci (strumienie SSE kończy HQ)

# ciasteczka sesji Hermesa (hermes_cli/dashboard_auth/cookies.py, f97608f): po HTTP bez przedrostka, po HTTPS
# z __Host- / __Secure-; czytamy każdy wariant jak Hermes (_read_with_fallback)
CIASTKO_AT, CIASTKO_RT, CIASTKO_DOSTAWCY = "hermes_session_at", "hermes_session_rt", "hermes_session_provider"
PRZEDROSTKI = ("__Host-", "__Secure-", "")

# bez sesji: logowanie bramki i zasoby statyczne (te same co w bramce Hermesa, bez OAuth i /api/status:
# w trybie loopback /api/status pokazuje ścieżki instalacji)
TRASY_LOGOWANIA = frozenset({"/login", "/auth/password-login", "/auth/logout"})
PROBY_LOGOWANIA = 10                    # złych kluczy na minutę z jednego adresu
PROSTE_LOGOWANIE = (
    b'<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width">'
    b'<title>Jarvo</title></head><body><form data-provider="jarvo"><input name="password" placeholder="Klucz JRV-" '
    b'autofocus><button>Wejd\xc5\xba</button><p></p></form><script>var f=document.forms[0];'
    b'if(location.hash.indexOf("#klucz=")===0)f.password.value=decodeURIComponent(location.hash.slice(7));'
    b'f.onsubmit=function(e){e.preventDefault();fetch("/auth/password-login",{method:"POST",'
    b'headers:{"Content-Type":"application/json"},body:JSON.stringify({password:f.password.value,'
    b'next:new URLSearchParams(location.search).get("next")||""})}).then(function(r){if(!r.ok){'
    b'f.querySelector("p").textContent=r.status===429?"Za du\xc5\xbco pr\xc3\xb3b. Odczekaj chwil\xc4\x99.":'
    b'"Klucz nie zadzia\xc5\x82a\xc5\x82.";return}return r.json().then(function(d){location.assign(d.next||"/")})})}'
    b'</script></body></html>')
PUBLICZNE = TRASY_LOGOWANIA | {"/favicon.ico", "/favicon.svg"}
PUBLICZNE_PRZEDROSTKI = ("/assets/", "/fonts/", "/fonts-terminal/", "/ds-assets/")
# kompresja w sieci (Bramka._gzip): typy tekstowe, od 1 KB do 8 MB, pliki /assets/ zapamiętane (najwyżej 64)
GZIP_TYPY = frozenset({b"text/html", b"text/css", b"text/plain", b"text/javascript", b"application/javascript",
                       b"application/json", b"image/svg+xml", b"application/manifest+json"})
GZIP_MIN, GZIP_MAKS = 1024, 8 * 2 ** 20
_PAKIET = re.compile(r"/dashboard-plugins/jarvo-hq/dist/zasoby/(?:app(?:-[a-z]+)?|narzedzia|mozg)-([0-9a-f]{12})\.(js|css)")
_REACT = re.compile(r"/assets/react-vendor-[\w-]+\.js")
_GZIP_PAMIEC: dict = {}
NAGLOWKI_POSREDNIKA = frozenset({b"x-forwarded-for", b"x-forwarded-host", b"x-forwarded-proto",
                                 b"x-forwarded-prefix", b"x-forwarded-port", b"forwarded", b"x-real-ip"})
_MYLACY_ZNAK = re.compile(r"[\\\x00-\x1f\x7f-\x9f]")
_DRUKOWALNE = "".join(map(chr, range(0x21, 0x7f)))
ODMOWA_HOSTA = {"detail": "Invalid Host header. Dashboard requests must use the bound hostname or the configured "
                          "public hostname."}

_log = logging.getLogger("jarvo.hq.siec")
# strona logowania Jarva obok tego pliku we wtyczce (scripts/hqbuild.py LOGOWANIE_SIECI)
STRONA_LOGOWANIA = Path(__file__).with_name("logowanie.html")
# aplikacja na ekranie początkowym telefonu (23.11 właściciel: „link, dodam sobie na pulpit jak na iPhone, zamiast
# Telegrama”): manifest, ikony obok wtyczki (scripts/hqbuild.py) i znaczniki w <head> każdej strony HTML panelu
IKONY = {f"/jarvo-ikona-{r}.png": Path(__file__).with_name(f"ikona-{r}.png") for r in (180, 512)}
MANIFEST_SCIEZKA = "/jarvo-aplikacja.webmanifest"
MANIFEST = json.dumps({"name": "Jarvo", "short_name": "Jarvo", "start_url": "/jarvo", "scope": "/",
                       "display": "standalone", "background_color": "#000000", "theme_color": "#000000",
                       "icons": [{"src": "/jarvo-ikona-512.png", "sizes": "512x512", "type": "image/png"},
                                 {"src": "/jarvo-ikona-180.png", "sizes": "180x180", "type": "image/png"}]}).encode()
ZNACZNIKI_APLIKACJI = (b'<link rel="manifest" href="/jarvo-aplikacja.webmanifest">'
                       b'<link rel="apple-touch-icon" href="/jarvo-ikona-180.png">'
                       b'<meta name="apple-mobile-web-app-capable" content="yes">'
                       b'<meta name="mobile-web-app-capable" content="yes">'
                       b'<meta name="apple-mobile-web-app-status-bar-style" content="black">'
                       b'<meta name="apple-mobile-web-app-title" content="Jarvo">')


# ---------------------------------------------------------------------------------------------- ścieżki i pliki

class Sciezki:
    """Pliki trybu sieci w `<dane>/jarvo` (`jarvo_dir`)."""

    def __init__(self, jarvo_dir: Path | str):
        self.jarvo = Path(jarvo_dir)
        self.ustawienia = self.jarvo / "konfig" / USTAWIENIA
        self.sekret = self.jarvo / "konfig" / SEKRET
        self.klucze = self.jarvo / KLUCZE
        self.stan = self.jarvo / "state" / STAN


def zapisz_atomowo(cel: Path, tresc: str, tryb: int = 0o600) -> None:
    """Cały plik naraz (czytelnik widzi starą albo nową treść), od razu z trybem `tryb` na POSIX."""
    cel.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix=f".{cel.name}.", suffix=".tmp", dir=str(cel.parent))
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as f:
            f.write(tresc)
            f.flush()
            os.fsync(f.fileno())
        if os.name != "nt":
            os.chmod(tmp, tryb)
        os.replace(tmp, cel)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def _json(p: Path) -> dict:
    try:
        d = json.loads(p.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return d if isinstance(d, dict) else {}


def adres_poprawny(adres: str) -> bool:
    """Konkretny adres IP tego komputera do nasłuchu: nie wieloznaczny (0.0.0.0, ::) i nie pętla zwrotna."""
    try:
        ip = ipaddress.ip_address(str(adres or "").strip())
    except ValueError:
        return False
    return not (ip.is_unspecified or ip.is_loopback or ip.is_multicast)


def nazwa_poprawna(nazwa: str) -> bool:
    return bool(re.fullmatch(r"(?=.{1,253}$)[a-z0-9]([a-z0-9-]{0,62})(\.[a-z0-9]([a-z0-9-]{0,62}))*", nazwa or ""))


def ustawienia(sc: Sciezki) -> dict:
    """{"wlaczony": bool, "adres": str, "nazwa": str, "https": bool} z pliku ustawień; zły wpis = wyłączony. `https`:
    panel podaje też `tailscale serve` pod https://<nazwa>/ (jarvo panel siec https on), więc strony z adresu http
    przekierowujemy tam (obraz telefonu w podglądzie na żywo dekoduje WebCodecs, tylko w bezpiecznym kontekście)."""
    d = _json(sc.ustawienia)
    adres = str(d.get("adres") or "").strip()
    nazwa = str(d.get("nazwa") or "").strip().lower().rstrip(".")
    nazwa = nazwa if nazwa_poprawna(nazwa) else ""
    return {"wlaczony": d.get("wlaczony") is True and adres_poprawny(adres), "adres": adres,
            "nazwa": nazwa, "https": d.get("https") is True and bool(nazwa), "kiedy": d.get("kiedy")}


def zapisz_ustawienia(sc: Sciezki, *, wlaczony: bool, adres: str, nazwa: str = "", https: bool = False) -> dict:
    d = {"wlaczony": bool(wlaczony), "adres": adres, "nazwa": nazwa, "https": bool(https),
         "kiedy": time.strftime("%Y-%m-%dT%H:%M:%S")}
    zapisz_atomowo(sc.ustawienia, json.dumps(d, ensure_ascii=False, indent=2) + "\n")
    return d


def stan(sc: Sciezki) -> dict:
    return _json(sc.stan)


def dostep(sc: Sciezki) -> dict:
    """Ustawienia › Dostęp w aplikacji (tylko odczyt): włączenie, adres, nazwa MagicDNS, port i nasłuch. Bez sekretu
    i kluczy; klucz jednorazowy wydaje `jarvo panel klucz`."""
    u, s = ustawienia(sc), stan(sc)
    return {"wlaczony": u["wlaczony"], "adres": u["adres"], "nazwa": u["nazwa"], "https": u["https"],
            "port": s.get("port"), "nasluch": bool(s.get("nasluch")), "od": s.get("od"), "blad": s.get("blad")}


def _zapisz_stan(sc: Sciezki, **pola: Any) -> None:
    try:
        zapisz_atomowo(sc.stan, json.dumps({**pola, "pid": os.getpid(),
                                            "zapisano": time.strftime("%Y-%m-%dT%H:%M:%S")},
                                           ensure_ascii=False, indent=2) + "\n", 0o644)
    except OSError as e:
        _log.warning("panel w sieci: nie zapisałem stanu (%s)", type(e).__name__)


# ---------------------------------------------------------------------------------------------- sekret i klucze

def nowy_sekret(sc: Sciezki) -> None:
    """Nowy sekret podpisu sesji (każda dotychczasowa sesja traci ważność). Wartości nigdzie nie wypisujemy."""
    zapisz_atomowo(sc.sekret, secrets.token_hex(32) + "\n")


def nowy_kod() -> str:
    return "JRV-" + "-".join("".join(secrets.choice(ZNAKI) for _ in range(4)) for _ in range(3))


def skrot(kod: str) -> str:
    return hashlib.sha256(kod.strip().upper().encode()).hexdigest()


def _sprzataj(katalog: Path, teraz: float) -> None:
    """Usuwa wygasłe i zużyte wpisy, a z ważnych zostawia NAJWIECEJ_KLUCZY - 1 najnowszych (miejsce na nowy)."""
    wazne = []
    for p in katalog.iterdir():
        wygasa = _json(p).get("wygasa", 0)
        if p.name.endswith(".zuzyty") or not isinstance(wygasa, int) or wygasa <= teraz:
            p.unlink(missing_ok=True)
        else:
            wazne.append((wygasa, p))
    for _, p in sorted(wazne)[:max(0, len(wazne) - (NAJWIECEJ_KLUCZY - 1))]:
        p.unlink(missing_ok=True)


def wydaj_klucz(sc: Sciezki, waznosc: int = WAZNOSC_KLUCZA, chron: Callable[[Path], None] | None = None
                ) -> tuple[str, int]:
    """Nowy klucz jednorazowy: (kod, unix czas wygaśnięcia). Na dysku tylko skrót; `chron` zamyka katalog przed
    zapisem (Windows: ACL właściciela, jarvo/przenosne.chron), bez niego na POSIX tryb 700."""
    waznosc = min(WAZNOSC_MAKS, max(60, int(waznosc)))
    sc.klucze.mkdir(mode=0o700, parents=True, exist_ok=True)
    if chron is not None:
        chron(sc.klucze)
    elif os.name != "nt":
        os.chmod(sc.klucze, 0o700)
    teraz = time.time()
    _sprzataj(sc.klucze, teraz)
    kod = nowy_kod()
    wygasa = int(teraz) + waznosc
    fd = os.open(sc.klucze / skrot(kod), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        json.dump({"wygasa": wygasa}, f)
    return kod, wygasa


def zuzyj_klucz(sc: Sciezki, kod: str) -> bool:
    """Klucz ważny i jeszcze nie użyty: plik skrótu przenosimy atomowo przed odczytem, więc drugi raz (także
    równolegle) nie przejdzie, nawet po błędzie."""
    kod = (kod or "").strip().upper()
    if not WZOR_KLUCZA.fullmatch(kod):
        return False
    plik = sc.klucze / skrot(kod)
    zuzyty = plik.with_name(plik.name + ".zuzyty")
    try:
        os.rename(plik, zuzyty)
    except OSError:
        return False
    try:
        wygasa = _json(zuzyty).get("wygasa", 0)
    finally:
        zuzyty.unlink(missing_ok=True)
    return isinstance(wygasa, int) and wygasa > time.time()


# ---------------------------------------------------------------------------------------------- sesje (HMAC)

def _b64(dane: bytes) -> str:
    return base64.urlsafe_b64encode(dane).rstrip(b"=").decode("ascii")      # bez „=”: ciasteczko bez cudzysłowu


def _z_b64(tekst: str) -> bytes:
    return base64.urlsafe_b64decode(tekst + "=" * (-len(tekst) % 4))


class Sesje:
    """Tokeny sesji: base64url(JSON + HMAC-SHA256) sekretem z pliku (czytanym ponownie po zmianie pliku, więc
    `jarvo panel siec wyloguj` działa od razu). Bez sekretu nie ma sesji."""

    DLUGOSC_PODPISU = hashlib.sha256().digest_size

    def __init__(self, sc: Sciezki):
        self.sc = sc
        self._sekret: bytes | None = None
        self._odcisk: tuple | None = None

    def sekret(self) -> bytes | None:
        try:
            st = self.sc.sekret.stat()
        except OSError:
            self._sekret, self._odcisk = None, None
            return None
        odcisk = (st.st_mtime_ns, st.st_size, st.st_ino)
        if odcisk != self._odcisk:
            try:
                surowy = bytes.fromhex(self.sc.sekret.read_text(encoding="utf-8").strip())
            except (OSError, ValueError):
                surowy = b""
            self._sekret, self._odcisk = (surowy if len(surowy) >= 16 else None), odcisk
        return self._sekret

    def _podpisz(self, tresc: dict, sekret: bytes) -> str:
        surowe = json.dumps(tresc, separators=(",", ":")).encode()
        return _b64(surowe + hmac.new(sekret, surowe, hashlib.sha256).digest())

    def odczytaj(self, token: str, rodzaj: str) -> dict | None:
        sekret = self.sekret()
        if not sekret or not token or len(token) > 4096:
            return None
        try:
            blob = _z_b64(token)
        except (ValueError, TypeError):
            return None
        if len(blob) <= self.DLUGOSC_PODPISU:
            return None
        surowe, podpis = blob[:-self.DLUGOSC_PODPISU], blob[-self.DLUGOSC_PODPISU:]
        if not hmac.compare_digest(podpis, hmac.new(sekret, surowe, hashlib.sha256).digest()):
            return None
        try:
            tresc = json.loads(surowe)
        except ValueError:
            return None
        if not isinstance(tresc, dict) or tresc.get("rodzaj") != rodzaj:
            return None
        wygasa = tresc.get("wygasa")
        return tresc if isinstance(wygasa, int) and wygasa > time.time() else None

    def nowa(self, kto: str = "wlasciciel") -> dict | None:
        """{"kto", "at", "rt", "wygasa"} albo None bez sekretu."""
        sekret = self.sekret()
        if not sekret:
            return None
        teraz = int(time.time())
        wygasa = teraz + CZAS_DOSTEPU
        return {"kto": kto, "wygasa": wygasa,
                "at": self._podpisz({"kto": kto, "rodzaj": "dostep", "wygasa": wygasa}, sekret),
                "rt": self._podpisz({"kto": kto, "rodzaj": "odswiezenie", "wygasa": teraz + CZAS_ODSWIEZENIA}, sekret)}

    def zaloguj(self, kod: str) -> dict | None:
        """Sesja za klucz jednorazowy (zużywa go) albo None. Bez sekretu klucza nie zużywamy."""
        if not self.sekret() or not zuzyj_klucz(self.sc, kod):
            return None
        return self.nowa()

    def sprawdz(self, at: str) -> dict | None:
        t = self.odczytaj(at, "dostep")
        return None if t is None else {"kto": str(t.get("kto") or ""), "wygasa": t["wygasa"], "at": at, "rt": ""}

    def odswiez(self, rt: str) -> dict | None:
        t = self.odczytaj(rt, "odswiezenie")
        return None if t is None else self.nowa(str(t.get("kto") or "wlasciciel"))


# ---------------------------------------------------------------------------------------------- bramka (ASGI)

def nazwa_hosta(autorytet: str) -> str:
    """Nazwa z nagłówka Host (autorytet, nie URL), małymi literami, albo "" dla wartości niejednoznacznej:
    te same odmowy co _host_header_hostname Hermesa (URL, znaki specjalne, port nie z cyfr, IPv6 bez nawiasów)."""
    v = (autorytet or "").strip()
    if not v or "://" in v or any(c in v for c in "\"'<> \n\r\t/?#@\\"):
        return ""
    if v.startswith("["):
        koniec = v.find("]")
        if koniec == -1 or ":" not in v[1:koniec]:
            return ""
        reszta = v[koniec + 1:]
        if reszta and not re.fullmatch(r":\d+", reszta):
            return ""
        return v[1:koniec].lower()
    if v.count(":") > 1:
        return ""
    if ":" in v:
        v, port = v.rsplit(":", 1)
        if not v or not port.isdigit():
            return ""
    return v.lower()


def ciasteczka(naglowek: str) -> dict[str, str]:
    """Nagłówek Cookie → {nazwa: wartość} (pierwsza wygrywa, cudzysłowy zdjęte)."""
    wynik: dict[str, str] = {}
    for kawalek in (naglowek or "").split(";"):
        nazwa, rowna, wartosc = kawalek.strip().partition("=")
        if rowna and nazwa and nazwa not in wynik:
            wartosc = wartosc.strip()
            if len(wartosc) >= 2 and wartosc[0] == wartosc[-1] == '"':
                wartosc = wartosc[1:-1]
            wynik[nazwa] = wartosc
    return wynik


def _ciastko(c: dict[str, str], nazwa: str) -> str:
    return next((c[p + nazwa] for p in PRZEDROSTKI if c.get(p + nazwa)), "")


def skasuj_ciastka() -> list[tuple[bytes, bytes]]:
    """Set-Cookie kasujące sesję w każdym wariancie nazwy (z przedrostkiem tylko z Secure, inaczej przeglądarka
    je odrzuca)."""
    return [(b"set-cookie", f"{p}{n}=; HttpOnly; Max-Age=0; Path=/; SameSite=lax{'; Secure' if p else ''}".encode())
            for n in (CIASTKO_AT, CIASTKO_RT, CIASTKO_DOSTAWCY) for p in PRZEDROSTKI]


def ustaw_ciastka(sesja: dict) -> list[tuple[bytes, bytes]]:
    """Set-Cookie po odświeżeniu, w kształcie set_session_cookies Hermesa po HTTP (bez przedrostka, Path=/,
    HttpOnly, SameSite=lax)."""
    def jedno(nazwa: str, wartosc: str, wiek: int) -> tuple[bytes, bytes]:
        return b"set-cookie", f"{nazwa}={wartosc}; HttpOnly; Max-Age={wiek}; Path=/; SameSite=lax".encode()
    return [jedno(CIASTKO_AT, sesja["at"], max(1, int(sesja["wygasa"] - time.time()))),
            jedno(CIASTKO_RT, sesja["rt"], CZAS_ODSWIEZENIA),
            jedno(CIASTKO_DOSTAWCY, DOSTAWCA, CZAS_ODSWIEZENIA)]


def publiczna(sciezka: str) -> bool:
    return sciezka in PUBLICZNE or sciezka.startswith(PUBLICZNE_PRZEDROSTKI)


def strona_logowania() -> bytes | None:
    """Strona logowania Jarva (plik obok wtyczki) albo None, gdy jej nie ma: wtedy idzie strona Hermesa."""
    try:
        return STRONA_LOGOWANIA.read_bytes()
    except OSError:
        _log.warning("panel w sieci: brak %s, prosty formularz", STRONA_LOGOWANIA.name)
        return None


def ze_znacznikami(html: bytes) -> bytes:
    """Znaczniki aplikacji (manifest, ikona, tryb pełnoekranowy na iPhonie) zaraz po `<head>`; raz."""
    if b"apple-mobile-web-app-capable" in html:
        return html
    return re.sub(rb"(<head[^>]*>)", lambda m: m.group(1) + ZNACZNIKI_APLIKACJI, html, count=1, flags=re.I)


_SKRYPT_STARTOWY = re.compile(rb"<script>(?=[^<]*window\.__HERMES_BASE_PATH__=)")


def klucz_sesji() -> str | None:
    """Klucz sesji dashboardu tego procesu (hermes_cli.web_server._SESSION_TOKEN) albo None poza Hermesem."""
    try:
        from hermes_cli import web_server  # noqa: PLC0415
    except ImportError:
        return None
    return getattr(web_server, "_SESSION_TOKEN", None) or None


def z_kluczem_sesji(html: bytes, klucz: str | None) -> bytes:
    """Strona panelu z kluczem sesji w skrypcie startowym Hermesa (`window.__HERMES_SESSION_TOKEN__`), z którego front
    Jarva bierze nagłówek X-Hermes-Session-Token (hq/web/src/10-api.js). Hermes 1.0 nie wpisuje go już do strony
    dashboardu (hermes_cli/web_server_surface.py: `html_token` tylko dla nasłuchu bramy), więc dopisujemy go tam, gdzie
    wpisywał go dotąd: klientowi z tego komputera (TokenLokalnie) i sesji zalogowanej w sieci (Bramka). Strona, która
    klucz już ma albo nie ma skryptu startowego (logowanie), zostaje bez zmian."""
    if not klucz or b"__HERMES_SESSION_TOKEN__" in html:
        return html
    wstawka = b"<script>window.__HERMES_SESSION_TOKEN__=" + json.dumps(klucz).replace("</", "<\\/").encode() + b";"
    return _SKRYPT_STARTOWY.sub(lambda _m: wstawka, html, count=1)


def przerob_html(send, przerob: Callable[[bytes], bytes]):
    """`send` ASGI, w którym strona HTML (200, cała w pamięci) przechodzi przez `przerob`; reszta bez zmian i bez
    buforowania."""
    stan: dict = {}

    async def wyslij(wiadomosc: dict) -> None:
        if wiadomosc.get("type") == "http.response.start":
            h = dict(wiadomosc.get("headers") or ())
            if wiadomosc.get("status") == 200 and h.get(b"content-type", b"").startswith(b"text/html"):
                stan["start"], stan["czesci"] = wiadomosc, []
                return
            await send(wiadomosc)
            return
        if "start" not in stan:
            await send(wiadomosc)
            return
        stan["czesci"].append(wiadomosc.get("body") or b"")
        if wiadomosc.get("more_body"):
            return
        tresc = przerob(b"".join(stan["czesci"]))
        start = stan.pop("start")
        naglowki = [(k, v) for k, v in start.get("headers") or () if k.lower() != b"content-length"]
        await send({**start, "headers": naglowki + [(b"content-length", str(len(tresc)).encode())]})
        await send({"type": "http.response.body", "body": tresc})
    return wyslij


class TokenLokalnie:
    """ASGI w aplikacji Hermesa: strona HTML dla klienta z tego komputera (nasłuch 127.0.0.1) dostaje klucz sesji
    (z_kluczem_sesji). Żądania z sieci przychodzą przez Bramkę z adresem klienta z sieci, więc tu nic nie dostają:
    stronę zalogowanej sesji uzupełnia Bramka, a strony publiczne (logowanie) zostają bez klucza."""

    def __init__(self, app, klucz: Callable[[], str | None] = klucz_sesji):
        self.app, self.klucz = app, klucz

    async def __call__(self, scope: dict, receive, send) -> None:
        if (scope.get("type") != "http" or scope.get("method") != "GET"
                or (scope.get("client") or ("",))[0] not in ("127.0.0.1", "::1")):
            await self.app(scope, receive, send)
            return
        # W trybie lokalnym znaczniki script i link korzystają ze statycznej kopii Hermesa,
        # nie z trasy API Jarva. Nie zmieniamy sposobu dostępu do plików ani danych sesji.
        sciezka = scope.get("path", "")
        if _PAKIET.fullmatch(sciezka) or _REACT.fullmatch(sciezka):
            send = Bramka._gzip(scope, send)
        await self.app(scope, receive, przerob_html(send, lambda html: z_kluczem_sesji(html, self.klucz())))


def podepnij_klucz_lokalnie(log: Callable[[str], None]) -> bool:
    """Dokłada TokenLokalnie do aplikacji dashboardu (raz na proces, przed jej startem); False poza Hermesem."""
    try:
        app = _hermes_app()
    except ImportError:
        return False
    if getattr(app.state, "jarvo_klucz_lokalnie", False):
        return True
    try:
        app.add_middleware(TokenLokalnie)
    except RuntimeError as e:                    # aplikacja już wystartowała (wtyczka wczytana po starcie)
        log(f"panel: klucz sesji na stronie lokalnej niepodpięty ({e})")
        return False
    app.state.jarvo_klucz_lokalnie = True
    return True


def bezpieczny_next(sciezka: str, zapytanie: str) -> str:
    """Cel po zalogowaniu (jak is_safe_next_path Hermesa): ścieżka strony, nie /api i nie trasy logowania. `\\`
    przeglądarka czyta jak `/`, a znaki sterujące pomija, więc `/\\zly.example` to obca strona."""
    if not sciezka.startswith("/") or sciezka.startswith("//") or sciezka == "/api" or sciezka.startswith("/api/"):
        return ""
    if _MYLACY_ZNAK.search(sciezka):
        return ""
    if sciezka.startswith(("/login", "/auth/")):
        return ""
    return sciezka + (f"?{zapytanie}" if zapytanie else "")


class Bramka:
    """ASGI przed aplikacją Hermesa na nasłuchu sieci (docstring modułu). `hosty`: dokładne nazwy dozwolone
    w Host i Origin (adres Tailscale, nazwa MagicDNS); `lokalny`: autorytet loopbacku, np. "127.0.0.1:9119";
    `https`: nazwa MagicDNS, gdy panel jest też pod https://<nazwa>/ (tailscale serve): strony otwarte po http
    dostają wtedy 302 na ten sam adres po https."""

    wpusc: Callable[[dict], Any] | None = None       # żądanie, które przechodzi bez sesji (bilety.Bilety.z_zadania)

    def __init__(self, app, sesje: Sesje, hosty: set[str] | frozenset[str], lokalny: str, https: str = ""):
        self.app, self.sesje, self.lokalny, self.https = app, sesje, lokalny, https
        self.hosty = frozenset(h.lower() for h in hosty if h)
        self._zle_klucze: dict[str, list[float]] = {}     # adres klienta -> czasy złych kluczy z ostatniej minuty

    # -- pomocnicze
    def _naglowek(self, scope: dict, nazwa: bytes) -> str:
        for k, v in scope.get("headers") or ():
            if k == nazwa:
                return v.decode("latin-1")
        return ""

    async def _logowanie(self, scope: dict, receive, send) -> None:
        """`POST /auth/password-login` {password, next}: klucz jednorazowy na ciasteczka sesji; odpowiedź w kształcie
        trasy Hermesa ({"ok", "next"}; 401 zły klucz, 429 za dużo prób)."""
        klient = str((scope.get("client") or ("",))[0])
        teraz = time.monotonic()
        proby = [t for t in self._zle_klucze.get(klient, ()) if teraz - t < 60]
        if len(proby) >= PROBY_LOGOWANIA:
            await self._json(send, 429, {"detail": "Za dużo prób logowania. Odczekaj chwilę."})
            return
        tresc = b""
        while len(tresc) <= 8192:
            w = await receive()
            if w.get("type") != "http.request":
                return
            tresc += w.get("body") or b""
            if not w.get("more_body"):
                break
        try:
            dane = json.loads(tresc) if len(tresc) <= 8192 else None
        except ValueError:
            dane = None
        if not isinstance(dane, dict):
            await self._json(send, 400, {"detail": "Oczekiwany JSON z polem password"})
            return
        sesja = await asyncio.to_thread(self.sesje.zaloguj, str(dane.get("password") or ""))
        if sesja is None:
            if len(self._zle_klucze) > 1024:
                self._zle_klucze.clear()
            self._zle_klucze[klient] = [*proby, teraz]
            await self._json(send, 401, {"detail": "Invalid credentials"})
            return
        nastepny = urlsplit(str(dane.get("next") or ""))
        cel = bezpieczny_next(nastepny.path, nastepny.query) if not nastepny.netloc and not nastepny.scheme else ""
        tresc = json.dumps({"ok": True, "next": cel or "/"}).encode()
        await self._odpowiedz(send, 200, tresc, b"application/json; charset=utf-8", ustaw_ciastka(sesja))

    def _origin_dobry(self, origin: str) -> bool:
        if not origin:
            return True
        schemat, _, reszta = origin.partition("://")
        return schemat in ("http", "https") and nazwa_hosta(reszta) in self.hosty

    def _na_https(self, scope: dict, sciezka: str) -> bool:
        """Otwarcie strony (dokument, nie API, zasób ani WebSocket) po http, nie przez tailscale serve (ten wysyła
        X-Forwarded-Proto: https)."""
        if scope.get("method") not in ("GET", "HEAD") or sciezka.startswith("/api/"):
            return False
        if self._naglowek(scope, b"x-forwarded-proto").lower() == "https":
            return False
        cel = self._naglowek(scope, b"sec-fetch-dest")
        return cel == "document" if cel else "text/html" in self._naglowek(scope, b"accept")

    def _jak_lokalne(self, scope: dict, klient_lokalny: bool) -> dict:
        lokalny = self.lokalny.encode("latin-1")
        naglowki = []
        for k, v in scope.get("headers") or ():
            if k in NAGLOWKI_POSREDNIKA:
                continue
            if k == b"host":
                v = lokalny
            elif k == b"origin":
                v = b"http://" + lokalny
            naglowki.append((k, v))
        nowy = dict(scope)
        nowy["headers"] = naglowki
        host, _, port = self.lokalny.rpartition(":")
        nowy["server"] = (host, int(port) if port.isdigit() else 80)
        if klient_lokalny:
            nowy["client"] = ("127.0.0.1", (scope.get("client") or ("", 0))[1])
        return nowy

    def _sesja(self, scope: dict, *, odswiez: bool) -> tuple[dict | None, dict | None]:
        """(sesja, nowa sesja do ciasteczek po odświeżeniu) z ciasteczek żądania."""
        c = ciasteczka(self._naglowek(scope, b"cookie"))
        at, rt = _ciastko(c, CIASTKO_AT), _ciastko(c, CIASTKO_RT)
        if at:
            s = self.sesje.sprawdz(at)
            if s is not None:
                return s, None
        if rt:
            if not odswiez:                       # WebSocket nie ustawi ciasteczek: ważny RT wystarcza
                t = self.sesje.odczytaj(rt, "odswiezenie")
                return (({"kto": str(t.get("kto") or ""), "wygasa": t["wygasa"]}, None) if t else (None, None))
            nowa = self.sesje.odswiez(rt)
            if nowa is not None:
                return nowa, nowa
        return None, None

    @staticmethod
    async def _odpowiedz(send, kod: int, tresc: bytes, typ: bytes, dodatkowe=()) -> None:
        await send({"type": "http.response.start", "status": kod,
                    "headers": [(b"content-type", typ), (b"content-length", str(len(tresc)).encode()),
                                (b"cache-control", b"no-store"), *dodatkowe]})
        await send({"type": "http.response.body", "body": tresc})

    async def _json(self, send, kod: int, dane: dict) -> None:
        await self._odpowiedz(send, kod, json.dumps(dane, ensure_ascii=False).encode(),
                              b"application/json; charset=utf-8")

    async def _bez_sesji(self, scope: dict, send) -> None:
        sciezka = scope.get("path") or "/"
        nastepny = bezpieczny_next(sciezka, (scope.get("query_string") or b"").decode("latin-1"))
        logowanie = f"/login?next={quote(nastepny, safe='')}" if nastepny else "/login"
        if sciezka.startswith("/api/") or scope.get("method") not in ("GET", "HEAD"):
            await self._json(send, 401, {"error": "unauthenticated", "detail": "Unauthorized",
                                         "login_url": logowanie, "jarvo": "panel-siec"})
            return
        await self._odpowiedz(send, 302, b"", b"text/plain; charset=utf-8", [(b"location", logowanie.encode())])

    # -- ASGI
    async def __call__(self, scope: dict, receive, send) -> None:
        typ = scope.get("type")
        if typ not in ("http", "websocket"):
            return
        ws = typ == "websocket"
        if nazwa_hosta(self._naglowek(scope, b"host")) not in self.hosty:
            if ws:
                await send({"type": "websocket.close", "code": 1008})
            else:
                await self._json(send, 400, ODMOWA_HOSTA)
            return
        if not self._origin_dobry(self._naglowek(scope, b"origin")):
            if ws:
                await send({"type": "websocket.close", "code": 1008})
            else:
                await self._json(send, 403, {"detail": "Origin spoza panelu Jarva"})
            return
        sciezka = scope.get("path") or "/"
        if ws:
            sesja, _ = self._sesja(scope, odswiez=False)
            if sesja is None:
                await send({"type": "websocket.close", "code": 1008})
                return
            await self.app(self._jak_lokalne(scope, klient_lokalny=True), receive, send)
            return
        if self.https and self._na_https(scope, sciezka):
            # adres tak, jak przyszedł (rozkodowany gubił %3F i %23), litery spoza ASCII procentowo: nagłówek ich nie niesie
            surowa, zapytanie = scope.get("raw_path") or b"", scope.get("query_string") or b""
            adres = surowa if surowa.startswith(b"/") else quote(sciezka).encode()
            cel = f"https://{self.https}{quote(adres + (b'?' + zapytanie if zapytanie else b''), safe=_DRUKOWALNE)}"
            await self._odpowiedz(send, 302, b"", b"text/plain; charset=utf-8", [(b"location", cel.encode("ascii"))])
            return
        wyslij = self._gzip(scope, send)
        if scope.get("method") in ("GET", "HEAD") and (sciezka in IKONY or sciezka == MANIFEST_SCIEZKA):
            try:
                tresc, rodzaj = ((IKONY[sciezka].read_bytes(), b"image/png") if sciezka in IKONY
                                 else (MANIFEST, b"application/manifest+json"))
            except OSError:
                await self._json(send, 404, {"detail": "Not Found"})
                return
            await self._odpowiedz(wyslij, 200, tresc, rodzaj, [(b"cache-control", b"public, max-age=86400")])
            return
        if sciezka in TRASY_LOGOWANIA:
            metoda = scope.get("method")
            if sciezka == "/login" and metoda in ("GET", "HEAD"):
                await self._odpowiedz(wyslij, 200, ze_znacznikami(strona_logowania() or PROSTE_LOGOWANIE),
                                      b"text/html; charset=utf-8")
            elif sciezka == "/auth/password-login" and metoda == "POST":
                await self._logowanie(scope, receive, send)
            elif sciezka == "/auth/logout" and metoda in ("GET", "POST"):
                await self._odpowiedz(send, 302, b"", b"text/plain; charset=utf-8",
                                      [(b"location", b"/login"), *skasuj_ciastka()])
            else:
                await self._json(send, 405, {"detail": "Method Not Allowed"})
            return
        if publiczna(sciezka):
            await self.app(self._jak_lokalne(scope, klient_lokalny=False), receive, self._bez_strony(wyslij))
            return
        if self.wpusc is not None and self.wpusc(scope):         # bilet jednego pliku: Safari z ikony nie ma ciasteczek
            await self.app(self._jak_lokalne(scope, klient_lokalny=False), receive, send)
            return
        sesja, nowa = self._sesja(scope, odswiez=True)
        if sesja is None:
            await self._bez_sesji(scope, send)
            return
        wyslij = self._html_aplikacji(wyslij)
        await self.app(self._jak_lokalne(scope, klient_lokalny=False), receive,
                       self._z_ciastkami(wyslij, nowa) if nowa else wyslij)

    @staticmethod
    def _html_aplikacji(send):
        """Strona HTML panelu dla zalogowanej sesji: klucz sesji dashboardu (z_kluczem_sesji) i znaczniki aplikacji
        na ekranie początkowym telefonu."""
        return przerob_html(send, lambda html: ze_znacznikami(z_kluczem_sesji(html, klucz_sesji())))

    @staticmethod
    def _bez_strony(send):
        """Zasób statyczny bez sesji: brak pliku w /fonts/ albo /ds-assets/ Hermes odsyła jako index.html SPA (z tokenem
        sesji trybu loopback), więc każdą stronę HTML zamieniamy na 404."""
        async def wyslij(wiadomosc: dict) -> None:
            if wiadomosc.get("type") == "http.response.start":
                typ = dict(wiadomosc.get("headers") or ()).get(b"content-type", b"")
                if typ.startswith(b"text/html"):
                    wyslij.odrzucone = True
                    await Bramka._odpowiedz(send, 404, b'{"detail":"Not Found"}', b"application/json")
                    return
            elif getattr(wyslij, "odrzucone", False):
                return
            await send(wiadomosc)
        return wyslij

    @staticmethod
    def _gzip(scope: dict, send):
        """Kompresja gzip w sieci (pierwsze wyświetlenie na Macu i telefonie: front Hermesa to ok. 2,7 MB JS i CSS
        bez kompresji, Hermes nie kompresuje). Tylko GET z Accept-Encoding gzip i tylko pełne odpowiedzi 200 z
        Content-Length (pliki, JSON, HTML); strumienie (SSE, odpowiedzi bez długości) idą bez zmian i bez
        buforowania. Skompresowane pliki /assets/ (niezmienne, nazwa z hashem) zostają w pamięci."""
        if scope.get("method") != "GET":
            return send
        sciezka = scope.get("path", "")
        pakiet = _PAKIET.fullmatch(sciezka)
        react = _REACT.fullmatch(sciezka)
        typy = GZIP_TYPY
        if pakiet or react:
            typy = (b"text/css",) if pakiet and pakiet[2] == "css" else (b"text/javascript", b"application/javascript")
        kompresja = False
        for k, v in scope.get("headers") or ():
            if k == b"range":
                return send
            if k == b"accept-encoding":
                for wpis in v.lower().split(b","):
                    kod, _, parametr = wpis.strip().partition(b";")
                    if kod.strip() == b"gzip":
                        kompresja = not re.fullmatch(rb"\s*q\s*=\s*0(?:\.0*)?\s*", parametr)
        if not kompresja and not pakiet:
            return send
        start: dict = {}
        czesci: list[bytes] = []

        async def wyslij(wiadomosc: dict) -> None:
            typ = wiadomosc.get("type")
            if typ == "http.response.start":
                h = {k.lower(): v for k, v in wiadomosc.get("headers") or ()}
                dlugosc = h.get(b"content-length", b"")
                rodzaj = h.get(b"content-type", b"").split(b";")[0].strip()
                if (wiadomosc.get("status") == 200 and dlugosc.isdigit()
                        and GZIP_MIN <= int(dlugosc) <= GZIP_MAKS and b"content-encoding" not in h
                        and rodzaj in typy and b"content-range" not in h
                        and (not (pakiet or react) or b"set-cookie" not in h)):
                    start.update(wiadomosc)
                    start["_klucz"] = (scope.get("path"), dlugosc, h.get(b"etag", b""))
                    return
                await send(wiadomosc)
                return
            if typ != "http.response.body" or not start:
                await send(wiadomosc)
                return
            czesci.append(wiadomosc.get("body") or b"")
            if wiadomosc.get("more_body"):
                return
            klucz = start.pop("_klucz")
            tresc = b"".join(czesci)
            if pakiet:
                # Tylko kompletny plik z nazwą wynikającą z treści (hqbuild.zasob).
                # Odpowiedź błędu, inna wersja i fallback HTML nie są zasobami buildu.
                if len(tresc) != int(klucz[1]) or hashlib.sha256(tresc).hexdigest()[:12] != pakiet[1]:
                    await send(start)
                    await send({"type": "http.response.body", "body": tresc})
                    return
                start["headers"] = [(k, v) for k, v in start.get("headers") or () if k.lower() not in
                                    (b"cache-control", b"expires", b"pragma")]
                start["headers"].append((b"cache-control", b"private, max-age=31536000, immutable"))
            naglowki = start.get("headers") or ()
            if not any(k.lower() == b"vary" and b"accept-encoding" in v.lower() for k, v in naglowki):
                start["headers"] = naglowki = [*naglowki, (b"vary", b"Accept-Encoding")]
            if not kompresja:
                await send(start)
                await send({"type": "http.response.body", "body": tresc})
                return
            spakowane = _GZIP_PAMIEC.get(klucz)
            if spakowane is None:
                spakowane = (await asyncio.to_thread(gzip.compress, tresc, 6) if len(tresc) > 256 * 1024
                             else gzip.compress(tresc, 6))
                if str(klucz[0]).startswith("/assets/") and klucz[2]:
                    if len(_GZIP_PAMIEC) >= 64:
                        _GZIP_PAMIEC.pop(next(iter(_GZIP_PAMIEC)))
                    _GZIP_PAMIEC[klucz] = spakowane
            if len(spakowane) >= len(tresc):
                await send(start)
                await send({"type": "http.response.body", "body": tresc})
                return
            naglowki = [(k, v) for k, v in naglowki if k.lower() != b"content-length"]
            naglowki += [(b"content-encoding", b"gzip"),
                         (b"content-length", str(len(spakowane)).encode())]
            await send({**start, "headers": naglowki})
            await send({"type": "http.response.body", "body": spakowane})
        return wyslij

    @staticmethod
    def _z_ciastkami(send, sesja: dict):
        async def wyslij(wiadomosc: dict) -> None:
            if wiadomosc.get("type") == "http.response.start":
                wiadomosc = {**wiadomosc, "headers": [*(wiadomosc.get("headers") or ()), *ustaw_ciastka(sesja)]}
            await send(wiadomosc)
        return wyslij


# ---------------------------------------------------------------------------------------------- nasłuch w procesie

class Nasluch:
    """Serwer uvicorn na adresie sieci w pętli zdarzeń dashboardu (bez lifespanu: ten ma serwer główny)."""

    def __init__(self, serwer, gniazdo: socket.socket, zadanie: asyncio.Task):
        self.serwer, self.gniazdo, self.zadanie = serwer, gniazdo, zadanie

    async def zatrzymaj(self) -> None:
        self.serwer.should_exit = True
        try:
            await self.zadanie
        except BaseException:   # noqa: BLE001 - zamknięcie nasłuchu nie może zatrzymać dashboardu
            pass
        try:
            await self.serwer.shutdown(sockets=[self.gniazdo])
        except BaseException:   # noqa: BLE001
            pass


def gniazdo(adres: str, port: int) -> socket.socket:
    """Gniazdo TCP na (adres, port). POSIX: SO_REUSEADDR (szybki powrót po restarcie); Windows: SO_EXCLUSIVEADDRUSE
    (jak podgląd :9120, docs/NATYWNIE.md W10)."""
    rodzina = socket.AF_INET6 if ":" in adres else socket.AF_INET
    s = socket.socket(rodzina, socket.SOCK_STREAM)
    try:
        if os.name == "nt":
            s.setsockopt(socket.SOL_SOCKET, getattr(socket, "SO_EXCLUSIVEADDRUSE", -5), 1)
        else:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind((adres, port))
        s.setblocking(False)
    except BaseException:
        s.close()
        raise
    return s


async def uruchom_nasluch(app, adres: str, port: int) -> Nasluch:
    """Serwer uvicorn z `app` (Bramka) na gnieździe (adres, port); OSError = adres niedostępny albo port zajęty."""
    import uvicorn
    s = gniazdo(adres, port)
    try:
        try:
            from hermes_cli.web_server import _DESKTOP_ATTACHMENT_WS_MAX_BYTES as maks_ws
        except ImportError:
            maks_ws = 16 * 1024 * 1024
        konfig = uvicorn.Config(app, host=adres, port=port, lifespan="off", proxy_headers=False, log_config=None,
                                log_level="warning", ws_ping_interval=20.0, ws_ping_timeout=20.0,
                                ws_max_size=maks_ws, timeout_graceful_shutdown=ZAMKNIECIE, server_header=False)
        konfig.load()
        serwer = uvicorn.Server(konfig)
        serwer._jarvo_siec = True
        serwer.lifespan = konfig.lifespan_class(konfig)
        await serwer.startup(sockets=[s])
        if not serwer.started:
            raise OSError("uvicorn nie wystartował nasłuchu")
    except BaseException:
        s.close()
        raise
    return Nasluch(serwer, s, asyncio.get_running_loop().create_task(serwer.main_loop()))


def _hermes_app():
    from hermes_cli.web_server import app
    return app


async def _podglad(podglad: Callable[[str | None], None] | None, adres: str | None,
                   log: Callable[[str], None]) -> None:
    if podglad is None:
        return
    try:
        await asyncio.to_thread(podglad, adres)
    except Exception as e:  # noqa: BLE001 - podgląd stron w sieci nie zatrzymuje panelu w sieci
        log(f"panel w sieci: podgląd stron ({type(e).__name__})")


async def _petla(glowny, sc: Sciezki, log: Callable[[str], None],
                 podglad: Callable[[str | None], None] | None = None) -> None:
    """Ustawienia co CO_ILE s: włączony = nasłuch; zmiana adresu, wyłączenie albo koniec serwera głównego =
    zatrzymanie."""
    port = int(getattr(glowny.config, "port", 0) or 0)
    sesje = Sesje(sc)
    nasluch: Nasluch | None = None
    cel: tuple | None = None
    ostatni_blad = ""
    nastepny = 0.0
    while not glowny.should_exit:
        if time.monotonic() >= nastepny:
            nastepny = time.monotonic() + CO_ILE
            u = ustawienia(sc)
            nowy_cel = (u["adres"], port, u["nazwa"], u["https"]) if u["wlaczony"] and port else None
            if nowy_cel != cel and nasluch is not None:
                await nasluch.zatrzymaj()
                await _podglad(podglad, None, log)
                nasluch, cel = None, None
                log("panel w sieci: nasłuch zatrzymany")
                _zapisz_stan(sc, nasluch=False, adres=u["adres"], port=port, blad=None)
            if nowy_cel is not None and nasluch is None:
                adres, _, nazwa, https = nowy_cel
                hosty = {adres.lower(), *([nazwa] if nazwa else [])}
                try:
                    if sesje.sekret() is None:
                        raise OSError(f"brak sekretu sesji {sc.sekret} (jarvo panel siec on)")
                    nasluch = await uruchom_nasluch(Bramka(_hermes_app(), sesje, hosty, f"127.0.0.1:{port}",
                                                           https=nazwa if https else ""), adres, port)
                    cel, ostatni_blad = nowy_cel, ""
                    await _podglad(podglad, adres, log)
                    log(f"panel w sieci: słucham na http://{adres}:{port}" + (f" i http://{nazwa}:{port}"
                                                                              if nazwa else ""))
                    _zapisz_stan(sc, nasluch=True, adres=adres, nazwa=nazwa, port=port, blad=None,
                                 od=time.strftime("%Y-%m-%dT%H:%M:%S"))
                except (OSError, SystemExit) as e:
                    blad = f"{adres}:{port}: {getattr(e, 'strerror', None) or e}"
                    if blad != ostatni_blad:        # stan i dziennik tylko przy zmianie powodu, nie co 5 s
                        log(f"panel w sieci: nie słucham ({blad}); ponawiam co {int(CO_ILE)} s")
                        ostatni_blad = blad
                        _zapisz_stan(sc, nasluch=False, adres=adres, nazwa=nazwa, port=port, blad=blad)
            elif nowy_cel is None and cel is None and _json(sc.stan).get("nasluch"):
                _zapisz_stan(sc, nasluch=False, adres=u["adres"], port=port, blad=None)
        await asyncio.sleep(0.5)
    if nasluch is not None:
        await nasluch.zatrzymaj()
        await _podglad(podglad, None, log)
        _zapisz_stan(sc, nasluch=False, adres=cel[0] if cel else "", port=port, blad=None)


_ZADANIA: set = set()


def zahacz(jarvo_dir: Path | str, log: Callable[[str], None] | None = None,
           podglad: Callable[[str | None], None] | None = None) -> bool:
    """Owija `uvicorn.Server.startup`: po starcie serwera dashboardu rusza `_petla` na jego pętli zdarzeń
    (raz na proces). `podglad(adres | None)`: podgląd stron słucha też na adresie sieci, póki słucha panel.
    True = hak założony (bez uvicorn, np. w testach, False)."""
    try:
        import uvicorn  # noqa: PLC0415
    except ImportError:
        return False
    Server = uvicorn.Server
    Server._jarvo_siec_konfig = (Sciezki(jarvo_dir), log or (lambda linia: _log.info("%s", linia)), podglad)
    podepnij_klucz_lokalnie(Server._jarvo_siec_konfig[1])
    if getattr(Server.startup, "_jarvo_siec", False):
        return True
    oryginal = Server.startup

    async def startup(self, sockets=None):
        await oryginal(self, sockets=sockets)
        if not self.started or getattr(self, "_jarvo_siec", False) or _ZADANIA:
            return
        sc, zapis, podglad_siec = Server._jarvo_siec_konfig

        async def pilnuj():
            try:
                await _petla(self, sc, zapis, podglad_siec)
            except Exception as e:  # noqa: BLE001 - awaria trybu sieci nie zatrzymuje panelu
                zapis(f"panel w sieci: pętla zakończona błędem ({type(e).__name__})")
                _zapisz_stan(sc, nasluch=False, blad=f"awaria: {type(e).__name__}")

        _ZADANIA.add(asyncio.get_running_loop().create_task(pilnuj()))

    startup._jarvo_siec = True
    Server.startup = startup
    return True

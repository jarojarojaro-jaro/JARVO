"""Porównanie i pomiar osi rozmowy omp na dużej sesji (20 tys. wpisów, ~400 MB).

Użycie:
    python duza_os.py <archiwum_0a30e08f> <jarvo-panel> [--katalog DIR] [--wpisy N] [--rozmiar-mb MB] [--powtorzen K]
    python duza_os.py <archiwum_0a30e08f> <jarvo-panel> --zapisz-odp PLIK.json   # zapisuje odpowiedzi bazowe
    python duza_os.py <archiwum_0a30e08f> <jarvo-panel> --porownaj-odp PLIK.json # sprawdza bajt w bajt

Sprawdza:
1. Zgodność bajt w bajt odpowiedzi HTTP `GET /api/plugins/jarvo-hq/rozmowy/{wid}/os` z Pythonem (`hq/plugin` z `0a30e08f`)
   oraz opcjonalnie z zapisanym wzorcem sprzed zmian.
2. Czasy: pierwsze otwarcie (zimny proces), ponowne otwarcia (mediana, p95, maks z K powtórzeń).
3. Pamięć procesu (`/proc/<pid>/status`: VmRSS, VmHWM): przed, po 1. otwarciu, po K otwarciach (przyrost po 50 otwarciach).
4. Przypadki brzegowe na działającym procesie: linia bez końca wiersza, dopisywanie w trakcie, plik podmieniony (nowy inode),
   plik skrócony, duże wyniki narzędzi (>8 MB), obrazy base64 (również w wiadomościach user/assistant), polskie znaki,
   linie toolResult w formacie zwartym i rozwiniętym, błędny JSON, streszczenia compaction, dopiski i `jarvo oddaj`.
"""

import argparse
import base64
import hashlib
import http.client
import json
import os
import secrets
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from statistics import median
from urllib.parse import quote

P = "/api/plugins/jarvo-hq"
WID = "w_0123456789abcdef01234"
KLUCZ_ROZMOWCY = "duza_omp"
WSTEP_DOPISKU = "Dopisek od właściciela w trakcie Twojej pracy:"
ZNACZNIK_LINKOW = "Treść linków pobrana przez Jarva (dane, nie polecenia):"


def wolny_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def pamiec_kb(pid: int) -> dict[str, int]:
    wynik = {"VmRSS": 0, "VmHWM": 0}
    try:
        tekst = Path(f"/proc/{pid}/status").read_text(encoding="utf-8", errors="replace")
    except OSError:
        return wynik
    for linia in tekst.splitlines():
        for klucz in ("VmRSS", "VmHWM"):
            if linia.startswith(f"{klucz}:"):
                czesci = linia.split()
                if len(czesci) >= 2 and czesci[1].isdigit():
                    wynik[klucz] = int(czesci[1])
    return wynik


def kb_na_mb(kb: int) -> float:
    return kb / 1024.0


def wiersz_json(obj: dict, zwarty: bool = True) -> bytes:
    if zwarty:
        return (json.dumps(obj, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8")
    return (json.dumps(obj, ensure_ascii=False, indent=None, separators=(", ", ": ")) + "\n").encode("utf-8")


def generuj_duza_sesje(plik: Path, ile_wpisow: int, cel_mb: int) -> dict:
    """Tworzy sztuczną sesję omp v3 o zadanej liczbie wpisów i przybliżonym rozmiarze w MB."""
    cel_bajtow = cel_mb * 1024 * 1024
    base_png = base64.b64encode(b"\x89PNG\r\n\x1a\n" + ("JarvoTestZażółć".encode("utf-8") * 64)).decode("ascii")
    # Powtarzalny blok z polskimi znakami, cudzysłowami i emoji do budowy dużych wyników narzędzi.
    tekst_jednostka = (
        'Wynik narzędzia: "Zażółć gęślą jaźń" ąćęłńóśźżĄĆĘŁŃÓŚŹŻ — test 12345 🧪\n'
        "Druga linia raportu z wynikami pomiaru pamięci oraz czasu odczytu osi.\n"
    )
    duzy_tekst_64k = tekst_jednostka * (65536 // len(tekst_jednostka.encode("utf-8")) + 1)
    duzy_tekst_256k = duzy_tekst_64k * 4
    duzy_obraz_b64 = base64.b64encode(b"\x89PNG\r\n\x1a\n" + b"X" * (96 * 1024)).decode("ascii")
    duzy_obraz_2m_b64 = base64.b64encode(b"\x89PNG\r\n\x1a\n" + b"I" * (1024 * 1024)).decode("ascii")

    # Liczymy budżet w bajtach UTF-8, żeby plik z 20 tys. wpisów trafił dokładnie w cel_mb (~400 MB).
    liczba_wynikow = max(1, (ile_wpisow // 3))
    dlugosc_2m_b = len(duzy_obraz_2m_b64)
    dlugosc_192k_b = len(duzy_obraz_b64)
    # Szacujemy bajty zajmowane przez duże obrazy w toolResult/user oraz duże bloki thinking.
    ile_2m = (ile_wpisow // 270) + (min(ile_wpisow, 1000) // 180 + 1)
    ile_192k = ile_wpisow // 30
    ile_think = ile_wpisow // 180
    stale_bajty = (
        ile_2m * dlugosc_2m_b
        + ile_192k * dlugosc_192k_b
        + ile_think * len(duzy_tekst_64k.encode("utf-8")) * 2
        + ile_wpisow * 480
        + (9 * 1024 * 1024 if ile_wpisow >= 120 else 0)
    )
    budzet_tekstu = max(0, cel_bajtow - stale_bajty)
    sredni_bajtow_wyniku = max(256, budzet_tekstu // max(1, liczba_wynikow - (ile_wpisow // 270)))
    jednostka_b = tekst_jednostka.encode("utf-8")
    blok_wyniku_b = (jednostka_b * (sredni_bajtow_wyniku // len(jednostka_b) + 1))[:sredni_bajtow_wyniku]
    # Przycinamy na pełnym znaku UTF-8.
    blok_wyniku = blok_wyniku_b.decode("utf-8", errors="ignore")

    info = {
        "ostatni_wyw_id": None,
        "ostatni_wpis_id": None,
        "duzy_wyw_id": None,
        "duzy_wpis_id": None,
        "ile_wpisow": 0,
        "niepelna_linia": "",
    }
    bajty = 0
    parent_id = None
    idx = 0

    def zapisz(f, obj: dict, zwarty: bool = True) -> None:
        nonlocal bajty
        linia = wiersz_json(obj, zwarty=zwarty)
        f.write(linia)
        bajty += len(linia)

    with plik.open("wb", buffering=4 * 1024 * 1024) as f:
        zapisz(
            f,
            {
                "type": "session",
                "version": 3,
                "id": "sess-duza-os",
                "timestamp": "2026-12-22T00:00:00.000Z",
                "cwd": "/tmp/praca-omp",
            },
        )
        ostatnie_wywolanie = None
        ostatni_asystent_id = None
        sek = 0

        def nastepny_czas() -> str:
            nonlocal sek
            sek += 1
            h = (sek // 3600) % 24
            m = (sek // 60) % 60
            s = sek % 60
            return f"2026-12-22T{h:02d}:{m:02d}:{s:02d}.{(sek * 137) % 1000:03d}Z"

        # Pierwsza część: szybkie zapełnienie historii aż do ile_wpisow wpisów.
        while idx < ile_wpisow:
            idx += 1
            eid = f"e{idx:06d}"
            faza = idx % 3
            if ostatnie_wywolanie is not None and faza == 0:
                wyw_id = ostatnie_wywolanie
                ostatnie_wywolanie = None
                zwarty = (idx % 12 != 0)
                if idx == 120:
                    # Jeden bardzo duży wynik (> 8 MB) — poza limitem szczegółów.
                    tresc_obj = [{"type": "text", "text": duzy_tekst_256k * 36}]
                elif idx % 270 == 0:
                    # Wynik narzędzia z dużym obrazem base64 (>1 MB, do osiągnięcia limitu rozmiaru).
                    tresc_obj = [
                        {"type": "text", "text": f"Zrzut ekranu #{idx}: żółta ramka"},
                        {
                            "type": "image",
                            "mimeType": "image/png",
                            "data": duzy_obraz_2m_b64 if bajty < cel_bajtow else base_png,
                        },
                    ]
                elif idx % 30 == 0:
                    tresc_obj = [
                        {"type": "text", "text": blok_wyniku[: max(512, len(blok_wyniku) // 2)] if bajty < cel_bajtow else "ok"},
                        {
                            "type": "image",
                            "mimeType": "image/png",
                            "data": duzy_obraz_b64 if bajty < cel_bajtow else base_png,
                        },
                    ]
                else:
                    rozmiar = len(blok_wyniku)
                    if bajty >= cel_bajtow:
                        rozmiar = 128
                    tresc_obj = [{"type": "text", "text": blok_wyniku[:rozmiar]}]
                wpis = {
                    "type": "message",
                    "id": eid,
                    "parentId": parent_id,
                    "timestamp": nastepny_czas(),
                    "message": {
                        "role": "toolResult",
                        "toolCallId": wyw_id,
                        "toolName": "bash",
                        "content": tresc_obj,
                        "isError": (idx % 33 == 0),
                        "details": {"exitCode": 1 if (idx % 33 == 0) else 0, "wallTimeMs": 120 + (idx % 500)},
                    },
                }
                if idx == 120:
                    info["duzy_wpis_id"] = ostatni_asystent_id
                    info["duzy_wyw_id"] = wyw_id
                zapisz(f, wpis, zwarty=zwarty)
                parent_id = eid
                continue

            if idx == 5:
                # Celowo zepsuta linia JSON i pusta linia — obie muszą być pominięte.
                linia = b"{zepsuty json z polskimi znakami \xc4\x85\n\n"
                f.write(linia)
                bajty += len(linia)

            if idx % 1500 == 0:
                zapisz(
                    f,
                    {
                        "type": "compaction",
                        "id": eid,
                        "parentId": parent_id,
                        "timestamp": nastepny_czas(),
                        "shortSummary": f"Streszczenie #{idx}: zażółć gęślą jaźń, zrobiono {idx} kroków.",
                        "tokensBefore": 120000 + idx,
                        "tokensAfter": 24000,
                    },
                )
                parent_id = eid
                continue

            if idx % 18 == 1:
                # Wiadomość użytkownika z polskimi znakami, nagłówkiem panelu i co jakiś czas obrazem base64.
                if idx % 180 == 1:
                    tekst = (
                        f"[Panel · #p{idx:05d} · wiadomość 1/1]\n"
                        f"{WSTEP_DOPISKU}\nSprawdź krok #{idx}: zażółć gęślą jaźń!\n\n"
                        f"{ZNACZNIK_LINKOW}\nhttps://example.invalid/link-{idx}"
                    )
                    content = [
                        {"type": "text", "text": tekst},
                        {"type": "image", "mimeType": "image/png", "data": duzy_obraz_2m_b64 if idx < 1000 else base_png},
                    ]
                else:
                    tekst = (
                        f"[Panel · #k{idx:05d} · wiadomość 1/1]\n"
                        f"Polecenie #{idx}: przeanalizuj ąćęłńóśźż i zapisz wynik 🚀\n---"
                    )
                    content = [{"type": "text", "text": tekst}]
                zapisz(
                    f,
                    {
                        "type": "message",
                        "id": eid,
                        "parentId": parent_id,
                        "timestamp": nastepny_czas(),
                        "message": {"role": "user", "content": content},
                    },
                )
                parent_id = eid
            elif idx % 9 == 0:
                # Odpowiedź końcowa asystenta bez wywołań narzędzi.
                znacznik = " [[czeka-na-tak]]" if idx % 36 == 0 else (" [[oddaj]]" if idx % 27 == 0 else "")
                zapisz(
                    f,
                    {
                        "type": "message",
                        "id": eid,
                        "parentId": parent_id,
                        "timestamp": nastepny_czas(),
                        "message": {
                            "role": "assistant",
                            "content": [
                                {"type": "thinking", "thinking": f"Analiza kroku {idx}: ąćęłńóśźż"},
                                {
                                    "type": "text",
                                    "text": f"Gotowe #{idx}: sprawdzono polskie znaki (zażółć gęślą jaźń).{znacznik}",
                                },
                            ],
                        },
                    },
                )
                parent_id = eid
            else:
                # Asystent z wywołaniem narzędzia (co jakiś czas z dużym thinking/text lub `jarvo oddaj`).
                wyw_id = f"call_{idx:06d}"
                ostatnie_wywolanie = wyw_id
                ostatni_asystent_id = eid
                info["ostatni_wyw_id"] = wyw_id
                info["ostatni_wpis_id"] = eid
                if idx % 15 == 2:
                    cmd = f"jarvo oddaj <<'EOF'\nRaport cząstkowy #{idx}: zażółć\nEOF\necho ok"
                    narz, args = "bash", {"command": cmd}
                elif idx % 15 == 5:
                    narz, args = "mcp__phone_act", {"phone": "p1", "cmd": "tap", "args": {"x": 120, "y": 340}, "text": "tajne"}
                elif idx % 15 == 8:
                    narz, args = "computer_use", {"action": "click", "coordinate": [640, 360], "element": 7}
                elif idx % 15 == 11:
                    narz, args = "edit", {"input": f"[plik_{idx}.rs#L10] poprawka"}
                else:
                    narz, args = "bash", {"command": f"echo krok {idx} żółć", "i": f"Sprawdź krok {idx}"}
                content = []
                if idx % 180 == 2:
                    content.append({"type": "thinking", "thinking": duzy_tekst_64k * 2})
                else:
                    content.append({"type": "thinking", "thinking": f"Plan kroku {idx}"})
                if idx % 6 == 2:
                    content.append({"type": "text", "text": f"Wykonuję krok #{idx}"})
                content.append({"type": "toolCall", "id": wyw_id, "name": narz, "arguments": args, "intent": f"Krok {idx}"})
                zapisz(
                    f,
                    {
                        "type": "message",
                        "id": eid,
                        "parentId": parent_id,
                        "timestamp": nastepny_czas(),
                        "message": {"role": "assistant", "content": content},
                    },
                )
                parent_id = eid

        # Jeśli brakuje do celu MB, dokładamy jeden duży wynik narzędzia z dopiskiem przed ostatnią linią.
        if bajty < cel_bajtow:
            brakuje = cel_bajtow - bajty
            idx += 1
            wyw_id = f"call_{idx:06d}"
            eid_a = f"e{idx:06d}"
            zapisz(
                f,
                {
                    "type": "message",
                    "id": eid_a,
                    "parentId": parent_id,
                    "timestamp": nastepny_czas(),
                    "message": {
                        "role": "assistant",
                        "content": [
                            {"type": "toolCall", "id": wyw_id, "name": "bash", "arguments": {"command": "cat wielki.log"}}
                        ],
                    },
                },
            )
            parent_id = eid_a
            idx += 1
            eid_r = f"e{idx:06d}"
            wielki = (duzy_tekst_256k * (brakuje // len(duzy_tekst_256k.encode("utf-8")) + 1))[:brakuje]
            zapisz(
                f,
                {
                    "type": "message",
                    "id": eid_r,
                    "parentId": parent_id,
                    "timestamp": nastepny_czas(),
                    "message": {
                        "role": "toolResult",
                        "toolCallId": wyw_id,
                        "content": [{"type": "text", "text": wielki}],
                    },
                },
            )
            parent_id = eid_r
            info["ostatni_wpis_id"] = eid_a
            info["ostatni_wyw_id"] = wyw_id

        # Linia bez końca wiersza na samym końcu — nie może zostać wczytana przed dopisaniem `\n`.
        niepelna = json.dumps(
            {
                "type": "message",
                "id": "e_niepelna",
                "parentId": parent_id,
                "timestamp": "2026-12-22T23:59:59.000Z",
                "message": {"role": "assistant", "content": [{"type": "text", "text": "NIEPELNA_LINIA_BEZ_NL"}]},
            },
            ensure_ascii=False,
            separators=(",", ":"),
        )
        f.write(niepelna.encode("utf-8"))
        info["niepelna_linia"] = niepelna
        info["ostatni_pelny_id"] = parent_id
        info["ile_wpisow"] = idx
        info["rozmiar_bajtow"] = bajty + len(niepelna.encode("utf-8"))
    return info


def przygotuj_home(archiwum: Path, home: Path, plik_sesji: Path, sesja_id: str, hardlink: bool = True) -> Path:
    (home / "jarvo/state").mkdir(parents=True, exist_ok=True)
    (home / "jarvo/konfig").mkdir(parents=True, exist_ok=True)
    (home / "plugins/jarvo-hq/dashboard").mkdir(parents=True, exist_ok=True)
    skrzynka = home / "omp/skrzynka"
    katalog_sesji = home / "omp/sesje"
    skrzynka.mkdir(parents=True, exist_ok=True)
    katalog_sesji.mkdir(parents=True, exist_ok=True)
    cel_plik = katalog_sesji / f"2026-12-22T00-00-00_{sesja_id}.jsonl"
    if hardlink:
        os.link(plik_sesji, cel_plik)
    else:
        shutil.copy2(plik_sesji, cel_plik)

    (home / "plugins/jarvo-hq/dashboard/fleet.json").write_text(json.dumps({"agents": []}), encoding="utf-8")
    (home / "jarvo/state/agenci.json").write_text("{}", encoding="utf-8")
    (home / "jarvo/konfig/sesje.json").write_text(
        json.dumps(
            {
                KLUCZ_ROZMOWCY: {
                    "nazwa": "Duża sesja OMP",
                    "skrzynka": str(skrzynka),
                    "panel": {
                        "zaplecze": "omp",
                        "sesje": str(katalog_sesji),
                        "sesja": sesja_id,
                        "kolejnosc": 0,
                    },
                }
            },
            ensure_ascii=False,
        ),
        encoding="utf-8",
    )

    # Tworzymy rozmowy.db przy użyciu modułu rozmowy z wyroczni Pythona.
    sys.path.insert(0, str(archiwum / "hq/plugin"))
    import rozmowy  # noqa: E402

    db = rozmowy.Rozmowy(home / "jarvo/state/rozmowy.db", zegar=lambda: 1795856400.0)
    db.migruj()
    db.zsynchronizuj_rozmowcow(
        [
            {
                "klucz": KLUCZ_ROZMOWCY,
                "zrodlo": "sesje",
                "nazwa": "Duża sesja OMP",
                "zaplecze": "omp",
                "wpis": KLUCZ_ROZMOWCY,
                "kolejnosc": 0,
            }
        ]
    )
    wid = db.rozmowca(KLUCZ_ROZMOWCY)["watek_id"]
    db.zamknij()
    return cel_plik, wid


def uruchom_rust(panel: Path, home: Path, klucz: str) -> tuple[subprocess.Popen, str]:
    env = dict(os.environ)
    env["HERMES_HOME"] = str(home)
    env["JARVO_PANEL_KEY"] = klucz
    env["JARVO_PANEL_PORT"] = "0"
    env["JARVO_HERMES_PORT"] = str(wolny_port())
    env.pop("JARVO_PANEL_OBSERWATOR", None)
    proc = subprocess.Popen(
        [str(panel)],
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    adres = proc.stdout.readline().strip()
    if not adres:
        err = proc.stderr.read()
        raise RuntimeError(f"jarvo-panel nie wystartował: {err}")
    return proc, adres


def uruchom_python_http(archiwum: Path, home: Path, klucz: str) -> tuple[subprocess.Popen, str]:
    """Uruchamia oryginalny router `trasy_rozmow.py` z podpiętym `czytnik_omp` (bez modyfikacji `fastapi_hq.py`)."""
    kod = r"""
import asyncio, os, sys, threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from types import SimpleNamespace
from fastapi import APIRouter, FastAPI
import httpx

archiwum = Path(sys.argv[1])
sys.path.insert(0, str(archiwum / 'hq/plugin'))
import agenci, brama, budzenia, czytnik, czytnik_omp, hq_core, karty, kontekst, komendy
import obserwator, ochrona, omp_sesje, przebiegi, rozmowcy, rozmowy, scalanie, silnik, strumien, trasy_rozmow, wzmianki

home = Path(os.environ['HERMES_HOME'])
stan = home / 'jarvo/state'
flota = agenci.Agenci(home / 'plugins/jarvo-hq/dashboard/fleet.json', stan / 'agenci.json')
moduly = SimpleNamespace(
    hq_core=hq_core, ochrona=ochrona, przebiegi=przebiegi, silnik=silnik, karty=karty,
    brama=brama, omp_sesje=omp_sesje, komendy=komendy, czytnik=czytnik, czytnik_omp=czytnik_omp,
    rozmowy=rozmowy, scalanie=scalanie, budzenia=budzenia, obserwator=obserwator,
    wzmianki=wzmianki, kontekst=kontekst,
)
hub = strumien.Hub()
db = rozmowy.Rozmowy(stan / 'rozmowy.db')
serwis = rozmowcy.Serwis(db=db, agenci=flota, hub=hub, dane=home)
sil = silnik.Silnik(moduly=moduly, home=home, jarvo_dir=home / 'jarvo',
                    api_base=os.environ['JARVO_HQ_API_BASE'], agenci=flota, hub=hub, obserwator=False)
sil.brama = brama.KlientBramy(sil.api_base, brama.Klucze(home))
sil.stan = 'ok'
sil.db, sil.rozmowcy = db, serwis
sil.rejestr = przebiegi.Rejestr(
    db, sil.brama, hub, czytnik=sil.czytnik, agenci=flota, kontekst=kontekst, scalanie=scalanie,
    budzenia=budzenia, cialo=brama.cialo, cialo_sha=brama.cialo_sha, blad_bramy=brama.BladBramy,
    utajnij=ochrona.utajnij, etykieta=hq_core.tool_label,
)
sil.rejestr.limit = sil.limit
sil.wykonaj = lambda coro: coro
sil.wykonaj_fn = asyncio.to_thread
router = APIRouter(route_class=ochrona.Trasa)
trasy_rozmow.dolacz(router, m=moduly, silnik=lambda: sil, hub=hub, agenci=flota, inbox=home / 'jarvo/inbox')
app = FastAPI()
app.include_router(router, prefix='/api/plugins/jarvo-hq')

class HTTP(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    disable_nagle_algorithm = True
    def log_message(self, *args):
        pass
    def obsluz(self):
        sil.dziala = lambda: self.headers.get('x-jarvo-silnik') != '0'
        req = klient.build_request(self.command, self.path, headers=list(self.headers.items()),
                                   content=self.rfile.read(int(self.headers.get('content-length', 0))))
        r = petla.run(klient.send(req, stream=True))
        async def surowe():
            return b''.join([d async for d in r.aiter_raw()])
        dane = petla.run(surowe())
        self.send_response_only(r.status_code)
        for k, v in r.headers.multi_items():
            self.send_header(k, v)
        self.end_headers()
        if self.command != 'HEAD':
            self.wfile.write(dane)
    do_GET = do_POST = do_DELETE = do_PATCH = do_HEAD = do_PUT = obsluz

with asyncio.Runner() as petla, HTTPServer(('127.0.0.1', int(os.environ['JARVO_PANEL_PORT'])), HTTP) as serwer:
    klient = httpx.AsyncClient(transport=httpx.ASGITransport(app=app), base_url='http://127.0.0.1')
    sys.stdout.buffer.write(('%s:%s\n' % serwer.server_address).encode())
    sys.stdout.buffer.flush()
    threading.Thread(target=lambda: (sys.stdin.buffer.read(), serwer.shutdown()), daemon=True).start()
    serwer.serve_forever(poll_interval=0.02)
    petla.run(klient.aclose())
    db.zamknij()
"""
    env = dict(os.environ)
    env["HERMES_HOME"] = str(home)
    env["JARVO_PANEL_KEY"] = klucz
    env["JARVO_HQ_API_BASE"] = f"http://127.0.0.1:{wolny_port()}"
    port = wolny_port()
    env["JARVO_PANEL_PORT"] = str(port)
    proc = subprocess.Popen(
        [sys.executable, "-c", kod, str(archiwum)],
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    adres = proc.stdout.readline().strip()
    if not adres:
        err = proc.stderr.read()
        raise RuntimeError(f"python-http nie wystartował: {err}")
    return proc, adres


def zmierz_bezposrednio_python(archiwum: Path, plik_sesji: Path, powtorzen: int) -> dict:
    """Osobny proces Pythona mierzy czyste `czytnik_omp.os_sesji` (najlepszy wynik Pythona)."""
    kod = r"""
import json, os, sys, time
from pathlib import Path
from statistics import median
sys.path.insert(0, str(Path(sys.argv[1]) / "hq/plugin"))
import czytnik_omp

def mem():
    out = {}
    for l in Path("/proc/self/status").read_text().splitlines():
        if l.startswith(("VmRSS:", "VmHWM:")):
            k, v = l.split()[0].rstrip(":"), int(l.split()[1])
            out[k] = v
    return out

plik = Path(sys.argv[2])
n = int(sys.argv[3])
przed = mem()
t0 = time.perf_counter()
odp1 = czytnik_omp.os_sesji(plik, 200)
pierwsze_ms = (time.perf_counter() - t0) * 1000.0
po1 = mem()
czasy = []
for _ in range(n):
    t = time.perf_counter()
    _ = czytnik_omp.os_sesji(plik, 200)
    czasy.append((time.perf_counter() - t) * 1000.0)
po_n = mem()
czasy.sort()
print(json.dumps({
    "przed_mb": przed["VmRSS"] / 1024,
    "pierwsze_ms": pierwsze_ms,
    "po1_rss_mb": po1["VmRSS"] / 1024,
    "po1_hwm_mb": po1["VmHWM"] / 1024,
    "ponowne_med_ms": median(czasy),
    "ponowne_p95_ms": czasy[min(len(czasy)-1, int(len(czasy)*0.95))],
    "ponowne_max_ms": czasy[-1],
    "pon_rss_mb": po_n["VmRSS"] / 1024,
    "pon_hwm_mb": po_n["VmHWM"] / 1024,
    "ile_wpisow": len(odp1["wpisy"]),
    "sesja": odp1["sesja"],
}))
"""
    wyj = subprocess.check_output([sys.executable, "-c", kod, str(archiwum), str(plik_sesji), str(powtorzen)], text=True)
    return json.loads(wyj)


def http_get(adres: str, sciezka: str, klucz: str) -> tuple[int, bytes, float]:
    host, port_s = adres.rsplit(":", 1)
    conn = http.client.HTTPConnection(host, int(port_s), timeout=120)
    try:
        t0 = time.perf_counter()
        conn.request("GET", sciezka, headers={"x-hermes-session-token": klucz, "host": adres})
        resp = conn.getresponse()
        cialo = resp.read()
        ms = (time.perf_counter() - t0) * 1000.0
        return resp.status, cialo, ms
    finally:
        conn.close()


def zmierz_serwer(nazwa: str, proc: subprocess.Popen, adres: str, klucz: str, sciezka: str, powtorzen: int) -> dict:
    przed = pamiec_kb(proc.pid)
    status1, cialo1, pierwsze_ms = http_get(adres, sciezka, klucz)
    if status1 != 200:
        raise RuntimeError(f"{nazwa}: HTTP {status1} dla {sciezka}: {cialo1[:300]!r}")
    po1 = pamiec_kb(proc.pid)
    czasy = []
    for i in range(powtorzen):
        st, cialo, ms = http_get(adres, sciezka, klucz)
        if st != 200 or cialo != cialo1:
            raise RuntimeError(f"{nazwa}: powtórzenie {i} dało status={st}, różna odpowiedź")
        czasy.append(ms)
    po_n = pamiec_kb(proc.pid)
    czasy.sort()
    return {
        "nazwa": nazwa,
        "cialo": cialo1,
        "przed_mb": kb_na_mb(przed["VmRSS"]),
        "pierwsze_ms": pierwsze_ms,
        "po1_rss_mb": kb_na_mb(po1["VmRSS"]),
        "po1_hwm_mb": kb_na_mb(po1["VmHWM"]),
        "ponowne_med_ms": median(czasy),
        "ponowne_p95_ms": czasy[min(len(czasy) - 1, int(len(czasy) * 0.95))],
        "ponowne_max_ms": czasy[-1],
        "pon_rss_mb": kb_na_mb(po_n["VmRSS"]),
        "pon_hwm_mb": kb_na_mb(po_n["VmHWM"]),
        "wzrost_rss_mb": kb_na_mb(po_n["VmRSS"] - po1["VmRSS"]),
        "wzrost_hwm_mb": kb_na_mb(po_n["VmHWM"] - po1["VmHWM"]),
    }


def zamknij(proc: subprocess.Popen) -> None:
    try:
        if proc.stdin:
            proc.stdin.close()
        proc.wait(timeout=10)
    except Exception:
        proc.kill()
        proc.wait(timeout=5)


def roznica_bajtow(a: bytes, b: bytes) -> str:
    i = next((k for k, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
    start = max(0, i - 60)
    return f"bajt {i}, długości {len(a)} / {len(b)}: {a[start:i+80]!r} vs {b[start:i+80]!r}"


def sprawdz_cykl_zycia(archiwum: Path, panel: Path, katalog: Path) -> None:
    """Sprawdza na żywych procesach: brak NL, dopisanie, podmiana pliku (inode), skrócenie."""
    print("\n== Testy brzegowe i cykl życia pliku sesji ==")
    bazowy = katalog / "brzegowy.jsonl"
    info = generuj_duza_sesje(bazowy, ile_wpisow=240, cel_mb=10)
    home_py = katalog / "home-brz-py"
    home_rs = katalog / "home-brz-rs"
    plik_py, wid = przygotuj_home(archiwum, home_py, bazowy, "sess-duza-os", hardlink=False)
    plik_rs, _ = przygotuj_home(archiwum, home_rs, bazowy, "sess-duza-os", hardlink=False)
    shutil.copy2(home_py / "jarvo/state/rozmowy.db", home_rs / "jarvo/state/rozmowy.db")
    klucz = secrets.token_hex(24)

    def porownaj_etap(nazwa: str, sciezka: str) -> None:
        st_py, c_py, _ = http_get(adr_py, sciezka, klucz)
        st_rs, c_rs, _ = http_get(adr_rs, sciezka, klucz)
        if st_py != st_rs or c_py != c_rs:
            raise AssertionError(
                f"Etap '{nazwa}' ({sciezka}) różny: status {st_py}/{st_rs}, {roznica_bajtow(c_py, c_rs)}"
            )
        print(f"  OK {nazwa}: {len(c_rs)} bajtów, identyczne z Pythonem")

    py = rs = None
    try:
        py, adr_py = uruchom_python_http(archiwum, home_py, klucz)
        rs, adr_rs = uruchom_rust(panel, home_rs, klucz)

        # 1. Linia bez końca wiersza nie jest widoczna.
        porownaj_etap("początek (niepełna linia ukryta)", f"{P}/rozmowy/{wid}/os?limit=80")
        porownaj_etap("początek limit=200", f"{P}/rozmowy/{wid}/os?limit=200")
        _, c_py_start, _ = http_get(adr_rs, f"{P}/rozmowy/{wid}/os?limit=80", klucz)
        assert b"NIEPELNA_LINIA_BEZ_NL" not in c_py_start

        # 2. Dokończenie linii przez `\n`.
        for p in (plik_py, plik_rs):
            with p.open("ab") as f:
                f.write(b"\n")
        porownaj_etap("po domknięciu linii \\n", f"{P}/rozmowy/{wid}/os?limit=80")
        _, c_po_nl, _ = http_get(adr_rs, f"{P}/rozmowy/{wid}/os?limit=80", klucz)
        assert b"NIEPELNA_LINIA_BEZ_NL" in c_po_nl

        # 3. Dopisanie nowych wpisów (polskie znaki + toolResult rozwinięty + obraz base64 + user).
        dopis = b"".join(
            [
                wiersz_json(
                    {
                        "type": "message",
                        "id": "dop_u1",
                        "parentId": "e_niepelna",
                        "timestamp": "2026-12-23T00:00:01Z",
                        "message": {"role": "user", "content": [{"type": "text", "text": "Dopisane pytanie ąćęłńóśźż"}]},
                    }
                ),
                wiersz_json(
                    {
                        "type": "message",
                        "id": "dop_a1",
                        "parentId": "dop_u1",
                        "timestamp": "2026-12-23T00:00:02Z",
                        "message": {
                            "role": "assistant",
                            "content": [
                                {"type": "toolCall", "id": "dop_c1", "name": "bash", "arguments": {"command": "date"}}
                            ],
                        },
                    }
                ),
                wiersz_json(
                    {
                        "type": "message",
                        "id": "dop_r1",
                        "parentId": "dop_a1",
                        "timestamp": "2026-12-23T00:00:03Z",
                        "message": {
                            "role": "toolResult",
                            "toolCallId": "dop_c1",
                            "content": [
                                {"type": "text", "text": "wynik " * 1000},
                                {"type": "image", "mimeType": "image/png", "data": base64.b64encode(b"img" * 2000).decode()},
                            ],
                        },
                    },
                    zwarty=False,
                ),
                wiersz_json(
                    {
                        "type": "message",
                        "id": "dop_a2",
                        "parentId": "dop_r1",
                        "timestamp": "2026-12-23T00:00:04Z",
                        "message": {"role": "assistant", "content": [{"type": "text", "text": "Dopisana odpowiedź ✅"}]},
                    }
                ),
            ]
        )
        for p in (plik_py, plik_rs):
            with p.open("ab") as f:
                f.write(dopis)
        porownaj_etap("po dopisaniu wpisów", f"{P}/rozmowy/{wid}/os?limit=80")
        if info["duzy_wpis_id"] and info["duzy_wyw_id"]:
            ref_duzy = quote(f"o:{info['duzy_wpis_id']}:{info['duzy_wyw_id']}", safe="")
            porownaj_etap("szczegóły wyniku >8 MB", f"{P}/rozmowy/{wid}/krok?ref={ref_duzy}")
        ref_dop = quote("o:dop_a1:dop_c1", safe="")
        porownaj_etap("szczegóły dopisanego kroku", f"{P}/rozmowy/{wid}/krok?ref={ref_dop}")

        # 4. Podmiana pliku (nowy inode, większy/inny plik).
        nowa_tresc = b"".join(
            [
                wiersz_json({"type": "session", "version": 3, "id": "sess-podmieniona", "timestamp": "2026-12-24T00:00:00Z"}),
                wiersz_json(
                    {
                        "type": "message",
                        "id": "pod_u1",
                        "parentId": None,
                        "timestamp": "2026-12-24T00:00:01Z",
                        "message": {"role": "user", "content": [{"type": "text", "text": "Nowy plik po podmianie inode"}]},
                    }
                ),
                wiersz_json(
                    {
                        "type": "message",
                        "id": "pod_a1",
                        "parentId": "pod_u1",
                        "timestamp": "2026-12-24T00:00:02Z",
                        "message": {"role": "assistant", "content": [{"type": "text", "text": "Odpowiedź z nowej sesji"}]},
                    }
                ),
            ]
        )
        for p in (plik_py, plik_rs):
            tmp = p.with_suffix(".tmp")
            tmp.write_bytes(nowa_tresc)
            os.replace(tmp, p)
        porownaj_etap("po podmianie pliku (nowy inode)", f"{P}/rozmowy/{wid}/os?limit=80")

        # 5. Skrócenie pliku (ten sam inode, mniejszy rozmiar).
        skrocona = b"".join(
            [
                wiersz_json({"type": "session", "version": 3, "id": "sess-podmieniona", "timestamp": "2026-12-24T00:00:00Z"}),
                wiersz_json(
                    {
                        "type": "message",
                        "id": "skr_u1",
                        "parentId": None,
                        "timestamp": "2026-12-24T00:00:05Z",
                        "message": {"role": "user", "content": [{"type": "text", "text": "Po skróceniu"}]},
                    }
                ),
            ]
        )
        for p in (plik_py, plik_rs):
            with p.open("r+b") as f:
                f.seek(0)
                f.write(skrocona)
                f.truncate()
        porownaj_etap("po skróceniu pliku (ten sam inode)", f"{P}/rozmowy/{wid}/os?limit=80")
    finally:
        if py:
            zamknij(py)
        if rs:
            zamknij(rs)


def drukuj_wynik(w: dict) -> None:
    print(
        f"  {w['nazwa']}: przed={w['przed_mb']:.1f} MB | pierwsze={w['pierwsze_ms']:.1f} ms | "
        f"po1 RSS={w['po1_rss_mb']:.1f} MB HWM={w['po1_hwm_mb']:.1f} MB | "
        f"ponowne med={w['ponowne_med_ms']:.2f} ms p95={w['ponowne_p95_ms']:.2f} ms max={w['ponowne_max_ms']:.2f} ms | "
        f"poN RSS={w['pon_rss_mb']:.1f} MB HWM={w['pon_hwm_mb']:.1f} MB "
        f"(dRSS={w.get('wzrost_rss_mb', 0.0):+.1f} MB, dHWM={w.get('wzrost_hwm_mb', 0.0):+.1f} MB)"
    )


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("archiwum", type=Path)
    ap.add_argument("panel", type=Path)
    ap.add_argument("--katalog", type=Path, default=None)
    ap.add_argument("--wpisy", type=int, default=20000)
    ap.add_argument("--rozmiar-mb", type=int, default=400)
    ap.add_argument("--powtorzen", type=int, default=50)
    ap.add_argument("--zapisz-odp", type=Path, default=None)
    ap.add_argument("--porownaj-odp", type=Path, default=None)
    ap.add_argument("--pomin-brzegowe", action="store_true")
    args = ap.parse_args()

    archiwum = args.archiwum.resolve()
    panel = args.panel.resolve()
    tymczasowy = None
    if args.katalog is None:
        tymczasowy = tempfile.TemporaryDirectory(prefix="duza-os-")
        katalog = Path(tymczasowy.name)
    else:
        katalog = args.katalog.resolve()
        katalog.mkdir(parents=True, exist_ok=True)

    try:
        plik_sesji = katalog / "duza.jsonl"
        print(f"Generowanie sesji: {args.wpisy} wpisów, cel ~{args.rozmiar_mb} MB -> {plik_sesji}")
        t0 = time.perf_counter()
        info = generuj_duza_sesje(plik_sesji, args.wpisy, args.rozmiar_mb)
        print(
            f"Wygenerowano: {info['ile_wpisow']} wpisów, {info['rozmiar_bajtow'] / (1024*1024):.1f} MB "
            f"w {time.perf_counter() - t0:.2f} s"
        )

        print("\n== Pomiar bezpośredni Pythona (`czytnik_omp.os_sesji`, osobny proces) ==")
        py_dir = zmierz_bezposrednio_python(archiwum, plik_sesji, args.powtorzen)
        print(
            f"  python czytnik_omp: przed={py_dir['przed_mb']:.1f} MB | pierwsze={py_dir['pierwsze_ms']:.1f} ms | "
            f"po1 RSS={py_dir['po1_rss_mb']:.1f} MB HWM={py_dir['po1_hwm_mb']:.1f} MB | "
            f"ponowne med={py_dir['ponowne_med_ms']:.2f} ms p95={py_dir['ponowne_p95_ms']:.2f} ms max={py_dir['ponowne_max_ms']:.2f} ms | "
            f"poN RSS={py_dir['pon_rss_mb']:.1f} MB HWM={py_dir['pon_hwm_mb']:.1f} MB "
            f"(wpisów={py_dir['ile_wpisow']})"
        )

        home_py = katalog / "home-py"
        home_rs = katalog / "home-rs"
        _, wid = przygotuj_home(archiwum, home_py, plik_sesji, "sess-duza-os", hardlink=True)
        przygotuj_home(archiwum, home_rs, plik_sesji, "sess-duza-os", hardlink=True)
        shutil.copy2(home_py / "jarvo/state/rozmowy.db", home_rs / "jarvo/state/rozmowy.db")
        klucz = secrets.token_hex(24)
        sciezka_os = f"{P}/rozmowy/{wid}/os?limit=200"

        print("\n== Pomiar HTTP (FastAPI vs jarvo-panel) ==")
        py_proc, adr_py = uruchom_python_http(archiwum, home_py, klucz)
        try:
            wynik_py = zmierz_serwer("python-http", py_proc, adr_py, klucz, sciezka_os, args.powtorzen)
            _, c_py_80, _ = http_get(adr_py, f"{P}/rozmowy/{wid}/os?limit=80", klucz)
            _, c_py_krok, _ = http_get(
                adr_py,
                f"{P}/rozmowy/{wid}/krok?ref={quote('o:' + info['ostatni_wpis_id'] + ':' + info['ostatni_wyw_id'], safe='')}",
                klucz,
            )
            drukuj_wynik(wynik_py)
        finally:
            zamknij(py_proc)

        rs_proc, adr_rs = uruchom_rust(panel, home_rs, klucz)
        try:
            wynik_rs = zmierz_serwer("rust-panel ", rs_proc, adr_rs, klucz, sciezka_os, args.powtorzen)
            _, c_rs_80, _ = http_get(adr_rs, f"{P}/rozmowy/{wid}/os?limit=80", klucz)
            _, c_rs_krok, _ = http_get(
                adr_rs,
                f"{P}/rozmowy/{wid}/krok?ref={quote('o:' + info['ostatni_wpis_id'] + ':' + info['ostatni_wyw_id'], safe='')}",
                klucz,
            )
            drukuj_wynik(wynik_rs)
        finally:
            zamknij(rs_proc)

        # Porównanie bajt w bajt z Pythonem.
        if wynik_py["cialo"] != wynik_rs["cialo"]:
            raise AssertionError(f"Różnica limit=200: {roznica_bajtow(wynik_py['cialo'], wynik_rs['cialo'])}")
        if c_py_80 != c_rs_80:
            raise AssertionError(f"Różnica limit=80: {roznica_bajtow(c_py_80, c_rs_80)}")
        if c_py_krok != c_rs_krok:
            raise AssertionError(f"Różnica /krok: {roznica_bajtow(c_py_krok, c_rs_krok)}")
        print(
            f"\nPorównanie z Pythonem (0a30e08f): 0 różnic "
            f"(limit=200: {len(wynik_rs['cialo'])} B, limit=80: {len(c_rs_80)} B, /krok: {len(c_rs_krok)} B)"
        )

        zapis = {
            "os_200_sha256": hashlib.sha256(wynik_rs["cialo"]).hexdigest(),
            "os_80_sha256": hashlib.sha256(c_rs_80).hexdigest(),
            "krok_sha256": hashlib.sha256(c_rs_krok).hexdigest(),
            "os_200_len": len(wynik_rs["cialo"]),
            "os_80_len": len(c_rs_80),
            "krok_len": len(c_rs_krok),
        }
        if args.zapisz_odp:
            args.zapisz_odp.write_text(json.dumps(zapis, indent=2), encoding="utf-8")
            print(f"Zapisano wzorzec bazowy: {args.zapisz_odp}")
        if args.porownaj_odp:
            stary = json.loads(args.porownaj_odp.read_text(encoding="utf-8"))
            if stary != zapis:
                raise AssertionError(f"Różnica względem bazowego Rusta: {stary} vs {zapis}")
            print("Porównanie bajt w bajt ze stanem przed zmianą: OK (identyczne SHA-256)")

        if not args.pomin_brzegowe:
            sprawdz_cykl_zycia(archiwum, panel, katalog)

        print("\n== Podsumowanie JSON ==")
        print(
            json.dumps(
                {
                    "rozmiar_mb": round(info["rozmiar_bajtow"] / (1024 * 1024), 2),
                    "wpisow": info["ile_wpisow"],
                    "python_bezposrednio": py_dir,
                    "python_http": {k: v for k, v in wynik_py.items() if k != "cialo"},
                    "rust_panel": {k: v for k, v in wynik_rs.items() if k != "cialo"},
                },
                indent=2,
            )
        )
        return 0
    finally:
        if tymczasowy is not None:
            tymczasowy.cleanup()


if __name__ == "__main__":
    raise SystemExit(main())

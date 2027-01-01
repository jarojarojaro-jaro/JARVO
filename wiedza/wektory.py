#!/usr/bin/env python3
"""Usługa wektorów skarbca wiedzy: jeden ciepły model multilingual-e5-small na instalację (docs/WIEDZA.md §7, W4).

    python wektory.py serwuj --model <katalog e5-small> --stan <state> [--skarbiec <knowledge>] [--watki 4] [--port 0]
    python wektory.py sprawdz --model <katalog e5-small> [--watki 2] ["zdanie" …]

Działa w venvie narzędzi (numpy, onnxruntime, tokenizers z locka `narzedzia`) jako usługa nadzorcy `wektory`
(jarvo/nadzorca.py, Windows, macOS, Linux). Brama Hermesa i `jarvo chat` nie mają tych bibliotek, więc wtyczka
jarvo-wiedza, kompilacja i `wiedza.py` pytają usługę (wiedza.KlientWektorow): HTTP tylko na 127.0.0.1, port wybrany
przez system, token z `secrets` w nagłówku `Authorization: Bearer`; port, token, id modelu i PID usługa zapisuje przy
starcie w `<state>/wektory.json` (tylko właściciel pliku, zapis atomowy) i usuwa przy zatrzymaniu. Bez tokenu odpowiedź
401; treści zapytań nie trafiają do logu.

  GET  /zdrowie   {"model", "wymiar", "pid", "od"}
  POST /osadz     {"teksty": [...]} → {"model", "wymiar", "wektory": base64 float32 little-endian, wiersz na tekst}
  POST /szukaj    {"teksty": [...], "n": 30, "zakres": [...]} → {"model", "wymiar", "wyniki": [[ścieżka, kosinus], …]
                  albo null, gdy indeks nie ma wektorów tego modelu}: `n` notatek najbliższych tekstom (wynik notatki =
                  najlepszy tekst), malejąco, przy remisie po ścieżce, z `zakres` tylko z zakresu (wiedza.w_zakresie)

Ranking (/szukaj) liczy usługa: wektory notatek modelu z indeksu skarbca (`<state>/wiedza.db`, tabela `wektory`, ta sama,
którą czyta wiedza.Indeks.szukaj_wektorami) trzyma jako macierz numpy, więc pytanie to jedno mnożenie zamiast iloczynów
w czystym Pythonie bramy (MacierzWektorow: przeładowanie tylko po zmianie wektorów w bazie).

Osadzanie jak w pomiarze (2026-11-07): teksty z prefiksami e5 („query: ”, „passage: ”; dokłada je klient), do 512
tokenów, średnia ukrytych stanów po tokenach z maską, normalizacja L2; onnxruntime na CPU z `--watki` wątkami (2:
zasada właściciela, procesor najwyżej 80% z 4 rdzeni), na Windows bez zdarzeń telemetrii. Id modelu:
`multilingual-e5-small@<rewizja>` ze znacznika instalatora (.jarvo-model.json, jarvo/modele.py), a bez niego z sumy
pliku modelu; inny id = pełne przeliczenie wektorów. Z `--skarbiec` usługa po starcie nadrabia brakujące wektory
skarbca (Indeks.odswiez_wektory w osobnym wątku, z przerwą NADRABIANIE_PRZERWA_S między paczkami, żeby pierwsze
osadzanie po aktualizacji nie trzymało procesora na pełnych obrotach): zasiew przy instalacji biegnie, zanim usługa
wstanie. Połączenie bez zapytania przez 5 s jest zamykane (wątek nie wisi przed sprawdzeniem tokenu).
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import hmac
import http.server
import importlib.util
import json
import os
import secrets
import signal
import sqlite3
import sys
import threading
import time
from pathlib import Path
from typing import Callable

_HERE = Path(__file__).resolve().parent

NAZWA = "multilingual-e5-small"
PLIK_MODELU = "model_quantized.onnx"
PLIK_TOKENIZERA = "tokenizer.json"
ZNACZNIK = ".jarvo-model.json"         # jarvo/modele.py: rewizja i sumy plików z manifestu
MAX_TOKENOW = 512
WATKI = 2                              # wątki onnxruntime: procesor najwyżej 80% (4 rdzenie), także z bramą i agentami
NADRABIANIE_PRZERWA_S = 0.2           # przerwa między paczkami nadrabiania po starcie usługi
MAX_TEKSTOW = 64                       # na jedno zapytanie
MAX_ZNAKOW_TEKSTU = 8000               # dłuższy tekst i tak przytnie tokenizer (512 tokenów)
MAX_ZAPYTANIA_B = 2 << 20


def _lib():
    """wiedza.py obok (stała WEKTORY_STAN, zamien_plik, Indeks do nadrabiania); ten sam moduł co we wtyczce."""
    mod = sys.modules.get("jarvo_wiedza_lib")
    if mod is not None:
        return mod
    spec = importlib.util.spec_from_file_location("jarvo_wiedza_lib", _HERE / "wiedza.py")
    mod = importlib.util.module_from_spec(spec)
    sys.modules["jarvo_wiedza_lib"] = mod
    try:
        spec.loader.exec_module(mod)
    except BaseException:
        sys.modules.pop("jarvo_wiedza_lib", None)
        raise
    return mod


def _numpy():
    """numpy z venvu narzędzi albo None: SerwerWektorow z atrapą kodera w testach działa bez niego."""
    try:
        import numpy
    except ImportError:
        return None
    return numpy


def model_id(katalog: Path) -> str:
    """`multilingual-e5-small@<12 znaków rewizji>` ze znacznika instalatora, a bez znacznika (kopia ręczna) z sha256
    pliku modelu."""
    try:
        rewizja = str(json.loads((Path(katalog) / ZNACZNIK).read_text(encoding="utf-8")).get("rewizja") or "")
    except (OSError, ValueError, AttributeError):
        rewizja = ""
    if rewizja:
        return f"{NAZWA}@{rewizja[:12]}"
    h = hashlib.sha256()
    with open(Path(katalog) / PLIK_MODELU, "rb") as f:
        for kawalek in iter(lambda: f.read(1 << 20), b""):
            h.update(kawalek)
    return f"{NAZWA}@sha256-{h.hexdigest()[:12]}"


class ModelE5:
    """multilingual-e5-small w ONNX (Xenova, int8) z tokenizerem HF: wywołanie = bajty float32 little-endian
    znormalizowanych wektorów, wiersz na tekst."""

    def __init__(self, katalog: Path, watki: int = WATKI):
        import numpy as np
        import onnxruntime as ort
        from tokenizers import Tokenizer
        try:
            ort.disable_telemetry_events()          # koło Windows: dostawca ETW Microsoft.ML.ONNXRuntime
        except Exception:  # noqa: BLE001  (starsze API: model i tak działa)
            pass
        katalog = Path(katalog)
        self.np = np
        opcje = ort.SessionOptions()
        opcje.intra_op_num_threads = max(1, int(watki))
        opcje.inter_op_num_threads = 1
        opcje.enable_cpu_mem_arena = False      # bez areny pamięć po dużej paczce wraca (zmierzone: 0,55 zamiast 0,62 GB)
        self.sesja = ort.InferenceSession(str(katalog / PLIK_MODELU), opcje, providers=["CPUExecutionProvider"])
        self.wejscia = {i.name for i in self.sesja.get_inputs()}
        self.tok = Tokenizer.from_file(str(katalog / PLIK_TOKENIZERA))
        self.tok.enable_truncation(MAX_TOKENOW)
        self.tok.enable_padding()
        self.id = model_id(katalog) + "-single"
        self._dostep = threading.Condition()
        self._pytania = 0
        self._zajety = False
        self.wymiar = len(self(["query: test"])) // 4

    def __call__(self, teksty: list[str]) -> bytes:
        # Kwantyzacja zależy od pozostałych tekstów paczki. Notatka powinna mieć ten sam wektor
        # po pełnej odbudowie i po pojedynczej zmianie. Między notatkami pierwszeństwo ma pytanie.
        if all(t.startswith("passage: ") for t in teksty):
            return b"".join(self._kolejka([t], False) for t in teksty)
        return self._kolejka(teksty, True)

    def _kolejka(self, teksty: list[str], pytanie: bool) -> bytes:
        with self._dostep:
            self._pytania += pytanie
            try:
                self._dostep.wait_for(lambda: not self._zajety and (pytanie or not self._pytania))
                self._zajety = True
            finally:
                self._pytania -= pytanie
        try:
            return self._osadz(teksty)
        finally:
            with self._dostep:
                self._zajety = False
                self._dostep.notify_all()

    def _osadz(self, teksty: list[str]) -> bytes:
        np = self.np
        enc = self.tok.encode_batch(list(teksty))
        ids = np.array([e.ids for e in enc], dtype=np.int64)
        maska = np.array([e.attention_mask for e in enc], dtype=np.int64)
        wej = {"input_ids": ids, "attention_mask": maska}
        if "token_type_ids" in self.wejscia:
            wej["token_type_ids"] = np.zeros_like(ids)
        ukryte = self.sesja.run(None, wej)[0]                           # [teksty, tokeny, wymiar]
        m = maska[..., None].astype(np.float32)
        v = (ukryte * m).sum(1) / np.clip(m.sum(1), 1e-9, None)         # średnia po tokenach z maską
        v = v / np.clip(np.linalg.norm(v, axis=1, keepdims=True), 1e-12, None)
        return np.ascontiguousarray(v, dtype="<f4").tobytes()


class MacierzWektorow:
    """Wektory notatek modelu usługi z indeksu skarbca (`baza`: <state>/wiedza.db, tabela `wektory`) w pamięci usługi:
    macierz float64 [notatki, wymiar] z wierszami po ścieżce. Połączenie z bazą tylko do odczytu trzyma usługa; przed
    rankingiem PRAGMA data_version (zmienia ją zapis innego połączenia), a po jej zmianie odcisk wektorów modelu
    (ścieżki i hashe tekstu): macierz wczytywana od nowa tylko po zmianie wektorów, a nie po każdym zapisie indeksu
    (np. znacznik odświeżenia). Wątki serwera biorą macierz pod jednym zamkiem. Bez numpy (atrapa kodera w testach)
    ten sam ranking liczy wiedza.najblizsze_wektory na wierszach z bazy."""

    def __init__(self, baza: Path, model: str, wymiar: int):
        self.baza, self.model, self.wymiar = Path(baza).resolve(), model, int(wymiar)
        self.np = _numpy()
        self._zamek = threading.Lock()
        self._db: sqlite3.Connection | None = None
        self._wersja_aliasow = None
        self._aliasy = []
        self._wersja = None                                    # PRAGMA data_version przy ostatnim sprawdzeniu
        self._odcisk = None                                    # [(ścieżka, hash)] wczytanych wektorów
        self._sciezki: list[str] = []
        self._wektory = None                                   # macierz (numpy) albo [(ścieżka, bajty)]; None: brak wektorów
        self._zakresy: dict[tuple, object] = {}                # zakres → numery wierszy macierzy z zakresu

    def _wersja_bazy(self) -> int:
        if self._db is None:
            self._db = sqlite3.connect(self.baza.as_uri() + "?mode=ro", uri=True, timeout=5, check_same_thread=False)
        return self._db.execute("PRAGMA data_version").fetchone()[0]

    def rozwin_szkic(self, teksty: list[str]) -> list[str]:
        """Przygotuj tylko wektor. Właściwe pytanie zawsze wyznacza zakres, a inny tekst nie trafi w odcisk."""
        lib = _lib()
        with self._zamek:
            try:
                wersja = self._wersja_bazy()
                if wersja != self._wersja_aliasow:
                    self._aliasy = lib._wczytaj_aliasy(self._db)
                    self._wersja_aliasow = wersja
                aliasy = self._aliasy
            except sqlite3.Error:
                # Usługa startuje też przed założeniem indeksu i dla sesji bez aliasów.
                return teksty
        if not aliasy:
            return teksty
        return ['query: ' + lib._rozszerz_aliasy(t.removeprefix('query: '), aliasy) for t in teksty]

    def _aktualne(self) -> None:
        """Pod zamkiem: wektory zgodne z bazą (połączenie przy pierwszym rankingu, bo bazę zakłada indeks)."""
        wersja = self._wersja_bazy()
        if wersja == self._wersja:
            return
        zapytanie = "SELECT sciezka, hash{} FROM wektory WHERE model = ? ORDER BY sciezka"
        if self._db.execute(zapytanie.format(""), (self.model,)).fetchall() != self._odcisk:
            wiersze = self._db.execute(zapytanie.format(", wektor"), (self.model,)).fetchall()
            self._odcisk = [(s, h) for s, h, _b in wiersze]
            self._zakresy = {}
            if not wiersze:
                self._sciezki, self._wektory = [], None
            elif self.np is None:
                self._sciezki, self._wektory = [s for s, _h, _b in wiersze], [(s, b) for s, _h, b in wiersze]
            else:                                              # wiersz innego wymiaru pominięty jak w najblizsze_wektory
                dobre = [(s, b[:4 * self.wymiar]) for s, _h, b in wiersze if len(b) // 4 == self.wymiar]
                self._sciezki = [s for s, _b in dobre]
                self._wektory = self.np.frombuffer(b"".join(b for _s, b in dobre), dtype="<f4").reshape(
                    len(dobre), self.wymiar).astype(self.np.float64)
        self._wersja = wersja

    def _numery(self, zakres: tuple):
        """Pod zamkiem: numery wierszy macierzy z zakresu, rosnąco (zapamiętane do następnego wczytania)."""
        if zakres not in self._zakresy:
            if len(self._zakresy) >= 32:                       # zakres to agent biznesowy: kilka na instalację
                self._zakresy.clear()
            w_zakresie = _lib().w_zakresie
            self._zakresy[zakres] = self.np.array([i for i, s in enumerate(self._sciezki) if w_zakresie(s, zakres)],
                                                  dtype=self.np.intp)
        return self._zakresy[zakres]

    def najblizsze(self, pytania: bytes, n: int, zakres: tuple) -> list[list] | None:
        """[[ścieżka, kosinus]] `n` notatek najbliższych wektorom pytań (float32, wiersz na pytanie) jak
        wiedza.najblizsze_wektory; None, gdy baza nie ma wektorów tego modelu."""
        with self._zamek:
            self._aktualne()
            sciezki, wektory = self._sciezki, self._wektory
            numery = self._numery(zakres) if zakres and wektory is not None and self.np is not None else None
        if wektory is None:
            return None
        if self.np is None:
            lib = _lib()
            plaskie = lib.wektor_z_bajtow(pytania)
            return [[s, w] for s, w in lib.najblizsze_wektory(
                wektory, [plaskie[i:i + self.wymiar] for i in range(0, len(plaskie), self.wymiar)], n, zakres)]
        np = self.np
        q = np.frombuffer(pytania, dtype="<f4").reshape(-1, self.wymiar).astype(np.float64)
        # wektory znormalizowane: iloczyn = kosinus. einsum, nie `@`: BLAS liczy wiersze końcówki macierzy inną drogą, więc
        # dwa identyczne wektory (ten sam tekst) dostawały wyniki różne w ostatnim bicie i remis nie szedł po ścieżce
        wyniki = np.einsum("ij,kj->ik", wektory, q).max(axis=1)
        if numery is not None:
            wyniki = wyniki[numery]
        kolejnosc = np.argsort(-wyniki, kind="stable")[:n]     # malejąco, przy remisie po ścieżce (wiersze po ścieżce)
        return [[sciezki[i if numery is None else numery[i]], float(wyniki[i])] for i in kolejnosc]

    def zamknij(self) -> None:
        with self._zamek:
            if self._db is not None:
                self._db.close()
                self._db = None


class _Obsluga(http.server.BaseHTTPRequestHandler):
    server_version = "jarvo-wektory/1"
    sys_version = ""
    timeout = 5                                                # s na odczyt zapytania: bezczynne połączenie nie trzyma wątku

    def log_message(self, format: str, *args) -> None:     # noqa: A002  bez adresów i treści zapytań w logu
        pass

    def _odpowiedz(self, kod: int, dane: dict) -> None:
        tresc = json.dumps(dane, ensure_ascii=False).encode("utf-8")
        self.send_response(kod)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(tresc)))
        self.end_headers()
        self.wfile.write(tresc)

    def _token_ok(self) -> bool:
        return hmac.compare_digest(self.headers.get("Authorization", "").encode("utf-8", "replace"),
                                   f"Bearer {self.server.token}".encode("utf-8"))

    def _wpuszczony(self) -> bool:
        if self._token_ok():
            return True
        self._odpowiedz(401, {"blad": "brak tokenu"})
        return False

    def do_GET(self) -> None:                                  # noqa: N802
        if not self._wpuszczony():
            return
        if self.path != "/zdrowie":
            self._odpowiedz(404, {"blad": "nieznana ścieżka"})
            return
        s = self.server
        self._odpowiedz(200, {"model": s.model, "wymiar": s.wymiar, "pid": os.getpid(), "od": s.od})

    def _odrzuc_tresc(self) -> None:
        """Treść zapytania odrzuconego przed odczytem: przeczytana i pominięta, bo zamknięcie gniazda z nieprzeczytanymi
        danymi na Windows wysyła RST i klient zamiast odpowiedzi 401/404 dostaje ConnectionAbortedError (12.12 ci)."""
        try:
            dlugosc = int(self.headers.get("Content-Length") or 0)
        except ValueError:
            return
        if 0 < dlugosc <= MAX_ZAPYTANIA_B:
            try:
                self.rfile.read(dlugosc)
            except OSError:                                    # klient zerwał albo milczy ponad `timeout`
                pass

    def do_POST(self) -> None:                                 # noqa: N802
        if not self._token_ok():
            self._odrzuc_tresc()                               # najpierw treść, potem odpowiedź
            self._odpowiedz(401, {"blad": "brak tokenu"})
            return
        if self.path not in ("/osadz", "/szukaj", "/szkic"):
            self._odrzuc_tresc()
            self._odpowiedz(404, {"blad": "nieznana ścieżka"})
            return
        try:
            dlugosc = int(self.headers.get("Content-Length") or 0)
        except ValueError:
            dlugosc = -1
        if not 0 < dlugosc <= MAX_ZAPYTANIA_B:
            self._odpowiedz(413, {"blad": f"zapytanie od 1 B do {MAX_ZAPYTANIA_B} B"})
            return
        try:
            cialo = json.loads(self.rfile.read(dlugosc).decode("utf-8"))
        except ValueError:
            cialo = None
        except OSError:                                        # klient zerwał albo milczy ponad `timeout`
            return
        cialo = cialo if isinstance(cialo, dict) else {}
        teksty, n, zakres = cialo.get("teksty"), cialo.get("n"), cialo.get("zakres", [])
        if self.path == "/szkic":
            klucz, nr = cialo.get("klucz"), cialo.get("nr")
            if (not isinstance(klucz, str) or not 1 <= len(klucz) <= 64 or type(nr) is not int or nr < 0
                    or not isinstance(teksty, list) or len(teksty) > _lib().MAX_ZDAN
                    or not all(isinstance(t, str) and t.startswith("query: ") and len(t) <= MAX_ZNAKOW_TEKSTU for t in teksty)):
                self._odpowiedz(400, {"blad": "nieprawidłowy szkic"})
                return
            try:
                gotowe = self.server.szkic(klucz, nr, teksty)
            except (RuntimeError, ValueError):
                self._odpowiedz(500, {"blad": "błąd modelu"})
                return
            self._odpowiedz(200, {"model": self.server.model, "ok": gotowe})
            return
        if not isinstance(teksty, list) or not 0 < len(teksty) <= MAX_TEKSTOW or not all(isinstance(t, str) for t in teksty):
            self._odpowiedz(400, {"blad": f'{{"teksty": [napisy]}}, od 1 do {MAX_TEKSTOW}'})
            return
        szukaj = self.path == "/szukaj"
        if szukaj and (type(n) is not int or n < 1 or not isinstance(zakres, list) or not all(isinstance(z, str) for z in zakres)):
            self._odpowiedz(400, {"blad": '{"teksty": [napisy], "n": liczba od 1, "zakres": [napisy]}'})
            return
        try:
            bajty = self.server.pytanie([t[:MAX_ZNAKOW_TEKSTU] for t in teksty])
        except Exception as e:  # noqa: BLE001  błąd modelu: 500 dla tego zapytania, usługa działa dalej
            self.server.log(f"wektory: błąd osadzania: {type(e).__name__}: {e}"[:300])
            self._odpowiedz(500, {"blad": "błąd modelu"})
            return
        if not szukaj:
            self._odpowiedz(200, {"model": self.server.model, "wymiar": self.server.wymiar,
                                  "wektory": base64.b64encode(bajty).decode("ascii")})
            return
        try:
            wyniki = self.server.macierz.najblizsze(bajty, n, tuple(zakres))
        except Exception as e:  # noqa: BLE001  np. baza zajęta dłużej niż czas połączenia: 500, usługa działa dalej
            self.server.log(f"wektory: błąd szukania: {type(e).__name__}: {e}"[:300])
            self._odpowiedz(500, {"blad": "błąd indeksu"})
            return
        self._odpowiedz(200, {"model": self.server.model, "wymiar": self.server.wymiar, "wyniki": wyniki})


class SerwerWektorow(http.server.ThreadingHTTPServer):
    """Serwer HTTP na 127.0.0.1 (port 0 = wybiera system). `koder(teksty) -> bajty float32` to ModelE5 albo atrapa
    w testach; ranking /szukaj z wektorów indeksu <stan>/wiedza.db (MacierzWektorow); `zamknij()` usuwa
    state/wektory.json, jeśli nadal opisuje ten serwer."""

    daemon_threads = True

    def __init__(self, koder: Callable[[list[str]], bytes], model: str, wymiar: int, stan: str | Path, *, port: int = 0,
                 log: Callable[[str], None] = print):
        super().__init__(("127.0.0.1", port), _Obsluga)
        self.koder, self.model, self.wymiar, self.log = koder, model, int(wymiar), log
        self.token = secrets.token_urlsafe(32)
        self.od = round(time.time(), 1)
        self.stan = Path(stan)
        self.plik = self.stan / _lib().WEKTORY_STAN
        self.macierz = MacierzWektorow(self.stan / "wiedza.db", self.model, self.wymiar)
        self._szkice: dict[str, tuple[int, float, bytes, bytes]] = {}
        self._zamek_szkicow = threading.Lock()
        self._przygotowanie = threading.Semaphore(1)
        self._zapisz_stan()

    @staticmethod
    def _odcisk(teksty: list[str]) -> bytes:
        return hashlib.sha256(json.dumps(teksty, ensure_ascii=False).encode()).digest()

    def service_actions(self) -> None:
        # Wygaszamy też w spoczynku, bez następnego żądania.
        if self._szkice:
            with self._zamek_szkicow:
                granica = time.monotonic() - 30
                while self._szkice:
                    pierwszy = next(iter(self._szkice))
                    if self._szkice[pierwszy][1] > granica:
                        break
                    del self._szkice[pierwszy]

    def szkic(self, klucz: str, nr: int, teksty: list[str]) -> bool:
        # Klucz oznacza jedno pole pisania. Do kolejki nie odkładamy tekstu, a starsze żądanie
        # kończące się po wyczyszczeniu pola nie może przywrócić wyniku.
        with self._zamek_szkicow:
            if klucz in self._szkice and self._szkice[klucz][0] >= nr:
                return False
            self._szkice.pop(klucz, None)
            if len(self._szkice) >= 32:
                del self._szkice[next(iter(self._szkice))]
            wpis = self._szkice[klucz] = (nr, time.monotonic(), b"", b"")
        if not teksty:
            return True
        # Tylko przygotowanie czeka na poprzedni szkic, nigdy właściwe pytanie.
        lib = _lib()
        if not self._przygotowanie.acquire(timeout=lib.WEKTORY_CZAS_S):
            return False
        try:
            with self._zamek_szkicow:
                if self._szkice.get(klucz) is not wpis:
                    return False
            if any(lib.sekret_pamieci(t) for t in teksty):
                return False
            rozwiniete = self.macierz.rozwin_szkic(teksty)
            if rozwiniete != teksty and any(lib.sekret_pamieci(t) for t in rozwiniete):
                return False
            teksty = rozwiniete
            wektor = self.koder(teksty)
        finally:
            self._przygotowanie.release()
        with self._zamek_szkicow:
            if self._szkice.get(klucz) is wpis:
                self._szkice[klucz] = (nr, wpis[1], self._odcisk(teksty), wektor)
                return True
        return False

    def pytanie(self, teksty: list[str]) -> bytes:
        # Tylko czysty wektor identycznego wejścia modelu. Ranking, zakres agenta, aktualne
        # decyzje i treść notatek pobieramy dopiero we właściwej turze.
        if self._szkice and teksty[0].startswith("query: "):
            odcisk = self._odcisk(teksty)
            with self._zamek_szkicow:
                for _, ts, klucz, wektor in self._szkice.values():
                    if odcisk == klucz and time.monotonic() - ts < 30:
                        return wektor
        return self.koder(teksty)

    def _zapisz_stan(self) -> None:
        self.stan.mkdir(parents=True, exist_ok=True)
        tmp = self.plik.with_name(f"{self.plik.name}.{os.getpid()}.tmp")
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)     # token: tylko właściciel pliku (POSIX)
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as f:
            json.dump({"port": self.server_address[1], "token": self.token, "model": self.model, "wymiar": self.wymiar,
                       "pid": os.getpid(), "od": self.od}, f)
        _lib().zamien_plik(tmp, self.plik)

    def handle_error(self, request, client_address) -> None:
        """Klient zrezygnował (przekroczony czas przypomnienia, 0,3 s): zwykła rzecz, bez śladu w logu. Inny błąd:
        jedna linia z typem, bez treści zapytania."""
        blad = sys.exc_info()[1]
        if isinstance(blad, (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError)):
            return
        self.log(f"wektory: błąd obsługi zapytania: {type(blad).__name__}")

    def zamknij(self) -> None:
        self.server_close()
        self.macierz.zamknij()
        try:
            if json.loads(self.plik.read_text(encoding="utf-8")).get("token") == self.token:
                self.plik.unlink()
        except (OSError, ValueError, AttributeError):
            pass


class OsadzanieLokalne:
    """Ten sam interfejs co wiedza.KlientWektorow (`model`, `osadz`), ale bez HTTP: nadrabianie wektorów w usłudze."""

    def __init__(self, koder: Callable[[list[str]], bytes], model: str, wymiar: int):
        self.koder, self.model, self.wymiar = koder, model, int(wymiar)

    def osadz(self, teksty: list[str], czas_s: float | None = None):
        if not teksty:
            return []
        plaskie = _lib().wektor_z_bajtow(self.koder(list(teksty)))
        return [plaskie[i * self.wymiar:(i + 1) * self.wymiar] for i in range(len(teksty))]


def nadrob(skarbiec: str | Path, stan: str | Path, osadzacz, log: Callable[[str], None] = print) -> dict | None:
    """Brakujące i nieaktualne wektory skarbca (po indeksie FTS); None, gdy skarbca nie ma."""
    lib = _lib()
    sk = lib.Skarbiec(skarbiec, stan)
    if not sk.root.is_dir():
        log(f"wektory: brak skarbca {sk.root}, nadrabianie pominięte")
        return None
    ix = lib.Indeks(sk)
    try:
        ix.odswiez()
        w = ix.odswiez_wektory(osadzacz, przerwa_s=NADRABIANIE_PRZERWA_S)
    finally:
        ix.zamknij()
    log(lib.opis_wektorow(w))
    return w


def serwuj(a) -> int:
    log = lambda s: print(s, flush=True)                                      # noqa: E731  stdout → <logi>/wektory.log
    start = time.perf_counter()
    model = ModelE5(Path(a.model), a.watki)
    serwer = SerwerWektorow(model, model.id, model.wymiar, a.stan, port=a.port, log=log)
    log(f"wektory: {model.id} (wymiar {model.wymiar}, wątki {a.watki}) gotowy w {time.perf_counter() - start:.1f} s, "
        f"port {serwer.server_address[1]}")

    def zatrzymaj(*_a) -> None:
        threading.Thread(target=serwer.shutdown, daemon=True).start()        # shutdown() czeka na pętlę: inny wątek

    signal.signal(signal.SIGTERM, zatrzymaj)
    if hasattr(signal, "SIGBREAK"):                                           # Windows: Ctrl+Break od nadzorcy
        signal.signal(signal.SIGBREAK, zatrzymaj)
    if a.skarbiec:
        def watek() -> None:
            try:
                nadrob(a.skarbiec, a.stan, OsadzanieLokalne(model, model.id, model.wymiar), log)
            except Exception as e:  # noqa: BLE001  usługa działa dalej, wektory dorobi indeksuj albo kompilacja
                log(f"wektory: nadrabianie nieudane: {type(e).__name__}: {e}"[:300])
        threading.Thread(target=watek, name="wektory-nadrabianie", daemon=True).start()
    try:
        serwer.serve_forever(poll_interval=0.5)
    except KeyboardInterrupt:
        pass
    finally:
        serwer.zamknij()
        log("wektory: zatrzymana")
    return 0


def sprawdz(a) -> int:
    start = time.perf_counter()
    model = ModelE5(Path(a.model), a.watki)
    zaladowanie = time.perf_counter() - start
    teksty = [f"query: {t}" for t in (a.teksty or ["Gdzie leży kod strony?"])]
    start = time.perf_counter()
    wektory = OsadzanieLokalne(model, model.id, model.wymiar).osadz(teksty)
    ms = (time.perf_counter() - start) * 1000
    normy = [round(sum(x * x for x in v) ** 0.5, 4) for v in wektory]
    print(json.dumps({"model": model.id, "wymiar": model.wymiar, "zaladowanie_s": round(zaladowanie, 2),
                      "ms": round(ms, 1), "normy": normy}, ensure_ascii=False))
    return 0


def main(argv: list[str] | None = None) -> int:
    _lib().utf8_wyjscie()
    ap = argparse.ArgumentParser(description="Usługa wektorów skarbca wiedzy (multilingual-e5-small, docs/WIEDZA.md §7)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("serwuj", help="usługa HTTP na 127.0.0.1 z tokenem w <stan>/wektory.json")
    s.add_argument("--model", required=True, help="katalog z model_quantized.onnx i tokenizer.json")
    s.add_argument("--stan", required=True, help="katalog stanu skarbca (<dane>/jarvo/state)")
    s.add_argument("--skarbiec", help="skarbiec: po starcie nadrób brakujące wektory")
    s.add_argument("--watki", type=int, default=WATKI)
    s.add_argument("--port", type=int, default=0, help="0 = wolny port wybrany przez system")
    p = sub.add_parser("sprawdz", help="załaduj model, osadź zdania, pokaż wymiar i czas")
    p.add_argument("--model", required=True)
    p.add_argument("--watki", type=int, default=WATKI)
    p.add_argument("teksty", nargs="*")
    a = ap.parse_args(argv)
    return serwuj(a) if a.cmd == "serwuj" else sprawdz(a)


if __name__ == "__main__":
    raise SystemExit(main())

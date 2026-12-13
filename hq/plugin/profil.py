"""Gdzie panel spędza czas procesora: stosy wątków tego procesu ważone czasem CPU każdego wątku, bez py-spy i ptrace.

`probkuj(sekundy, odstep)` (w osobnym wątku, trasa GET /diag/profil) co `odstep` s bierze `sys._current_frames()`
i czas CPU każdego wątku (Linux: zegar wątku `pthread_getcpuclockid`, gdzie indziej licznik próbek). Przyrost
czasu CPU wątku od poprzedniej próbki idzie na stos widziany w tej próbce, więc wątek śpiący w `select` albo
`Condition.wait` nic nie dostaje, a wynik mówi o pracy, nie o czekaniu. Wynik: udział CPU całego procesu, wątki,
najdroższe stosy i funkcje (czas włącznie: funkcja gdziekolwiek na stosie). Same nazwy plików, linii i funkcji,
bez wartości zmiennych, więc w wyniku nie ma treści rozmów ani kluczy.
"""
from __future__ import annotations

import os
import sys
import threading
import time
from collections import Counter

GLEBOKOSC = 14        # ramek stosu od góry
NAJWIECEJ = 25        # stosów i funkcji w wyniku


def _czas_watku(ident: int) -> float | None:
    """Czas CPU wątku w sekundach z jego zegara (Linux, BSD), None gdzie indziej (macOS, Windows).

    Woła się pod GIL-em tylko dla wątków z bieżącego `sys._current_frames()`, czyli żywych, a oba wywołania nie oddają
    GIL-a; odczyt plików z /proc oddawał go przy każdym wywołaniu systemowym, więc wątek liczący w Pythonie
    przetrzymywał próbkowanie (13.12 na GitHubie: przy kilkudziesięciu wątkach jedna próbka na sekundę, pusty profil)."""
    try:
        return time.clock_gettime(time.pthread_getcpuclockid(ident))
    except (AttributeError, OSError, OverflowError):
        return None


def _krotko(plik: str) -> str:
    """Ścieżka bez katalogów instalacji: `site-packages/x/y.py` → `x/y.py`, plik wtyczki → sama nazwa."""
    for znacznik in ("site-packages/", "dist-packages/", "/lib/python3"):
        i = plik.rfind(znacznik)
        if i >= 0:
            reszta = plik[i + len(znacznik):]
            return reszta.split("/", 1)[1] if znacznik == "/lib/python3" and "/" in reszta else reszta
    return os.path.basename(plik)


def _stos(ramka) -> tuple[str, ...]:
    wynik = []
    while ramka is not None and len(wynik) < GLEBOKOSC:
        kod = ramka.f_code
        wynik.append(f"{_krotko(kod.co_filename)}:{ramka.f_lineno} {kod.co_name}")
        ramka = ramka.f_back
    return tuple(wynik)


def probkuj(sekundy: float = 10.0, odstep: float = 0.01) -> dict:
    """Profil procesu przez `sekundy` (próbka co `odstep` s); wątek wołający się nie liczy."""
    ja = threading.get_ident()
    nazwy = {t.ident: (t.name, t.native_id) for t in threading.enumerate()}
    poprzedni: dict[tuple, float] = {}
    stosy: Counter = Counter()
    funkcje: Counter = Counter()
    watki: Counter = Counter()
    probki = 0
    zegary = _czas_watku(ja) is not None      # bez zegarów wątków każda próbka waży tyle samo
    start_cpu, start = time.process_time(), time.monotonic()
    koniec = start + max(0.1, sekundy)
    while time.monotonic() < koniec or probki < 2:      # pierwsza próbka tylko ustawia punkt startu zegarów
        ramki = sys._current_frames()
        probki += 1
        for ident, ramka in ramki.items():
            if ident == ja:
                continue
            if ident not in nazwy:
                nazwy = {t.ident: (t.name, t.native_id) for t in threading.enumerate()}
            nazwa, tid = nazwy.get(ident, (f"wątek {ident}", None))
            if zegary:
                teraz = _czas_watku(ident)
                if teraz is None:
                    continue
                # ident po zakończonym wątku przejmuje nowy wątek: jego zegar startuje od zera, ujemna waga przepada
                waga = teraz - poprzedni.get((ident, tid), teraz)
                poprzedni[(ident, tid)] = teraz
                if waga <= 0:
                    continue
            else:
                waga = odstep
            stos = _stos(ramka)
            stosy[(nazwa, stos)] += waga
            watki[nazwa] += waga
            for r in set(stos):
                funkcje[r] += waga
        del ramki
        time.sleep(odstep)
    sciana = max(1e-9, time.monotonic() - start)
    proc = lambda s: round(100.0 * s / sciana, 2)  # noqa: E731 - udział jednego rdzenia
    return {
        "sekundy": round(sciana, 2), "probki": probki, "zrodlo": "zegar-watku" if zegary else "probki",
        # proces razem z tym pomiarem (sam wątek próbkujący: zwykle kilka procent rdzenia przy odstępie 10 ms)
        "cpu_procesu_proc": proc(time.process_time() - start_cpu),
        "watki": [{"nazwa": n, "cpu_proc": proc(s)} for n, s in watki.most_common(NAJWIECEJ)],
        "stosy": [{"cpu_proc": proc(s), "watek": n, "stos": list(st)}
                  for (n, st), s in stosy.most_common(NAJWIECEJ)],
        "funkcje": [{"cpu_proc": proc(s), "ramka": r} for r, s in funkcje.most_common(NAJWIECEJ)],
    }

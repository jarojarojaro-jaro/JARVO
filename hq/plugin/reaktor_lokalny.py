"""Lokalny REACTOR: odczyt postępu i prędkości lokalnego `llama-server` na Windows, macOS i Linuksie.

Działa bez `/proc` i bez linuksowych czujników GPU (sysfs/amdgpu): czyta wyłącznie:
- dziennik `llama-server` (`--log-file <stan>/logs/llama-server.log`, przyrostowo od ostatniej pozycji),
- `GET http://127.0.0.1:<port>/slots` (krótki timeout, cicho przy błędzie),
- opcjonalnie CPU/RAM z `psutil`, wyłącznie gdy paczka jest już w środowisku (bez niej sekcja `cpu` jest pusta).

Format odpowiedzi JSON jest zgodny z `hq/web/src/42-reaktor.js` i raportem zdalnego `reactor_api.py`, z dodatkowymi
polami `lokalny: true` oraz `llm.prefill_total` (szacowana pełna długość promptu do paska postępu w rozmowie).
"""
from __future__ import annotations

import datetime
import http.client
import json
import os
import re
import socket
import threading
import time
import urllib.parse
from collections import deque
from pathlib import Path
from typing import Any, Callable

try:
    import psutil  # type: ignore
except ImportError:
    psutil = None

_LOOPBACK = frozenset({"127.0.0.1", "localhost", "::1"})
HIST_MAKS = 120
_BLAD_BACKENDU_RE = re.compile(
    rb"insufficient memory|kiogpucommandbuffercallbackerroroutofmemory|command buffer[^\r\n]*failed|"
    rb"backend is in error state|compute error|failed to allocate|out of memory|"
    rb"outofdevicememory|device memory allocation[^\r\n]*failed|"
    rb"mlx_lm\.server generation thread died|metal[^\r\n]*memory|memory limit",
    re.I,
)
_MLX_PP_RE = re.compile(rb"Prompt processing progress:\s*(\d+)\s*/\s*(\d+)")
_MLX_TS_RE = re.compile(rb"^(\d{4})-(\d{2})-(\d{2})[ T](\d{2}):(\d{2}):(\d{2})(?:[,.](\d{1,6}))?")
_MLX_GEN_RE = re.compile(rb"Generation:\s*(\d+)\s*tokens?,\s*([0-9]+(?:\.[0-9]+)?)\s*tokens[- ]per[- ]sec", re.I)
_MLX_PROMPT_RE = re.compile(rb"Prompt:\s*(\d+)\s*tokens?,\s*([0-9]+(?:\.[0-9]+)?)\s*tokens[- ]per[- ]sec", re.I)


def _czas_z_linii_mlx(ln: bytes) -> float | None:
    m = _MLX_TS_RE.match(ln.lstrip())
    if not m:
        return None
    try:
        us = int((m.group(7) or b"0").ljust(6, b"0")[:6])
        dt = datetime.datetime(
            int(m.group(1)), int(m.group(2)), int(m.group(3)),
            int(m.group(4)), int(m.group(5)), int(m.group(6)), us,
        )
        return dt.timestamp()
    except (ValueError, OSError):
        return None


def _r1(v: float | int | None, n: int = 1) -> float | None:
    return None if v is None else round(float(v), n)


def _po(tekst: str, pocz: str, kon: str) -> str:
    return tekst.split(pocz, 1)[1].split(kon, 1)[0]


def _zadanie(ln: bytes) -> int | None:
    try:
        return int(ln.split(b"task ", 1)[1].split(b"|", 1)[0])
    except (IndexError, ValueError):
        return None


def _tps(ln: bytes) -> float | None:
    try:
        return float(ln.split(b"(", 1)[1].split(b",", 1)[1].split(b"tokens per second", 1)[0])
    except (IndexError, ValueError):
        return None


def _nazwa_modelu(sciezka: str) -> str:
    nazwa = Path(sciezka.replace("\\", "/")).name
    if nazwa.lower().endswith(".gguf"):
        nazwa = nazwa[:-5]
    return nazwa


def _czytaj_poczatek(sciezka: Path, bajty: int = 16384) -> bytes:
    try:
        with open(sciezka, "rb") as f:
            return f.read(bajty)
    except OSError:
        return b""


PREFILL_MIN_TOKENOW = 500   # pomiar czytania do decyzji trybu rozmowy (hq/plugin/lokalne.py)


class LlamaLog:
    """Przyrostowy parser dziennika `llama-server` i zrzutów `GET /slots` (przeniesiony z KERNEL/monitor/sensors.py,
    przenośny między Linuksem, macOS i Windows)."""

    SLOTS_SWIEZE = 2.0
    OKNO_AKTYWNE = 10.0

    def __init__(self, sciezka: Path | str | None = None, *, zegar: Callable[[], float] = time.monotonic):
        self.path: Path | None = Path(sciezka) if sciezka else None
        self._zegar = zegar
        self.real: str | None = None
        self.pos = 0
        self.part = b""
        self.mtime = 0.0
        self.model: str | None = None
        self.active = False
        self.stopped = False
        self.backend_error: str | None = None
        self.log_phase = "idle"
        self.task: int | None = None
        self.launch_ts = 0.0
        self.events = 0
        # decode
        self.n_gen: int | None = None
        self.rate: float | None = None
        self.rate_t = 0.0
        self.last_prompt: float | None = None
        self.last_prompt_n: int | None = None
        self.last_prompt_est = False
        self.last_eval: float | None = None
        # prefill
        self.prefill_rate: float | None = None
        self.prefill_n: int | None = None
        self.prefill_total: int | None = None
        self.prefill_progress: float | None = None
        self.prefill_ts = 0.0
        self.prefill_t = 0.0
        self.prefill_peak = 0.0
        self.prefill_task: int | None = None
        self._pp_first: tuple[int, float, float] | None = None
        self.eta: float | None = None
        # /slots
        self.sl_t = 0.0
        self.sl_phase: str | None = None
        self.sl_rate: float | None = None
        self._sl_task: int | None = None
        self._sl_hist: deque[tuple[float, int]] = deque()
        self.sl_n: int | None = None
        self.sl_prefill_n: int | None = None
        self.sl_prefill_total: int | None = None
        self.sl_prefill_progress: float | None = None
        self.sl_zajete = 0              # zapytania liczone teraz przez serwer (zajęte sloty)
        # MLX (`mlx_lm server`, bez `/slots`)
        self.mlx_mode = False
        self._mlx_pp_first: tuple[int, float] | None = None
        self._mlx_pp_prev: tuple[int, float] | None = None
        self._mlx_total: int | None = None
        self._mlx_decode_t0 = 0.0
        self._mlx_last_ev_ts = 0.0
        self._mlx_pp_dt = 0.0           # odstęp między ostatnimi wpisami postępu czytania (MLX loguje co 2048 tokenów)
        # czas (z daty w linii) ostatniego zdarzenia modelu i odstęp postępu czytania odczytane z dziennika przy
        # pierwszym odczycie: data pliku nie mówi nic o modelu, bo dziennik rośnie też od zapytań o listę modeli
        self._mlx_czas_zdarzenia: float | None = None
        self._mlx_pp_dt_logu = 0.0

    def ustaw_sciezke(self, sciezka: Path | str | None) -> None:
        self.path = Path(sciezka) if sciezka else None

    # ------------------------------------------------------------ czytanie dziennika
    def poll(self) -> None:
        if self.path is None:
            self.real = None
            return
        try:
            real = os.path.realpath(str(self.path))
            st = os.stat(real)
        except OSError:
            self.real = None
            return
        fresh = True
        if real != self.real or st.st_size < self.pos:
            zmiana_pliku = real != self.real
            self.real = real
            self.pos = max(0, st.st_size - 256 * 1024)
            self.part = b""
            self.backend_error = None
            if zmiana_pliku:
                self.last_prompt = None
                self.last_prompt_n = None
                self.last_prompt_est = False
                self.last_eval = None
                self.mlx_mode = False
                self._mlx_last_ev_ts = 0.0
                self._mlx_pp_dt = 0.0
            self._mlx_czas_zdarzenia = None
            self._mlx_pp_dt_logu = 0.0
            fresh = False
            for ln in _czytaj_poczatek(Path(real), 16384).split(b"\n"):
                if b"loading model" in ln:
                    self._line(ln, False)
        self.mtime = st.st_mtime
        if st.st_size <= self.pos:
            return
        if st.st_size - self.pos > 4 * 1024 * 1024:
            self.pos = st.st_size - 256 * 1024
            self.part = b""
        try:
            with open(real, "rb") as f:
                f.seek(self.pos)
                data = f.read(st.st_size - self.pos)
        except OSError:
            return
        self.pos += len(data)
        data = self.part + data
        lines = data.split(b"\n")
        self.part = lines.pop()
        for ln in lines:
            self._line(ln, fresh)
        if not fresh and self.mlx_mode and self.log_phase in ("prefill", "decode") and self._mlx_last_ev_ts == 0.0:
            # 12.12 Mac: po otwarciu panelu REACTOR pokazywał PREFILL z porannego, dawno przerwanego czytania, bo wiek
            # liczył się z daty pliku, a ten rósł co chwilę od zapytań GET /v1/models; liczy się data linii zdarzenia
            okno = (min(900.0, max(self.OKNO_AKTYWNE, 3.0 * self._mlx_pp_dt_logu, 60.0))
                    if self.log_phase == "prefill" else self.OKNO_AKTYWNE)
            wiek = (time.time() - self._mlx_czas_zdarzenia) if self._mlx_czas_zdarzenia else None
            if wiek is None or wiek > okno:
                self._to_idle(False)
            else:
                self._mlx_last_ev_ts = max(1e-6, self._zegar() - max(0.0, wiek))
                self._mlx_pp_dt = self._mlx_pp_dt_logu

    def _line(self, ln: bytes, fresh: bool) -> None:
        now = self._zegar() if fresh else 0.0
        if b"nadzorca: start llama" in ln:
            self.backend_error = None
            self.stopped = False
            return
        if _BLAD_BACKENDU_RE.search(ln):
            self.backend_error = " ".join(ln.decode("utf-8", "replace").split())[:200]
            self.active = False
            self.stopped = False
            self.log_phase = "error"
            return
        if b"prompt processing" in ln and b"n_tokens =" in ln and b"progress =" in ln:
            self._prefill_line(ln, now)
        elif b"Prompt processing progress:" in ln:
            self._mlx_prefill_line(ln, now)
        elif b"Prompt Cache:" in ln:
            self.mlx_mode = True
            self.active = True
            self.stopped = False
            self.backend_error = None
            self.log_phase = "prefill"
            self.launch_ts = _czas_z_linii_mlx(ln) or now
            self._mlx_czas_zdarzenia = _czas_z_linii_mlx(ln)
            self.prefill_rate = self.prefill_n = self.prefill_total = self.prefill_progress = self.eta = None
            self.prefill_peak = 0.0
            self._mlx_pp_first = self._mlx_pp_prev = None
            self._mlx_total = None
            if fresh:
                self.prefill_ts = now
                self._mlx_last_ev_ts = now
                self.events += 1
        elif b"Starting httpd at " in ln:
            self.mlx_mode = True
            self.backend_error = None
            self.stopped = False
            self._to_idle(fresh)
        elif b"Starting stream:" in ln or b"Starting completion:" in ln:
            self.mlx_mode = True
            self.backend_error = None
            self.stopped = False
            self._to_decode()
            self._mlx_decode_t0 = _czas_z_linii_mlx(ln) or now
            self._mlx_czas_zdarzenia = _czas_z_linii_mlx(ln)
            if fresh:
                self._mlx_last_ev_ts = now
                self.rate_t = now
        elif _MLX_GEN_RE.search(ln):
            m = _MLX_GEN_RE.search(ln)
            if m:
                self.mlx_mode = True
                self.n_gen = int(m.group(1))
                v = float(m.group(2))
                self.rate = v
                self.last_eval = v
                self.backend_error = None
                self._fresh(fresh)
                self._mlx_czas_zdarzenia = _czas_z_linii_mlx(ln)
                if fresh:
                    self._mlx_last_ev_ts = now
                self._to_decode()
        elif _MLX_PROMPT_RE.search(ln):
            m = _MLX_PROMPT_RE.search(ln)
            if m:
                self.mlx_mode = True
                self.last_prompt_n = int(m.group(1))
                self.last_prompt = float(m.group(2))
                self.last_prompt_est = False
        elif b"n_gen =" in ln and b"tg_3s =" in ln:
            try:
                s = ln.decode("ascii", "replace")
                self.n_gen = int(_po(s, "n_gen =", ","))
                self.rate = float(_po(s, "tg_3s =", "t/s"))
            except (IndexError, ValueError):
                return
            self.backend_error = None
            self._fresh(fresh)
            self._to_decode()
        elif b"prompt eval time" in ln:
            v = _tps(ln)
            if v is not None:
                self.last_prompt = v
                self.last_prompt_est = False
                try:
                    self.last_prompt_n = int(ln.split(b"/", 1)[1].split(b"tokens", 1)[0])
                except (IndexError, ValueError):
                    pass
        elif b"eval time" in ln and b"tokens per second" in ln:
            v = _tps(ln)
            if v is not None:
                self.last_eval = v
                self.rate = v
                self.backend_error = None
                self._fresh(fresh)
                try:
                    self.n_gen = int(ln.split(b"/", 1)[1].split(b"tokens", 1)[0])
                except (IndexError, ValueError):
                    pass
        elif b"launch_slot_" in ln:
            self.active = True
            self.stopped = False
            self.log_phase = "prefill"
            self.task = _zadanie(ln)
            self.launch_ts = now
            self.prefill_rate = self.prefill_n = self.prefill_total = self.prefill_progress = self.eta = None
            self.prefill_peak = 0.0
            self._pp_first = None
            if fresh:
                self._slots_reset()
        elif b"slot      release" in ln or b"stop processing" in ln:
            self._to_idle(fresh)
        elif b"loading model" in ln:
            try:
                self.model = _nazwa_modelu(ln.split(b"'", 2)[1].decode("utf-8", "replace"))
            except IndexError:
                pass
            self.last_prompt = None
            self.last_prompt_n = None
            self.last_prompt_est = False
            self.backend_error = None
            self.stopped = False
        elif b"cleaning up before exit" in ln:
            self._to_idle(fresh)
            self.backend_error = None
            self.stopped = True

    def _mlx_prefill_line(self, ln: bytes, now: float) -> None:
        """`2026-12-10 22:00:05,100 - INFO - Prompt processing progress: 2048/24576` (albo bez daty)."""
        m = _MLX_PP_RE.search(ln)
        if not m:
            return
        a, b = int(m.group(1)), int(m.group(2))
        if b <= 0:
            return
        self.mlx_mode = True
        self.active = True
        self.stopped = False
        self.backend_error = None
        t_linii = _czas_z_linii_mlx(ln)
        t_ev = t_linii or now
        nowy_prompt = (
            self._mlx_total != b
            or self._mlx_pp_first is None
            or (self.prefill_n is not None and a < self.prefill_n)
        )
        if nowy_prompt:                               # odstęp liczy się tylko w obrębie jednego czytania promptu
            self._mlx_pp_dt_logu = 0.0
        elif t_linii and not now and self._mlx_czas_zdarzenia and t_linii > self._mlx_czas_zdarzenia:
            self._mlx_pp_dt_logu = t_linii - self._mlx_czas_zdarzenia
        self._mlx_czas_zdarzenia = t_linii
        if nowy_prompt:
            self._mlx_total = b
            self._mlx_pp_first = (a, t_ev)
            self._mlx_pp_prev = (a, t_ev)
            self.prefill_peak = 0.0
            self.prefill_rate = None
            if self.launch_ts and t_ev and t_ev > self.launch_ts and a > 0:
                r = a / (t_ev - self.launch_ts)
                if r > 0:
                    self.prefill_rate = r
                    self.prefill_peak = max(self.prefill_peak, r)
        else:
            a0, t0 = self._mlx_pp_first
            if t_ev and t0 and t_ev > t0 and a > a0:
                r = (a - a0) / (t_ev - t0)
                if r > 0:
                    self.prefill_rate = r
                    self.prefill_peak = max(self.prefill_peak, r)
            self._mlx_pp_prev = (a, t_ev)
        self.prefill_n = a
        self.prefill_total = b
        self.prefill_progress = min(1.0, a / b)
        if now:
            self.prefill_ts = now
            self._mlx_pp_dt = (now - self._mlx_last_ev_ts) if not nowy_prompt and self._mlx_last_ev_ts else 0.0
            self._mlx_last_ev_ts = now
            self.events += 1
        if self.prefill_rate and self.prefill_rate > 0 and a < b:
            self.eta = max(0.0, (b - a) / self.prefill_rate)
        else:
            self.eta = None
        if a >= b:
            self.last_prompt_n = a
            if self.prefill_rate and self.prefill_rate > 0:
                self.last_prompt = self.prefill_rate
                self.last_prompt_est = True
            self._to_decode()
            self._mlx_decode_t0 = t_ev
            if now:
                self.rate_t = now
        else:
            self.log_phase = "prefill"

    def z_statystyk(
        self,
        *,
        prompt_tokens: int | None = None,
        completion_tokens: int | None = None,
        czas_s: float | None = None,
    ) -> None:
        """Zapisuje statystyki z odpowiedzi `/v1/chat/completions` (np. dla serwera MLX bez `/slots`)."""
        now = self._zegar()
        if prompt_tokens is not None and prompt_tokens > 0:
            self.last_prompt_n = int(prompt_tokens)
        if completion_tokens is not None and completion_tokens > 0:
            self.n_gen = int(completion_tokens)
            dt = float(czas_s) if (czas_s is not None and czas_s > 0) else 0.0
            if dt <= 0 and self._mlx_decode_t0 > 0 and now > self._mlx_decode_t0:
                dt = now - self._mlx_decode_t0
            if dt > 0:
                tps = completion_tokens / dt
                self.last_eval = tps
                self.rate = tps
                self.rate_t = now
        self._mlx_last_ev_ts = now
        self._to_idle(False)

    def _prefill_line(self, ln: bytes, now: float) -> None:
        """`prompt processing, n_tokens = 8648, progress = 0.94, t = 8.59 s / 1006.28 tokens per second`."""
        try:
            s = ln.decode("ascii", "replace")
            n = int(_po(s, "n_tokens =", ","))
            p = float(_po(s, "progress =", ","))
            t = float(_po(s, ", t =", "s /"))
            r = float(_po(s, "s /", "tokens per second"))
        except (IndexError, ValueError):
            return
        task = _zadanie(ln)
        if task != self.prefill_task or self._pp_first is None:
            self.prefill_task = task
            self.prefill_peak = 0.0
            self._pp_first = (n, p, t)
        self.active = True
        self.stopped = False
        self.log_phase = "prefill"
        self.task = task
        self.prefill_n, self.prefill_progress, self.prefill_rate = n, p, r
        self.prefill_t = t
        self.prefill_peak = max(self.prefill_peak, r)
        if now:
            self.prefill_ts = now
            self.events += 1
        # szacunek pełnej liczby tokenów promptu i pozostałego czasu
        n0, p0, t0 = self._pp_first
        self.eta = None
        if p - p0 >= 0.05 and n > n0:
            zostalo = max(0.0, (1.0 - p) * (n - n0) / (p - p0))
            self.prefill_total = max(n, round(n + zostalo))
            if r > 0 and t > t0:
                self.eta = zostalo / ((n - n0) / (t - t0))
        elif p > 0.0:
            self.prefill_total = max(n, round(n / p))
            if p < 1.0 and r > 0:
                self.eta = max(0.0, (self.prefill_total - n) / r)
        else:
            self.prefill_total = None

    def eta_left(self) -> float | None:
        if self.eta is None or self.phase != "prefill":
            return None
        if self.prefill_ts:
            return max(0.0, self.eta - (self._zegar() - self.prefill_ts))
        return self.eta

    def n_generated(self) -> int | None:
        if self._slots_fresh() and self.sl_phase == "decode" and self.sl_n is not None:
            return self.sl_n
        return self.n_gen

    def prefill_stan(self) -> tuple[int | None, int | None, float | None]:
        """(przeczytane_tokeny, razem_tokenow, postep_0_1) w fazie prefill. MLX melduje postęp co krok czytania, więc
        między meldunkami liczba rośnie płynnie z tempa czytania (przed drugim meldunkiem z tempa poprzedniego promptu),
        najwyżej do ostatniego tokenu przed końcem."""
        if self.phase != "prefill":
            return None, None, None
        if self.prefill_n is not None:
            n, tot = self.prefill_n, self.prefill_total
            tempo = self.prefill_rate or self.last_prompt
            if self.mlx_mode and tot and n < tot and tempo and self._mlx_last_ev_ts > 0.0:
                n = min(tot - 1, n + int(tempo * max(0.0, self._zegar() - self._mlx_last_ev_ts)))
                return n, tot, min(1.0, n / tot)
            return n, tot, self.prefill_progress
        if self._slots_fresh() and self.sl_prefill_n is not None:
            return self.sl_prefill_n, self.sl_prefill_total, self.sl_prefill_progress
        return None, None, None

    def _to_decode(self) -> None:
        if self.log_phase == "prefill" and self.prefill_rate:
            self.last_prompt = self.prefill_rate
            self.last_prompt_n = self.prefill_n
            self.last_prompt_est = True
        self.active = True
        self.log_phase = "decode"

    def _to_idle(self, fresh: bool) -> None:
        self.active = False
        self.log_phase = "idle"
        self._mlx_pp_dt_logu = 0.0
        self.prefill_n = self.prefill_total = self.prefill_progress = self.eta = None
        if fresh:
            self.rate_t = 0.0
            self._slots_reset()

    def _slots_reset(self) -> None:
        self.sl_t = self._zegar()
        self.sl_phase = None
        self.sl_rate = None
        self.sl_prefill_n = self.sl_prefill_total = self.sl_prefill_progress = None

    def _fresh(self, fresh: bool) -> None:
        if fresh:
            self.rate_t = self._zegar()
            self.events += 1

    # ------------------------------------------------------------ /slots
    def from_slots(self, snap: tuple[float, list[tuple]]) -> None:
        """Scala wynik `/slots`: (monotonic, [(id, task, busy, n_decoded, n_pp, n_prompt_total)])."""
        t, rows = snap
        if t < self.sl_t:          # równy czas = nowszy odczyt (Windows: zegar co ok. 15,6 ms, dwa odczyty w jednym takcie)
            return
        self.sl_t = t
        busy = [r for r in rows if r[2]]
        self.sl_zajete = len(busy)
        if not busy:
            self.active = False
            self.stopped = False
            self.log_phase = "idle"
            self.sl_phase = "idle"
            self.sl_rate = None
            self.sl_prefill_n = self.sl_prefill_total = self.sl_prefill_progress = None
            self._sl_task = None
            self._sl_hist.clear()
            return
        r0 = busy[0]
        task, nd, npp = r0[1], r0[3], r0[4]
        npt = r0[5] if len(r0) > 5 else 0
        self.stopped = False
        h = self._sl_hist
        if task != self._sl_task:
            self._sl_task = task
            self.sl_rate = None
            h.clear()
        if nd > 0:
            self.backend_error = None
            if self.sl_phase != "decode":
                if (self.log_phase == "prefill" and self.prefill_task != task and npp
                        and self.launch_ts and t > self.launch_ts):
                    self.last_prompt = npp / (t - self.launch_ts)
                    self.last_prompt_n = npp
                    self.last_prompt_est = True
                self._to_decode()
            self.sl_phase = "decode"
            self.sl_n = nd
            self.sl_prefill_n = self.sl_prefill_total = self.sl_prefill_progress = None
            h.append((t, nd))
            while len(h) > 2 and h[1][0] <= t - 1.0:
                h.popleft()
            t0, n0 = h[0]
            if t - t0 >= 0.35:
                self.sl_rate = (nd - n0) / (t - t0)
        else:
            self.sl_phase = "prefill"
            if npp > 0 and npt > 0:
                self.sl_prefill_n = npp
                self.sl_prefill_total = npt
                self.sl_prefill_progress = min(1.0, npp / npt)

    def _slots_fresh(self) -> bool:
        return self.sl_phase is not None and self._zegar() - self.sl_t < self.SLOTS_SWIEZE

    @property
    def phase(self) -> str:
        if self.stopped:
            return "idle"
        if self.backend_error:
            return "error"
        if self._slots_fresh() and self.sl_phase is not None:
            return self.sl_phase
        if self.mlx_mode and self.log_phase in ("prefill", "decode") and self._mlx_last_ev_ts > 0.0:
            wiek = self._zegar() - self._mlx_last_ev_ts
            # czytanie długiej instrukcji loguje się co 2048 tokenów, a krok rośnie z oknem (11.12 Mac M1: od 21 s do
            # 137 s), więc w PREFILL aktywność to trzy ostatnie odstępy, nie stałe 10 s (REACTOR migał PREFILL / IDLE)
            okno = self.OKNO_AKTYWNE
            if self.log_phase == "prefill":
                okno = min(900.0, max(okno, 3.0 * self._mlx_pp_dt, 60.0))
            if wiek > okno:
                return "idle"
            if (self.log_phase == "prefill" and self.prefill_n is not None and self.prefill_total is not None
                    and self.prefill_total > 1 and self.prefill_n >= self.prefill_total - 1 and wiek >= 1.5):
                return "decode"
        return self.log_phase

    def live_rate(self) -> float:
        if self._slots_fresh():
            return (self.sl_rate or 0.0) if self.sl_phase == "decode" else 0.0
        if (self.rate is None or self.log_phase != "decode"
                or self._zegar() - self.rate_t > self.OKNO_AKTYWNE):
            return 0.0
        return self.rate

    def live_prefill(self) -> float:
        if self.phase != "prefill":
            return 0.0
        return self.prefill_rate or 0.0


def _parsuj_slots(dane: Any) -> list[tuple]:
    if not isinstance(dane, list):
        return []
    wiersze = []
    for s in dane:
        if not isinstance(s, dict):
            continue
        nt = s.get("next_token") or [{}]
        nt0 = nt[0] if isinstance(nt, list) and nt and isinstance(nt[0], dict) else {}
        wiersze.append((
            s.get("id"),
            s.get("id_task"),
            bool(s.get("is_processing")),
            int(nt0.get("n_decoded") or 0),
            int(s.get("n_prompt_tokens_processed") or 0),
            int(s.get("n_prompt_tokens") or 0),
        ))
    return wiersze


def _http_json(host: str, port: int, sciezka: str, timeout: float = 0.35) -> tuple[int, Any]:
    """(status_http, sparsowany_json_albo_None); przy błędzie połączenia zwraca (0, None)."""
    conn = http.client.HTTPConnection(host, port, timeout=timeout)
    try:
        conn.request("GET", sciezka)
        r = conn.getresponse()
        cialo = r.read(256 * 1024)
        try:
            dane = json.loads(cialo.decode("utf-8", "replace")) if cialo else None
        except ValueError:
            dane = None
        return r.status, dane
    except (OSError, http.client.HTTPException):
        return 0, None
    finally:
        conn.close()


def _cpu_psutil() -> dict[str, Any]:
    """Opcjonalne liczby CPU i RAM z `psutil` (bez /proc, przenośne); pusty słownik, gdy `psutil` nie ma w venvie."""
    if psutil is None:
        return {}
    try:
        mem = psutil.virtual_memory()
        total = psutil.cpu_percent(interval=None)
        watki = psutil.cpu_percent(interval=None, percpu=True)
        out: dict[str, Any] = {
            "total": _r1(total),
            "threads": [_r1(x, 0) for x in watki],
            "mem_total": int(mem.total),
            "mem_used": int(mem.used),
        }
        try:
            out["uptime"] = max(0, int(time.time() - psutil.boot_time()))
        except Exception:
            pass
        return out
    except Exception:
        return {}


class ReaktorLokalny:
    """Lokalny kolektor REACTOR dla `GET /reactor` (fallback, gdy zdalny `JARVO_REACTOR_URL` nie odpowiada)."""

    def __init__(
        self,
        *,
        stan_dir: Path | str | None = None,
        logi_dir: Path | str | None = None,
        lokalne: Any = None,
        http_get: Callable[[str, int, str, float], tuple[int, Any]] = _http_json,
        zegar: Callable[[], float] = time.monotonic,
        min_odstep: float = 0.15,
    ):
        self._stan_dir = Path(stan_dir) if stan_dir else None
        self._logi_dir = Path(logi_dir) if logi_dir else None
        self._lokalne = lokalne
        self._http_get = http_get
        self._zegar = zegar
        self._min_odstep = min_odstep
        self._zamek = threading.Lock()
        self.log = LlamaLog(zegar=zegar)
        self.err_log = LlamaLog(zegar=zegar)
        self.h_tok: deque[float] = deque(maxlen=HIST_MAKS)
        self._dec: list[Any] | None = None
        self._dec_last: float | None = None
        self._ost_t = -1.0
        self._ost_wynik: dict[str, Any] | None = None
        self._bez_slots: set[tuple[str, int]] = set()
        self._modele_pamiec: tuple[str, int, float, int, Any] | None = None   # host, port, kiedy, kod, dane
        self._ost_serwer: tuple[str, int] | None = None                       # host i port serwera z ostatniego odczytu

    MODELE_ODSTEP_S = 5.0        # serwer odpowiada: lista modeli sprawdzana najwyżej co 5 s (12.12 Mac: 166 na minutę)
    MODELE_ODSTEP_BLAD_S = 1.0   # nie odpowiada albo wczytuje model: co sekundę, żeby szybko zobaczyć start

    def _modele(self, host: str, port: int) -> tuple[int, Any]:
        """`GET /v1/models` serwera bez `/slots` (MLX) jako sprawdzenie, że działa. Wynik pamiętany MODELE_ODSTEP_S:
        każde zapytanie to linia w dzienniku serwera, a panel odpytuje REACTOR kilka razy na sekundę z kilku kart."""
        teraz = self._zegar()
        p = self._modele_pamiec
        if p is not None and p[:2] == (host, port) and teraz - p[2] < (
                self.MODELE_ODSTEP_S if p[3] == 200 else self.MODELE_ODSTEP_BLAD_S):
            return p[3], p[4]
        kod, dane = self._http_get(host, port, "/v1/models", 0.35)
        self._modele_pamiec = (host, port, teraz, kod, dane)
        return kod, dane

    def zglos_odpowiedz(
        self,
        *,
        prompt_tokens: int | None = None,
        completion_tokens: int | None = None,
        czas_s: float | None = None,
    ) -> None:
        """Przekazuje statystyki ukończonej odpowiedzi `/v1/chat/completions` (głównie dla serwera MLX bez `/slots`)."""
        with self._zamek:
            self.log.z_statystyk(prompt_tokens=prompt_tokens, completion_tokens=completion_tokens, czas_s=czas_s)

    def _katalogi(self) -> tuple[Path | None, Path | None]:
        if self._stan_dir is not None:
            return self._stan_dir, self._logi_dir
        korzen = os.environ.get("JARVO_ROOT")
        if korzen:
            p = Path(korzen)
            return p / "stan", p / "logi"
        return None, None

    def _konfiguracja(self) -> dict[str, Any] | None:
        """Szuka lokalnego `llama-server` w `<stan>/llama-server.json` albo w podpiętym `<stan>/local-ai.json`."""
        stan_dir, logi_dir = self._katalogi()
        stan_usl: dict[str, Any] = {}
        if stan_dir is not None:
            plik = stan_dir / "llama-server.json"
            try:
                dane = json.loads(plik.read_text(encoding="utf-8"))
                if isinstance(dane, dict):
                    stan_usl = dane
            except (OSError, ValueError):
                pass

        ust: dict[str, Any] = {}
        if self._lokalne is not None:
            try:
                u = self._lokalne.ustawienie()
                if isinstance(u, dict):
                    ust = u
            except Exception:
                pass
        elif stan_dir is not None:
            try:
                u = json.loads((stan_dir / "local-ai.json").read_text(encoding="utf-8"))
                if isinstance(u, dict):
                    ust = u
            except (OSError, ValueError):
                pass

        host = ""
        port = 0
        argv = stan_usl.get("argv") if isinstance(stan_usl.get("argv"), list) else []
        silnik = str(stan_usl.get("silnik") or "")
        if not silnik:
            silnik = "mlx" if any("mlx_serwer.py" in str(a) or "mlx_lm" in str(a) for a in argv) else "llama"
        model_id = str(stan_usl.get("model_id") or ust.get("model") or "")
        nazwa = str(stan_usl.get("nazwa") or model_id or "")
        binarka = str(stan_usl.get("binarka") or (argv[0] if argv else ""))
        moze_uruchomic = bool(argv and binarka and Path(binarka).is_file())

        # najpierw podpięty adres z local-ai.json, jeśli wskazuje na ten komputer
        adres_ust = str(ust.get("adres") or "").strip() if ust.get("wlaczony") else ""
        if adres_ust:
            u_pars = urllib.parse.urlsplit(adres_ust)
            h_ust = (u_pars.hostname or "").lower()
            if h_ust in _LOOPBACK and u_pars.port:
                host, port = ("127.0.0.1" if h_ust == "localhost" else h_ust), int(u_pars.port)

        if not host and stan_usl:
            h_usl = str(stan_usl.get("host") or "127.0.0.1").lower()
            p_usl = int(stan_usl.get("port") or 8080)
            if h_usl in _LOOPBACK and p_usl > 0:
                host, port = ("127.0.0.1" if h_usl == "localhost" else h_usl), p_usl

        if not host or not port:
            return None

        # plik dziennika serwera: llama z `--log-file` pisze do niego, stara instalacja i MLX pod nadzorcą do `<logi>/llama.log`
        log_kandydaci: list[Path] = []
        ma_log_file = "--log-file" in argv
        if silnik == "mlx":
            if stan_usl.get("log_plik"):
                log_kandydaci.append(Path(str(stan_usl["log_plik"])))
            if logi_dir is not None:
                log_kandydaci.append(logi_dir / "llama.log")
            if stan_dir is not None:
                log_kandydaci.append(stan_dir / "logs" / "mlx-server.log")
        elif ma_log_file:
            idx = argv.index("--log-file")
            if idx + 1 < len(argv):
                log_kandydaci.append(Path(str(argv[idx + 1])))
            if stan_usl.get("log_plik"):
                log_kandydaci.append(Path(str(stan_usl["log_plik"])))
            if stan_dir is not None:
                log_kandydaci.append(stan_dir / "logs" / "llama-server.log")
            if logi_dir is not None:
                log_kandydaci.append(logi_dir / "llama.log")
        else:
            if logi_dir is not None:
                log_kandydaci.append(logi_dir / "llama.log")
            if stan_usl.get("log_plik"):
                log_kandydaci.append(Path(str(stan_usl["log_plik"])))
            if stan_dir is not None:
                log_kandydaci.append(stan_dir / "logs" / "llama-server.log")

        unikalne: list[Path] = []
        for p in log_kandydaci:
            if p not in unikalne:
                unikalne.append(p)
        istniejace = [p for p in unikalne if p.is_file()]
        if silnik == "mlx" and len(istniejace) > 1:
            def _mtime(p: Path) -> float:
                try:
                    return p.stat().st_mtime
                except OSError:
                    return -1.0
            log_plik = max(istniejace, key=_mtime)
        else:
            log_plik = istniejace[0] if istniejace else (unikalne[0] if unikalne else None)

        # dodatkowy log stderr (nadzorca `<logi>/llama.log`, `llama-server.err.log` albo `mlx-server.log`)
        dodatkowe: list[Path] = []
        if logi_dir is not None:
            dodatkowe.append(logi_dir / "llama.log")
        if stan_dir is not None:
            dodatkowe.append(stan_dir / "logs" / "llama-server.err.log")
            if silnik == "mlx":
                dodatkowe.append(stan_dir / "logs" / "mlx-server.log")
        dodatkowy_log = next((p for p in dodatkowe if p != log_plik and p.is_file()), None)
        return {
            "host": host, "port": port, "silnik": silnik, "log_plik": log_plik, "dodatkowy_log": dodatkowy_log,
            "model_id": model_id, "nazwa": nazwa, "moze_uruchomic": moze_uruchomic,
        }

    def _decode_sr(self) -> float | None:
        n = self.log.n_generated()
        now = self._zegar()
        if self.log.phase != "decode" or n is None:
            if self._dec and self._dec[2]:
                self._dec_last = self._dec[2]
            self._dec = None
            return None
        if self._dec is None or n < self._dec[1]:
            self._dec = [now, n, None]
        elif now - self._dec[0] >= 0.5:
            self._dec[2] = (n - self._dec[1]) / (now - self._dec[0])
        return self._dec[2]

    def _tok_peak(self) -> float:
        return max(self.h_tok) if self.h_tok else 0.0

    def prefill_zmierzony(self, model: str = "", adres: str = "") -> float | None:
        """Tempo czytania promptu (t/s) z ostatniej tury modelu lokalnego, gdy prompt miał co najmniej
        `PREFILL_MIN_TOKENOW` tokenów (rozgrzewka startowa nie mówi nic o długich instrukcjach); `None` bez pomiaru.
        Pomiar należy do serwera na tym komputerze i jego modelu: podany `adres` musi być tym serwerem, a podany `model`
        tym modelem (12.12 audyt: tempo innego modelu albo innej maszyny mogło wybrać tryb rozmowy z Qwenem na GPU).
        Log bez nazwy modelu nie rozstrzyga o modelu."""
        llm = (self.odczyt() or {}).get("llm") or {}
        n, pp = llm.get("last_prompt_n") or 0, llm.get("last_prompt")
        if not (pp and n >= PREFILL_MIN_TOKENOW):
            return None
        if adres and not self._ten_serwer(adres):          # podany adres: tylko ten serwer
            return None
        swoje = (llm.get("model_id"), llm.get("model"))
        if model and any(swoje) and not _ten_model(model, *swoje):   # podany model: tylko ten model
            return None
        return float(pp)

    def _ten_serwer(self, adres: str) -> bool:
        if not adres or self._ost_serwer is None:
            return False
        try:
            u = urllib.parse.urlsplit(adres if "://" in adres else f"http://{adres}")
            port = u.port or (443 if u.scheme == "https" else 80)
        except ValueError:
            return False
        return (u.hostname or "") in ("127.0.0.1", "localhost", "::1") and port == self._ost_serwer[1]

    def odczyt(self) -> dict[str, Any]:
        """Jeden migawkowy odczyt lokalnego `llama-server` (bezpieczny z wielu wątków)."""
        with self._zamek:
            now = self._zegar()
            if self._ost_wynik is not None and self._min_odstep > 0 and now - self._ost_t < self._min_odstep:
                return self._ost_wynik

            konf = self._konfiguracja()
            if konf is None:
                wynik: dict[str, Any] = {"ok": False}
                self._ost_t, self._ost_wynik = now, wynik
                return wynik

            self.log.ustaw_sciezke(konf["log_plik"])
            self.log.poll()
            self.err_log.ustaw_sciezke(konf.get("dodatkowy_log"))
            if konf.get("dodatkowy_log") is not None:
                self.err_log.poll()
            else:
                self.err_log.backend_error = None

            host, port = konf["host"], konf["port"]
            self._ost_serwer = (str(host), int(port))
            silnik = str(konf.get("silnik") or "llama")
            self.log.mlx_mode = (silnik == "mlx")
            dziala = False
            laduje = False
            model_id = konf["model_id"]
            if silnik == "mlx" or (host, port) in self._bez_slots:
                kod_m, dane_m = self._modele(host, port)
                if kod_m == 200:
                    dziala = True
                    if not model_id and isinstance(dane_m, dict):
                        lista_m = dane_m.get("data")
                        pierwszy = lista_m[0] if isinstance(lista_m, list) and lista_m else {}
                        if isinstance(pierwszy, dict) and pierwszy.get("id"):
                            model_id = str(pierwszy["id"])
                elif kod_m == 503:
                    dziala = True
                    laduje = True
            else:
                kod, dane = self._http_get(host, port, "/slots", 0.35)
                if kod == 200 and isinstance(dane, list):
                    dziala = True
                    self.log.from_slots((self._zegar(), _parsuj_slots(dane)))
                elif kod == 503:
                    dziala = True
                    laduje = True
                elif kod in (404, 405, 501):
                    self._bez_slots.add((host, port))
                    kod_m, dane_m = self._modele(host, port)
                    if kod_m == 200:
                        dziala = True
                        if not model_id and isinstance(dane_m, dict):
                            lista_m = dane_m.get("data")
                            pierwszy = lista_m[0] if isinstance(lista_m, list) and lista_m else {}
                            if isinstance(pierwszy, dict) and pierwszy.get("id"):
                                model_id = str(pierwszy["id"])

            if not dziala:
                wynik = {
                    "ok": False,
                    "lokalny": True,
                    "moze_uruchomic": bool(konf["moze_uruchomic"]),
                    "model": konf["nazwa"] or model_id,
                }
                self._ost_t, self._ost_wynik = now, wynik
                return wynik

            blad_backendu = self.log.backend_error
            if not blad_backendu and self.err_log.backend_error:
                if self.log.mtime == 0.0 or self.err_log.mtime >= self.log.mtime - 2.0:
                    blad_backendu = self.err_log.backend_error

            tok = self.log.live_rate()
            pp = self.log.live_prefill()
            self.h_tok.append(tok)
            tok_mean = self._decode_sr()
            p_n, p_tot, p_prog = self.log.prefill_stan()
            nazwa = konf["nazwa"] or self.log.model or model_id
            faza = "loading" if laduje else ("error" if blad_backendu else self.log.phase)
            stan_swap = "starting" if laduje else ("error" if blad_backendu else "ready")
            swap = [{"id": model_id or nazwa, "name": nazwa, "state": stan_swap}] if (model_id or nazwa) else []

            wynik = {
                "ok": True,
                "lokalny": True,
                "moze_uruchomic": bool(konf["moze_uruchomic"]),
                "t": round(time.time(), 2),
                "host": socket.gethostname(),
                "gpu": {},
                "cpu": _cpu_psutil(),
                "io": {},
                "llm": {
                    "swap": swap,
                    "backend": "mlx-lm" if (silnik == "mlx" or self.log.mlx_mode) else "llama-server",
                    "server": True,
                    "model": nazwa or None,
                    "model_id": model_id or None,
                    "phase": faza,
                    **({"error": blad_backendu} if blad_backendu else {}),
                    "tok": _r1(tok),
                    "pp": _r1(pp),
                    "tok_mean": _r1(tok_mean),
                    "tok_mean_last": _r1(self._dec_last),
                    "prefill_n": p_n,
                    "prefill_total": p_tot,
                    "prefill_progress": _r1(p_prog, 3),
                    "eta": _r1(self.log.eta_left()),
                    "n_gen": self.log.n_generated(),
                    "last_prompt": _r1(self.log.last_prompt),
                    "last_prompt_n": self.log.last_prompt_n,
                    "last_prompt_est": bool(self.log.last_prompt_est),
                    "last_eval": _r1(self.log.last_eval),
                    "tok_peak": _r1(self._tok_peak()),
                    # więcej niż jedno zapytanie naraz: postęp czytania nie wiadomo czyj (panel go wtedy nie pokazuje)
                    "zapytania": self.log.sl_zajete if self.log._slots_fresh() else None,
                },
                "h": {"tok": [_r1(v) for v in self.h_tok]},
            }
            self._ost_t, self._ost_wynik = now, wynik
            return wynik


def _klucz_modelu(x: Any) -> str:
    """`/Users/a/models/hf/barozp--Nanbeige4.3-3B-MLX` i `Nanbeige4.3-3B-MLX` to ten sam model (katalog bez autora)."""
    s = str(x or "").strip().rstrip("/\\").replace("\\", "/").rsplit("/", 1)[-1]
    return s.split("--", 1)[-1].lower()


def _ten_model(model: str, *swoje: Any) -> bool:
    m = _klucz_modelu(model)
    return bool(m) and any(m == _klucz_modelu(s) for s in swoje if s)


def pisanie_z_tekstu(llm: dict, stan: dict, teraz: float, pid: str, znaki: int) -> None:
    """Pisanie modelu MLX (`mlx_lm server` nie loguje tokenów odpowiedzi): faza `decode`, `n_gen` i `tok` z długości
    tekstu bieżącej tury na modelu lokalnym (`znaki`, ok. 4 na token), tempo z ostatnich 3 s, oznaczone `tok_szacunek`.
    `stan` trzyma próby między odczytami; llama-server i czytanie instrukcji zostają bez zmian."""
    if llm.get("backend") != "mlx-lm" or llm.get("phase") == "prefill":
        return
    if not pid or znaki <= 0:
        stan["pid"], stan["proby"], stan["ostatni"] = "", [], 0
        return
    if stan.get("pid") != pid:
        stan["pid"], stan["proby"], stan["ostatni"] = pid, [], 0
    tok = max(1, znaki // 4)
    nowy = tok > int(stan.get("ostatni") or 0)
    stan["ostatni"] = tok
    proby = [x for x in stan.get("proby") or [] if teraz - x[0] <= 3.0]
    proby.append((teraz, tok))
    stan["proby"] = proby
    t0, n0 = proby[0]
    if nowy:
        llm["phase"] = "decode"
        llm["n_gen"] = tok
        llm["tok"] = round((tok - n0) / (teraz - t0), 1) if teraz - t0 >= 0.5 else 0.0
        llm["tok_szacunek"] = True

"""Proces jednej tury obcego silnika (CLI ze strumieniem JSONL) o powierzchni `sesje_omp.Rpc`."""
from __future__ import annotations

import collections
import json
import os
import queue
import signal
import subprocess
import threading
import time
from pathlib import Path

from . import Silnik, rdzen


class Odmowa(Exception):
    """Hak `przed_startem` odmawia startu tury; treść wyjątku to błąd tury."""


class JednaTura(Silnik):
    """`wyslij("prompt")` zapisuje prompt do pliku 0600 i startuje CLI; wątek tłumaczy stdout na wspólny słownik.
    Stop to SIGINT; proces bez zdarzenia wyniku kończy turę przez `koniec_procesu` (padł albo przerwany)."""
    etykieta = "?"
    nowa_grupa = True            # proces w osobnej grupie: Stop i zamknięcie sięgają też jego potomków

    def __init__(self, w, wznow: str = "", cfg: dict | None = None):
        self.w, self.wznow, self.cfg = w, str(wznow or ""), cfg or {}
        self.model = str(self.cfg.get("model") or "")
        self.proc: subprocess.Popen | None = None
        self.pid, self.od = None, time.time()
        self.zdarzenia: queue.Queue = queue.Queue()
        self._stderr: collections.deque[str] = collections.deque(maxlen=40)
        self._watek_bledow: threading.Thread | None = None
        self._n = 0
        self.prompt_id: str | None = None
        self.przerwana = self.wynik = False
        self.tl = self.tlumacz()
        self.plik = w.skrzynka / f".prompt-{self.nazwa}.md"

    # ---- do nadpisania w adapterze
    def polecenie(self, plik: Path) -> list[str]:
        raise NotImplementedError

    def srodowisko(self) -> dict[str, str]:
        return {}

    def przygotuj(self, tresc: str) -> list[str]:
        """Polecenie tury dla promptu; domyślnie prompt idzie plikiem 0600 w skrzynce."""
        self.zapisz_prompt(tresc)
        return self.polecenie(self.plik)

    def zapisz_prompt(self, tresc: str) -> None:
        fd = os.open(self.plik, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(tresc)
        os.chmod(self.plik, 0o600)

    def przed_startem(self) -> None:
        """Tuż przed startem procesu; `Odmowa(powód)` kończy turę błędem (np. zajęta blokada konta)."""

    def po_procesie(self) -> None:
        """Po końcu procesu albo nieudanym starcie (zwalnia to, co wziął `przed_startem`); bywa wołane dwa razy."""

    def tlumacz(self):
        raise NotImplementedError

    # ---- powierzchnia Rpc
    @property
    def sesja_obca(self) -> str:
        return self.tl.sesja

    def linia_modelu(self) -> str:
        return f"[Silnik tej tury: {self.etykieta}" + (f", model {self.model}" if self.model else "") + "]"

    def _okno(self) -> int:
        try:
            return int(self.cfg.get("okno") or 0)
        except (TypeError, ValueError):
            return 0

    def _odpowiedz(self, id_: str, typ: str, sukces: bool, **reszta) -> None:
        self.zdarzenia.put({"id": id_, "type": "response", "command": typ, "success": sukces, **reszta})

    def wyslij(self, typ: str, **pola) -> str:
        self._n += 1
        id_ = f"s{self._n}"
        if typ == "prompt":
            self.prompt_id = id_
            self._start(str(pola.get("message") or ""), id_)
        elif typ in ("abort", "abort_and_restore_queue"):
            self.przerwana = True
            self.sygnal(signal.SIGINT, "silniki.JednaTura.wyslij", f"Stop tury na silniku {self.nazwa}")
            self._odpowiedz(id_, typ, True, data={"steering": [], "followUp": []})
        elif typ == "get_state":
            self._odpowiedz(id_, typ, True, data={"model": {"provider": self.nazwa, "id": self.model,
                                                           "contextWindow": self._okno()}})
        elif typ == "get_session_stats":
            u = self.tl.usage
            self._odpowiedz(id_, typ, True, data={
                "tokens": {"input": u.get("inputTokens"), "output": u.get("outputTokens"),
                           "cacheRead": u.get("cacheReadTokens"), "cacheWrite": u.get("cacheWriteTokens")},
                "contextUsage": {"contextWindow": self._okno()}})
        elif typ.startswith("set_"):
            self._odpowiedz(id_, typ, True)
        else:                                        # steer, compact, remove_queued_message: nie w jednej turze
            self._odpowiedz(id_, typ, False, error=f"silnik {self.nazwa} nie zna polecenia {typ}")
        return id_

    def _start(self, tresc: str, id_: str) -> None:
        r = rdzen()
        sekrety = r.env_sekretow(self.w) if self.cfg.get("sekrety", True) else {}
        cwd = self.w.cwd if self.w.cwd and self.w.cwd.is_dir() else Path.home()
        try:
            self.przed_startem()
            self.proc = subprocess.Popen(self.przygotuj(tresc), cwd=cwd, stdin=subprocess.DEVNULL,
                                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8",
                                         errors="replace", start_new_session=self.nowa_grupa,
                                         env={**os.environ, **sekrety, r.ZMIENNA_SKRZYNKI: str(self.w.skrzynka),
                                              **self.srodowisko()})
        except (OSError, ValueError, Odmowa) as e:
            blad = str(e) if isinstance(e, Odmowa) else f"silnik {self.nazwa} nie wystartował: {e}"
            self.po_procesie()
            self.plik.unlink(missing_ok=True)
            self._odpowiedz(id_, "prompt", False, error=blad)
            self.zdarzenia.put({"type": "koniec_procesu"})
            return
        self.pid, self.od = self.proc.pid, time.time()
        threading.Thread(target=self._czytaj, daemon=True).start()
        self._watek_bledow = threading.Thread(target=self._czytaj_bledy, daemon=True)
        self._watek_bledow.start()
        threading.Thread(target=self._po_koncu, daemon=True).start()

    def _czytaj(self) -> None:
        for linia in self.proc.stdout:
            try:
                e = json.loads(linia)
                zdarzenia = self.tl.zdarzenie(e) if isinstance(e, dict) else []
            except Exception:                        # noqa: BLE001 (nieznane zdarzenie nie może urwać strumienia)
                continue
            if self.tl.model:
                self.model = self.tl.model
            for z in zdarzenia:
                if z.get("type") == "prompt_result":
                    z["id"], self.wynik = self.prompt_id, True
                self.zdarzenia.put(z)
        if self.przerwana and not self.wynik:        # Stop: proces zginął bez zdarzenia wyniku
            self.zdarzenia.put({"type": "prompt_result", "id": self.prompt_id, "status": "aborted",
                                "sessionSettled": True})
        self.plik.unlink(missing_ok=True)
        self.zdarzenia.put({"type": "koniec_procesu"})

    def _czytaj_bledy(self) -> None:
        for linia in self.proc.stderr:
            if linia.strip():
                self._stderr.append(linia.rstrip())

    def _po_koncu(self) -> None:
        """Po końcu procesu: po Stopie reszta jego grupy dostaje sygnał (agy zostawia potomka narzędzia)."""
        self.proc.wait()
        if self.przerwana:
            self._dobij_grupe("Stop tury")
        self.po_procesie()

    def _grupa(self, sig: int) -> bool:
        try:
            os.killpg(self.pid, sig)
            return True
        except OSError:
            return False

    def _dobij_grupe(self, dlaczego: str) -> None:
        """Potomkowie, którzy przeżyli lidera grupy: SIGTERM, po 2 s SIGKILL; pusta grupa: nic. Wołać po końcu lidera."""
        if not (self.nowa_grupa and self.pid and hasattr(os, "killpg")):
            return
        for sig, czas in ((signal.SIGTERM, 2.0), (signal.SIGKILL, 0.0)):
            if not self._grupa(0):
                return
            rdzen().log(self.w, f"grupa procesów {self.pid} silnika {self.nazwa} żyje po liderze ({dlaczego}): "
                                f"{signal.Signals(sig).name}")
            self._grupa(sig)
            do = time.monotonic() + czas
            while time.monotonic() < do and self._grupa(0):
                time.sleep(0.05)

    def nastepne(self, czas: float) -> dict | None:
        try:
            return self.zdarzenia.get(timeout=czas)
        except queue.Empty:
            return None

    def bledy(self) -> str:
        if self.proc is not None and self.proc.poll() is not None and self._watek_bledow is not None:
            self._watek_bledow.join(2)
        return "\n".join(self._stderr).strip()

    def sygnal(self, sig: int, kto: str, dlaczego: str) -> None:
        """Przez omp_sesje.sygnal: linia „dla omp <pid>” w sesja.log (tak jej szuka nadawca_sygnalu)."""
        if self.proc is not None and self.proc.poll() is None:
            rdzen().sygnal(self.w, self.pid, sig, kto, dlaczego, grupa=self.nowa_grupa)

    def kod(self) -> int:
        if self.proc is None:
            return 127
        try:
            return self.proc.wait(10)
        except subprocess.TimeoutExpired:
            self.sygnal(signal.SIGKILL, "silniki.JednaTura.kod", "stdout zamknięty, a proces żyje jeszcze 10 s")
            return self.proc.wait()

    def zamknij(self, szybko: bool = False, dlaczego: str = "koniec pracy skrzynki") -> None:
        p = self.proc
        if p is not None and p.poll() is None and not szybko:
            try:
                p.wait(15)
            except subprocess.TimeoutExpired:
                dlaczego += f"; {self.nazwa} nie skończył się 15 s po turze"
        if p is not None and p.poll() is None:
            self.sygnal(signal.SIGTERM, "silniki.JednaTura.zamknij", dlaczego)
            try:
                p.wait(10)
            except subprocess.TimeoutExpired:
                self.sygnal(signal.SIGKILL, "silniki.JednaTura.zamknij", dlaczego + "; SIGTERM bez skutku przez 10 s")
                p.wait()
            self._dobij_grupe("zamknięcie")
        self.po_procesie()
        self.plik.unlink(missing_ok=True)

"""Antigravity CLI przez nakładkę `agyr` (próby 10.12): polecenie jednej tury i tłumacz stream-json na słownik omp."""
from __future__ import annotations

import os
import re
import shutil
import time
from pathlib import Path

from . import rdzen
from .grok import Tlumacz as TlumaczGroka, _aktualizacja
from .jedna_tura import JednaTura, Odmowa

try:
    import fcntl
except ImportError:                              # Windows: bez blokady konta (sesje omp i tak tylko na POSIX)
    fcntl = None

MODEL = "gemini-4-neon-medium"
PROMPT_MAKS = 100_000            # bajty UTF-8 promptu w argumencie (limit jednego argumentu: 131072)
BLOKADA = Path.home() / ".jarvo" / "silniki" / "agy.lock"    # jedna tura agy naraz na konto
CZEKAJ_BLOKADY_S = 60.0
ZAJETE = "agy zajęte przez inną rozmowę"
_WYNIK = re.compile(r"Command exited with code (-?\d+)\.\n\n"
                    r"(?:Command output:\n(.*)|No output from the command\.\s*)", re.S)


def wynik_polecenia(surowy: str) -> tuple[str, bool]:
    """Wyjście `run_command` bez nagłówka agy i czy to błąd (kod ≠ 0); nieznany kształt zostaje bez zmian."""
    t = surowy.replace("\r\n", "\n")
    m = _WYNIK.fullmatch(t)
    if not m:
        return t, False
    kod, tekst = int(m.group(1)), m.group(2) or ""
    if kod:
        tekst = (tekst + "\n" if tekst else "") + f"kod wyjścia {kod}"
    return tekst, bool(kod)


class Tlumacz(TlumaczGroka):
    """Jedno zdarzenie agy → lista zdarzeń wspólnego słownika (granice i sklejanie tekstu jak u groka). Tekst idzie
    deltami `agent_response`; `result.response` biorę tylko, gdy w turze nie było żadnej delty."""

    def __init__(self):
        super().__init__()
        self.byl_tekst = False
        self.otwarte: set[str] = set()     # narzędzia po starcie, przed końcem

    def zdarzenie(self, e: dict) -> list[dict]:
        typ = e.get("event")
        if typ == "init":
            i = e["init"] if isinstance(e.get("init"), dict) else {}
            self.sesja, self.model = str(e.get("conversation_id") or ""), str(i.get("model") or "")
        elif typ == "step_update":
            s = e["step_update"] if isinstance(e.get("step_update"), dict) else {}
            if s.get("step_type") == "agent_response":
                out = self._delta(str(s.get("text_delta") or ""))
                if s.get("state") == "DONE":           # DONE bywa z ostatnią deltą; koniec bloku tekstu
                    self._granica()
                return out
            if s.get("step_type") == "tool":
                return self._krok(s)
        elif typ == "result":
            return self._wynik(e["result"] if isinstance(e.get("result"), dict) else {})
        return []                                      # `user_input` i nieznane zdarzenia: pomijane

    def _delta(self, d: str) -> list[dict]:
        if not d:
            return []
        self.delty += d
        self.byl_tekst = True
        return [_aktualizacja("text_delta", delta=d)]

    def _krok(self, s: dict) -> list[dict]:
        info = s["tool_info"] if isinstance(s.get("tool_info"), dict) else {}
        p = info["parameters"] if isinstance(info.get("parameters"), dict) else {}
        obca = str(s.get("tool_name") or info.get("name") or "narzedzie")
        polecenie = obca == "run_command"
        nazwa = "bash" if polecenie else obca
        args = {"command": str(p.get("CommandLine") or "")} if polecenie else p     # heredoc dosłownie
        ident = f"k{s.get('step_index')}"
        out: list[dict] = []
        if ident not in self.otwarte:                  # start raz, także gdy przyszło samo DONE
            self.otwarte.add(ident)
            tekst = self._tekst()
            tresc = ([{"type": "text", "text": tekst}] if tekst else []) + [
                {"type": "toolCall", "id": ident, "name": nazwa, "arguments": args}]
            out = [{"type": "message_end", "message": {"role": "assistant", "content": tresc}},
                   {"type": "tool_execution_start", "toolCallId": ident, "toolName": nazwa, "args": args, "intent": ""}]
        if s.get("state") != "DONE":
            return out
        self.otwarte.discard(ident)
        surowy = info["output"] if isinstance(info.get("output"), str) else ""
        tekst, blad = wynik_polecenia(surowy) if polecenie else (surowy, False)
        return out + [{"type": "tool_execution_end", "toolCallId": ident, "toolName": nazwa, "result": tekst,
                       "isError": blad}]

    def _wynik(self, r: dict) -> list[dict]:
        u = r["usage"] if isinstance(r.get("usage"), dict) else {}
        self.usage = {"inputTokens": u.get("input_tokens"), "outputTokens": u.get("output_tokens"),
                      "cacheReadTokens": u.get("cache_read_tokens")}
        out = [] if self.byl_tekst else self._delta(str(r.get("response") or ""))
        tekst = self._tekst()
        if tekst:
            out.append({"type": "message_end", "message": {"role": "assistant",
                                                           "content": [{"type": "text", "text": tekst}]}})
        status, blad = str(r.get("status") or ""), str(r.get("error") or "")
        wynik = {"type": "prompt_result", "status": "completed", "sessionSettled": True}
        if status != "SUCCESS" and blad == "interrupted":      # SIGINT: Stop
            wynik["status"] = "aborted"
        elif status != "SUCCESS":
            wynik.update(status="error", error={"message": f"agy: {blad or status or 'tura z błędem'}"})
        return out + [wynik]


class Agy(JednaTura):
    """`agyr --model <model> --disable-slash-commands --dangerously-skip-permissions --output-format stream-json
    [--conversation <id>] -p <prompt>`; prompt ponad PROMPT_MAKS bajtów idzie plikiem 0600 w skrzynce, a argumentem
    krótkie wskazanie pliku. Na czas procesu flock na BLOKADA (jedna tura agy naraz na konto)."""
    nazwa, etykieta = "agy", "Antigravity"

    def __init__(self, w, wznow: str = ""):
        cfg = dict(rdzen().konfig_silnika(w, "agy"))
        cfg["model"] = str(cfg.get("model") or MODEL)
        zapas = Path.home() / ".local" / "bin" / "agyr"      # usługa ma krótszy PATH niż terminal
        self.program = (os.environ.get("JARVO_AGY") or os.path.expanduser(str(cfg.get("program") or ""))
                        or shutil.which("agyr") or str(zapas))
        self.model_wpisu = cfg["model"]
        self._blokada = None
        super().__init__(w, wznow, cfg)

    def przygotuj(self, tresc: str) -> list[str]:
        tresc = tresc.replace("\0", "")
        if len(tresc.encode("utf-8", "replace")) > PROMPT_MAKS:
            self.zapisz_prompt(tresc)
            tresc = f"Twoje zadanie i cały kontekst są w pliku {self.plik}. Przeczytaj go w całości i wykonaj."
        cmd = [self.program, "--model", self.model_wpisu, "--disable-slash-commands", "--dangerously-skip-permissions",
               "--output-format", "stream-json"]
        if self.wznow:
            cmd += ["--conversation", self.wznow]
        return cmd + ["-p", tresc]

    def przed_startem(self) -> None:
        if fcntl is None:
            return
        BLOKADA.parent.mkdir(parents=True, exist_ok=True)
        f = BLOKADA.open("a")
        do = time.monotonic() + CZEKAJ_BLOKADY_S
        while True:
            try:
                fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
                self._blokada = f
                return
            except BlockingIOError:
                if time.monotonic() >= do:
                    f.close()
                    raise Odmowa(ZAJETE) from None
                time.sleep(0.2)

    def po_procesie(self) -> None:
        f, self._blokada = self._blokada, None
        if f is not None:
            f.close()                                  # zamknięcie pliku zwalnia flock

    def tlumacz(self) -> Tlumacz:
        return Tlumacz()

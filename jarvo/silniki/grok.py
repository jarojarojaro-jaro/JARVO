"""Grok Build (1.0.106, próby 10.12): polecenie jednej tury i tłumacz strumienia stream-json na słownik omp."""
from __future__ import annotations

import os
from pathlib import Path

from . import rdzen
from .jedna_tura import JednaTura


def _aktualizacja(typ: str, **pola) -> dict:
    return {"type": "message_update", "assistantMessageEvent": {"type": typ, **pola}}


def _tekst_wiadomosci(m) -> str:
    tresc = m.get("content") if isinstance(m, dict) else None
    return "".join(str(c.get("text") or "") for c in tresc or [] if isinstance(c, dict) and c.get("type") == "text")


class Tlumacz:
    """Jedno zdarzenie groka → lista zdarzeń wspólnego słownika. Tekst przed narzędziem wychodzi jako `message_end`
    z `toolCall` (komentarz), tekst przed `result` jako odpowiedź; `result.result` skleja wszystko, więc go nie biorę."""

    def __init__(self):
        self.sesja, self.model = "", ""
        self.usage: dict = {}
        self.delty = ""                # delty tekstu od ostatniej granicy
        self.bloki: list[str] = []     # skończone bloki tekstu czekające na message_end

    def _granica(self) -> None:
        if self.delty:
            self.bloki.append(self.delty)
            self.delty = ""

    def _tekst(self) -> str:
        self._granica()
        bloki, self.bloki = self.bloki, []
        return "\n\n".join(b.strip() for b in bloki if b.strip())

    def zdarzenie(self, e: dict) -> list[dict]:
        typ, pod = e.get("type"), e.get("subtype")
        if typ == "system" and pod == "init":
            self.sesja, self.model = str(e.get("session_id") or ""), str(e.get("model") or "")
        elif typ == "thinking":
            self._granica()
            if pod == "delta" and e.get("text"):
                return [_aktualizacja("thinking_delta", delta=str(e["text"]))]
            if pod == "completed":
                return [_aktualizacja("thinking_end")]
        elif typ == "assistant":
            t = _tekst_wiadomosci(e.get("message"))
            if t and self.delty and t == self.delty:   # cały tekst bloku po deltach: już nadany, bez dubla
                self._granica()
            elif t:
                self.delty += t
                return [_aktualizacja("text_delta", delta=t)]
        elif typ == "tool_call":
            return self._narzedzie(e, pod)
        elif typ == "result":
            self.usage = e["usage"] if isinstance(e.get("usage"), dict) else {}
            tekst = self._tekst()
            out = [{"type": "message_end", "message": {"role": "assistant",
                                                       "content": [{"type": "text", "text": tekst}]}}] if tekst else []
            wynik = {"type": "prompt_result", "status": "error" if e.get("is_error") else "completed",
                     "sessionSettled": True}
            if e.get("is_error"):
                wynik["error"] = {"message": f"grok: tura z błędem ({pod or 'bez opisu'})"}
            return out + [wynik]
        return []                                      # `user` (echo promptu) i nieznane zdarzenia: pomijane

    def _narzedzie(self, e: dict, pod) -> list[dict]:
        tc = e["tool_call"] if isinstance(e.get("tool_call"), dict) else {}
        klucz = next((k for k, v in tc.items() if k.endswith("ToolCall") and isinstance(v, dict)), "")
        d = tc.get(klucz) or {}
        a = d["args"] if isinstance(d.get("args"), dict) else {}
        nazwa = "bash" if klucz == "shellToolCall" else (klucz[:-len("ToolCall")] or "narzedzie")
        ident = str(e.get("call_id") or "")
        if pod == "started":
            args = {"command": str(a.get("command") or "")} if nazwa == "bash" else a   # heredoc dosłownie
            tekst = self._tekst()
            tresc = ([{"type": "text", "text": tekst}] if tekst else []) + [
                {"type": "toolCall", "id": ident, "name": nazwa, "arguments": args}]
            return [{"type": "message_end", "message": {"role": "assistant", "content": tresc}},
                    {"type": "tool_execution_start", "toolCallId": ident, "toolName": nazwa, "args": args,
                     "intent": str(a.get("description") or "")}]
        if pod != "completed":
            return []
        r = d["result"] if isinstance(d.get("result"), dict) else {}
        ok = r.get("success")
        if isinstance(ok, dict):
            tekst = next((ok[k] for k in ("stdout", "content") if isinstance(ok.get(k), str)), "")
        else:                                          # brak `success` = błąd (próba: failure z exitCode)
            f = r["failure"] if isinstance(r.get("failure"), dict) else {}
            tekst = "".join(f[k] for k in ("stdout", "stderr") if isinstance(f.get(k), str))
            if f.get("exitCode") is not None:
                tekst = (tekst + "\n" if tekst else "") + f"kod wyjścia {f['exitCode']}"
        return [{"type": "tool_execution_end", "toolCallId": ident, "toolName": nazwa, "result": tekst,
                 "isError": not isinstance(ok, dict)}]


class Grok(JednaTura):
    """`grok --prompt-file <plik> --always-approve --no-memory --output-format stream-json
    --include-partial-messages [-m <model>] [-r <session_id>]`; `-p` nie łączy się z `--prompt-file`."""
    nazwa, etykieta = "grok", "Grok Build"

    def __init__(self, w, wznow: str = ""):
        cfg = rdzen().konfig_silnika(w, "grok")
        self.dom = Path(os.path.expanduser(str(cfg.get("dom") or "~/.grok")))
        self.program = (os.environ.get("JARVO_GROK") or os.path.expanduser(str(cfg.get("program") or ""))
                        or str(self.dom / "bin" / "grok"))
        self.model_wpisu = str(cfg.get("model") or "")
        super().__init__(w, wznow, cfg)

    def polecenie(self, plik: Path) -> list[str]:
        cmd = [self.program, "--prompt-file", str(plik), "--always-approve", "--no-memory", "--output-format",
               "stream-json", "--include-partial-messages"]
        if self.model_wpisu:
            cmd += ["-m", self.model_wpisu]
        if self.wznow:                                 # wznowienie z promptem z pliku: wymaga próby
            cmd += ["-r", self.wznow]
        return cmd

    def srodowisko(self) -> dict[str, str]:
        return {"GROK_HOME": str(self.dom)}

    def tlumacz(self) -> Tlumacz:
        return Tlumacz()

#!/usr/bin/env python3
"""Prawdziwy omp i skrzynka Jarva przy dużym wyjściu narzędzia (22.12: przepełniony bufor omp, 5 zgubionych wiadomości).

    python tests/live/omp_duzy_strumien.py <program omp> [linii] [--bez-ochrony]

Model to mały serwer w tym procesie (API OpenAI): pierwsza odpowiedź uruchamia narzędzie bash z dużym wyjściem, druga
oddaje tekst. Wszystko w katalogu tymczasowym z własnym HOME, bez kont i bez sieci poza tym komputerem. `--bez-ochrony`:
klient sprzed poprawki (bez `set_event_filter` i ze wszystkimi ramkami w kolejce), do porównania. Wynik: JSON, kod 0 = wiadomość ma
całą odpowiedź, a panel koniec narzędzia. Uruchamiać na maszynie do testów, nie obok żywej sesji."""
from __future__ import annotations

import hashlib
import json
import os
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))

ODPOWIEDZ = "Budowa skończona. " + " ".join(f"Wynik {hashlib.md5(str(i).encode()).hexdigest()} ąę." for i in range(90)) + "OSTATNIE SŁOWO"
SESJA = "01a0b0c0-1111-7222-8333-444455556666"


class Model(BaseHTTPRequestHandler):
    linii = 1000
    zapytania: list = []

    def log_message(self, *a):
        pass

    def do_POST(self):
        cialo = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.zapytania.append(len(cialo.get("messages") or []))
        po_narzedziu = any(m.get("role") == "tool" for m in cialo.get("messages") or [])
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()

        def czesc(delta, koniec=None):
            d = {"id": "x", "object": "chat.completion.chunk", "created": 1, "model": "proba",
                 "choices": [{"index": 0, "delta": delta, "finish_reason": koniec}]}
            self.wfile.write(b"data: " + json.dumps(d).encode() + b"\n\n")
            self.wfile.flush()

        if po_narzedziu:
            for i in range(0, len(ODPOWIEDZ), 7):
                czesc({"role": "assistant", "content": ODPOWIEDZ[i:i + 7]})
            czesc({}, "stop")
        else:
            # długie polecenie pisane po kawałku (pełna wiadomość przy każdym kawałku) i długie wyjście, linia po linii
            plik = "\n".join(hashlib.sha256(str(i).encode()).hexdigest() for i in range(self.linii * 4))
            polecenie = (f"cat > plik.txt <<'EOF'\n{plik}\nEOF\n"
                         f"for i in $(seq 1 {self.linii}); do printf 'linia %05d %0600d\\n' $i 0; "
                         "[ $((i % 20)) = 0 ] && sleep 0.01; done; wc -l < plik.txt; echo KONIEC BUDOWY")
            arg = json.dumps({"command": polecenie, "timeout": 120, "i": "Buduję"})
            czesc({"role": "assistant", "tool_calls": [{"index": 0, "id": "call_1", "type": "function",
                                                        "function": {"name": "bash", "arguments": ""}}]})
            for i in range(0, len(arg), 50):
                czesc({"tool_calls": [{"index": 0, "function": {"arguments": arg[i:i + 50]}}]})
            czesc({}, "tool_calls")
        self.wfile.write(b"data: [DONE]\n\n")


def main() -> int:
    program, *reszta = [x for x in sys.argv[1:] if not x.startswith("--")]
    Model.linii = int(reszta[0]) if reszta else 1000
    serwer = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=serwer.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory() as k:
        dom = Path(k)
        os.environ.update(HOME=str(dom), JARVO_OMP=str(Path(program).resolve()), PI_CODING_AGENT_DIR=str(dom / "agent"))
        (dom / "agent").mkdir()
        (dom / "agent" / "models.yml").write_text(json.dumps({"providers": {"proba": {
            "baseUrl": f"http://127.0.0.1:{serwer.server_port}/v1", "apiKey": "lokalny", "api": "openai-completions",
            "models": [{"id": "proba", "name": "Proba", "contextWindow": 200000, "maxTokens": 8000, "input": ["text"]}]}}}))
        from jarvo import sesje_omp as so
        om = so.rdzen
        so.BEZCZYNNA_S = 0.0
        zliczone: dict[str, int] = {}
        if "--bez-ochrony" in sys.argv:
            ramka = so.Rpc.ramka
            so.Rpc.ramka = lambda self, d: None if d.get("type") == "set_event_filter" else ramka(self, d)
            so.Rpc._odloz = lambda self, r: False
        nastepne, najwiecej = so.Rpc.nastepne, [0]

        def licz(self, czas):
            najwiecej[0] = max(najwiecej[0], self.zdarzenia.qsize())
            e = nastepne(self, czas)
            if e is not None:
                zliczone[str(e.get("type"))] = zliczone.get(str(e.get("type")), 0) + 1
            return e

        so.Rpc.nastepne = licz
        w = om.wpis_z("proba", {"nazwa": "Próba", "skrzynka": str(dom / "skrzynka"), "czat": "-1", "watek": "1", "panel": {
            "zaplecze": "omp", "sesje": str(dom / "sesje"), "sesja": SESJA, "cwd": str(dom),
            "omp_arg": ["--model", "proba/proba"]}}, dom)
        w.katalogi()
        w.sesje.mkdir(exist_ok=True)
        # `--resume` wymaga istniejącej sesji
        (w.sesje / f"2026-12-29T10-00-00-000Z_{SESJA}.jsonl").write_text(json.dumps(
            {"type": "session", "version": 3, "id": SESJA, "timestamp": "2026-12-29T10:00:00.000Z", "cwd": str(dom)}) + "\n")
        om.wyslij(w, "zbuduj", "k1")
        start = time.monotonic()
        so.skrzynka(w)
        p = om.przebieg(w, "k1")
        zdarzenia = om.ogon(w, p["tura"])[0] if p.get("tura") else []
        konce = [z for z in zdarzenia if z["typ"] == "narzedzie_koniec"]
        wynik = {"program": program, "ochrona": "--bez-ochrony" not in sys.argv, "linii": Model.linii, "stan": p["stan"],
                 "odpowiedz_cala": p.get("odpowiedz") == ODPOWIEDZ, "procesow": log(w).count("proces omp rpc") - log(w).count("skończył się"),
                 "koniec_narzedzia": bool(konce) and "KONIEC BUDOWY" in konce[-1]["tekst"],
                 "wyjsc_na_zywo": sum(z["typ"] == "wyjscie" for z in zdarzenia),
                 "tekst_na_zywo_caly": "".join(z["tekst"] for z in zdarzenia if z["typ"] == "delta") == ODPOWIEDZ,
                 "zdarzen": zliczone, "najwiecej_w_kolejce": najwiecej[0], "s": round(time.monotonic() - start, 1),
                 "blad": str(p.get("blad") or "")[-300:], "log": log(w)[-900:]}
        print(json.dumps(wynik, ensure_ascii=False, indent=1))
        return 0 if wynik["stan"] == "gotowe" and wynik["odpowiedz_cala"] and wynik["koniec_narzedzia"] else 1


def log(w) -> str:
    try:
        return (w.skrzynka / "sesja.log").read_text(encoding="utf-8")
    except OSError:
        return ""


if __name__ == "__main__":
    sys.exit(main())

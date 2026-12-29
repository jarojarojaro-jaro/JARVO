#!/usr/bin/env python3
"""Wiadomości właściciela wykonane raz, w każdym momencie końca tury i po zabiciu bramy. Prawdziwa brama Hermesa
(osobny proces), prawdziwy silnik i trasy panelu, udawany model, puste dane, bez poświadczeń. Na maszynie próbnej:

    python tests/live/dopisek_raz.py --hermes <katalog Hermesa> --python <python Hermesa> [--momentow 24] [--krok-ms 100]

- `koniec`: zlecenie, a po i * krok ms od jego przyjęcia dopisek; osobno z krokiem narzędzia i w profilu lekkim.
  Potem spokojna wiadomość wypłukuje bufor bramy. Liczy się, ile razy znacznik dopisku stoi w zapisie Hermesa
  jako słowa właściciela: 0 = zgubiony, 2 = wykonany dwa razy.
- `restart`: SIGKILL bramy w trakcie tury z dopiskiem i wiadomością w kolejce.
- `limit`: `max_turns: none` nie kończy tury po wielu krokach, a strażnik pętli Hermesa dalej każe zmienić drogę.
Kod 0 tylko, gdy wszystko się zgadza.
"""
from __future__ import annotations

import argparse
import collections
import concurrent.futures
import http.server
import json
import os
import re
import shlex
import signal
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

import yaml

REPO = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(REPO), str(REPO / "tests")]
import test_silnik_rozmow as T  # noqa: E402

KLUCZ = "proba-" * 6 + "1"
AKTYWNE = T.M.przebiegi.STANY_AKTYWNE
KROKI_PETLI = 14


def tekst(m):
    c = m.get("content")
    return c if isinstance(c, str) else " ".join(x.get("text", "") for x in c or [] if isinstance(x, dict))


class Model(http.server.BaseHTTPRequestHandler):
    """Odpowiedź przez ok. 1,2 s; `NARZEDZIE` w zleceniu = najpierw krok, `PETLA` = to samo nieudane wywołanie w kółko."""
    protocol_version = "HTTP/1.1"
    petla: list[str] = []
    slad: Path

    def log_message(self, *a):
        pass

    def _json(self, d):
        b = json.dumps(d).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b)))
        self.end_headers()
        self.wfile.write(b)

    def do_GET(self):
        self._json({"data": [{"id": "proba", "object": "model"}]})

    def do_POST(self):
        d = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        wiad = d["messages"]
        ostatnia = tekst(next((m for m in reversed(wiad) if m["role"] == "user"), {}))
        if not d.get("stream"):
            return self._json({"id": "x", "object": "chat.completion", "model": "proba", "choices": [
                {"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True

        def kawalek(delta, koniec=None):
            self.wfile.write(b"data: " + json.dumps({"id": "x", "object": "chat.completion.chunk", "model": "proba",
                             "choices": [{"index": 0, "delta": delta, "finish_reason": koniec}]}).encode() + b"\n\n")
            self.wfile.flush()

        def narzedzie(polecenie):
            kawalek({"role": "assistant", "tool_calls": [{"index": 0, "id": f"c{time.time_ns()}", "type": "function",
                     "function": {"name": "terminal", "arguments": json.dumps({"command": polecenie})}}]})
            kawalek({}, "tool_calls")

        try:
            wyniki = [tekst(m) for m in wiad if m["role"] == "tool"]
            if "PETLA" in ostatnia and d.get("tools") and len(wyniki) < KROKI_PETLI:
                Model.petla = wyniki
                # Wywołania proponowane przez model to nie liczba wykonań. Liczymy skutki prawdziwego polecenia.
                if len(wyniki) < 6:
                    narzedzie(f"printf x >> {shlex.quote(str(Model.slad))}; false")
                else:
                    narzedzie(f"printf '%s,' {len(wyniki)} >> {shlex.quote(str(Model.slad.with_suffix('.dalej')))}")
            elif "NARZEDZIE" in ostatnia and wiad[-1]["role"] == "user" and d.get("tools"):
                narzedzie("sleep 0.5")
            else:
                if "PETLA" in ostatnia:
                    Model.petla = wyniki
                for i in range(200 if "DLUGO" in ostatnia else 12):
                    kawalek({"role": "assistant", "content": f"Słowo {i}. "})
                    time.sleep(0.1)
                kawalek({}, "stop")
            self.wfile.write(b"data: [DONE]\n\n")
        except OSError:
            pass


def wolny_port():
    with socket.socket() as g:
        g.bind(("127.0.0.1", 0))
        return g.getsockname()[1]


class Swiat(T.Swiat):
    """Trasy i silnik panelu w tym procesie; brama to prawdziwy Hermes na porcie z `<dane>/.env`."""

    def __init__(self, kat: Path, o):
        self.o, self.kat = o, kat
        super().__init__(kat)

    def _silnik(self):
        if not (self.home / ".env").exists():
            self._przygotuj()
            self.uruchom_brame()
        s = T.M.silnik.Silnik(moduly=T.M, home=self.home, jarvo_dir=self.jarvo, api_base=T.M.brama.adres_api(self.home),
                              agenci=self.agenci, hub=self.hub, log=self.logi.append)
        s.start(czekaj=10)
        assert s.dziala(), s.blad
        return s

    def _przygotuj(self):
        self.port, port_modelu = wolny_port(), wolny_port()
        srv = http.server.ThreadingHTTPServer(("127.0.0.1", port_modelu), Model)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        adres = f"http://127.0.0.1:{port_modelu}/v1"
        dostawca = {"proba": {"name": "proba", "api": adres, "base_url": adres, "api_key": "x",
                              "transport": "chat_completions", "models": {"proba": {"context_length": 200000}}}}
        # wartość z profilu, który idzie do właściciela, a nie przepisana do próby
        profil = yaml.safe_load((REPO / "profiles/jarvo/config.yaml").read_text(encoding="utf-8"))
        kroki = profil["agent"]["max_turns"]
        konfig = {"_config_version": 60, "model": {"provider": "proba", "default": "proba", "context_length": 200000},
                  "providers": dostawca, "agent": {"max_turns": kroki},
                  "tool_loop_guardrails": profil.get("tool_loop_guardrails", {}),
                  "gateway": {"multiplex_profiles": True, "profile_routes": []},
                  "platforms": {"telegram": {"enabled": False}},
                  "plugins": {"enabled": ["jarvo-sesje"], "stream_reasoning_deltas": True, "load_timeout_seconds": 240},
                  "approvals": {"mode": "off"}, "memory": {"memory_enabled": False, "user_profile_enabled": False},
                  "kanban": {"dispatch_in_gateway": False},
                  "platform_toolsets": {"api_server": ["terminal"], "cli": ["terminal"]}}
        for kat in (self.home, *(self.home / "profiles" / a for a in ("jarvo", "jarvo-lekki", "test-e2e-a"))):
            kat.mkdir(parents=True, exist_ok=True)
            k = json.loads(json.dumps(konfig))
            if kat.name == "test-e2e-a":
                k["agent"]["max_turns"] = 5             # kontrola: ten sam model, zwykły limit
            (kat / "config.yaml").write_text(json.dumps(k), encoding="utf-8")
            (kat / "state.db").unlink(missing_ok=True)  # bazę zakłada Hermes
            (kat / ".env").write_text(f"API_SERVER_KEY={KLUCZ}\nAPI_SERVER_ENABLED=true\nAPI_SERVER_PORT={self.port}\n",
                                      encoding="utf-8")
            shutil.copytree(REPO / "sesje/plugin", kat / "plugins/jarvo-sesje", ignore=shutil.ignore_patterns("__pycache__"))

    def uruchom_brame(self):
        env = {"HOME": str(self.kat), "PATH": os.environ["PATH"], "HERMES_HOME": str(self.home), "LANG": "C.UTF-8",
               "PYTHONDONTWRITEBYTECODE": "1", "HERMES_GATEWAY_DETACHED": "1", "HERMES_SUPERVISED_CHILD": "1",
               "JARVO_DATA_DIR": str(self.jarvo), "JARVO_ROOT": str(self.kat / "root"), "PYTHONPATH": self.o.hermes}
        self.proces = subprocess.Popen([self.o.python, "-P", "-m", "hermes_cli.main", "gateway", "run", "--external-supervisor"],
                                       env=env, cwd=self.home, stdout=(self.kat / "brama.log").open("ab"),
                                       stderr=subprocess.STDOUT, start_new_session=True)
        koniec = time.monotonic() + 180
        while time.monotonic() < koniec:
            assert self.proces.poll() is None, (self.kat / "brama.log").read_text(encoding="utf-8", errors="replace")[-3000:]
            try:
                urllib.request.urlopen(f"http://127.0.0.1:{self.port}/health", timeout=2).read()
                return
            except OSError:
                time.sleep(0.3)
        raise AssertionError("brama nie odpowiada")

    def zabij_brame(self):
        os.killpg(self.proces.pid, signal.SIGKILL)
        self.proces.wait(10)

    # ---- skróty próby
    def wyslij_(self, wid, tresc, klucz, **kw):
        for _ in range(120):
            r = self.wyslij(wid, tresc, klucz=klucz, **kw)
            if r.status_code != 429:
                assert r.status_code == 202, r.text
                return r.json()["przebiegi"][0]["id"]
            time.sleep(1)
        raise AssertionError("panel wciąż odmawia (429)")

    def zacznij(self, tresc, klucz):
        for _ in range(120):
            r = self.k.post(f"{T.P}/rozmowy", json={"wiadomosc": {"tekst": tresc, "klucz": klucz}})
            if r.status_code != 429:
                assert r.status_code == 201, r.text
                return r.json()["watek"]["id"], r.json()["przebiegi"][0]["id"]
            time.sleep(1)
        raise AssertionError("panel wciąż odmawia (429)")

    def cisza(self, wid, czas=90):
        """Rozmowa bez pracy przez sekundę (dopisek może ruszyć chwilę po końcu tury)."""
        spokoj, koniec = None, time.monotonic() + czas
        while time.monotonic() < koniec:
            if any(p["stan"] in AKTYWNE for p in self.sil.db.przebiegi_watku(wid)):
                spokoj = None
            elif spokoj is None:
                spokoj = time.monotonic()
            elif time.monotonic() - spokoj > 1:
                return
            time.sleep(0.1)
        raise AssertionError(f"{wid} nie skończyła pracy: " + str([(p["id"], p["stan"], p["powod"], p["blad"])
                             for p in self.sil.db.przebiegi_watku(wid)]))

    def wiersze_wlasciciela(self, profil):
        with sqlite3.connect(f"file:{self.home}/profiles/{profil}/state.db?mode=ro", uri=True) as c:
            for tresc, rodzaj in c.execute("SELECT content, display_kind FROM messages WHERE role = 'user' ORDER BY id"):
                # linia panelu cytuje wcześniejsze zlecenie, więc liczą się tylko całe linie właściciela
                yield re.sub(r"\[Panel:[^\n]*", "", tresc or "").splitlines(), rodzaj or "wiadomość"


def moment(s, nazwa, i, zlecenie, krok_ms):
    od = time.monotonic()
    wid, _pid = s.zacznij(f"{zlecenie} {i}", f"{nazwa}-z-{i:03d}")
    znak = f"DOPISEK-{nazwa}-{i:03d}"
    time.sleep(max(0.0, od + i * krok_ms / 1000 - time.monotonic()))
    s.wyslij_(wid, znak, f"{nazwa}-d-{i:03d}", tryb_kolejki="dopisz")
    s.cisza(wid)
    s.wyslij_(wid, "SPOKOJNA", f"{nazwa}-s-{i:03d}")
    s.cisza(wid)
    pozycje = s.k.get(f"{T.P}/rozmowy/{wid}/os?limit=60").json()["pozycje"]
    widac = sum(znak in str(x.get("tekst")) for x in pozycje if x["rodzaj"] in ("wlasciciel", "obca", "dopisano"))
    return znak, widac, "[Panel:" in json.dumps(pozycje)


def konce(s, nazwa, zlecenie, profil, momentow, krok_ms):
    with concurrent.futures.ThreadPoolExecutor(4) as pula:
        wyniki = list(pula.map(lambda i: moment(s, nazwa, i, zlecenie, krok_ms), range(momentow)))
    ile = collections.defaultdict(list)
    for linie, rodzaj in s.wiersze_wlasciciela(profil):
        for z in linie:
            if z.startswith("DOPISEK-"):
                ile[z].append(rodzaj)
    zle = [(z, ile[z], widac, slad) for z, widac, slad in wyniki if len(ile[z]) != 1 or widac != 1 or slad]
    rodzaje = collections.Counter(ile[z][0] for z, _w, _s in wyniki if ile[z])
    print(f"{nazwa}: momentów {momentow}, raz {sum(len(ile[z]) == 1 for z, _w, _s in wyniki)}, podwójnych "
          f"{sum(len(ile[z]) > 1 for z, _w, _s in wyniki)}, zgubionych {sum(not ile[z] for z, _w, _s in wyniki)}; "
          f"droga {dict(rodzaje)}; błędy {zle}", flush=True)
    return not zle


def restart(s):
    wid, pid = s.zacznij("DLUGO zlecenie przed awarią", "r-z")
    s.do_stanu(pid, "pracuje", czas=30)
    time.sleep(1)
    d = s.wyslij_(wid, "DOPISEK-awaria-1", "r-d", tryb_kolejki="dopisz")
    s.zabij_brame()
    n = s.wyslij_(wid, "NASTEPNA-po-awarii", "r-n")
    s.uruchom_brame()
    od = time.monotonic()
    s.cisza(wid, 120)
    ile = time.monotonic() - od
    stany = {k: (s.p(x)["stan"], (s.p(x).get("blad") or {}).get("kod")) for k, x in (("praca", pid), ("dopisek", d), ("nastepna", n))}
    linie = [li for w, _r in s.wiersze_wlasciciela("jarvo") for li in w]
    razy = {z: linie.count(z) for z in ("DLUGO zlecenie przed awarią", "DOPISEK-awaria-1", "NASTEPNA-po-awarii")}
    print(f"restart: spokój po {ile:.1f} s od powrotu bramy; {stany}; wiersze {razy}", flush=True)
    # następna wiadomość może wejść do tury dopisku, jeśli ta jeszcze pracuje
    return (stany["praca"] == ("przerwane", "przerwana_restartem") and stany["dopisek"][0] == "gotowe"
            and stany["nastepna"][0] in ("gotowe", "wlaczony") and set(razy.values()) == {1} and ile < 60)


def limit(s):
    wynik = {}
    for nazwa, polecenie in (("pl", "PETLA sprawdź i spróbuj inaczej"), ("en", "PETLA check and try another way"),
                              ("kontrola", "@teste2ea PETLA")):
        Model.petla = []
        Model.slad = s.kat / ("wykonania-" + nazwa)
        wid, pid = s.zacznij(polecenie, "l-" + nazwa)
        s.cisza(wid)
        dalej = Model.slad.with_suffix(".dalej")
        wynik[nazwa] = (len(Model.petla), s.p(pid)["stan"], Model.slad.read_text() if Model.slad.exists() else "",
                        dalej.read_text() if dalej.exists() else "")
    print(f"limit: propozycje, stan, niepowodzenia i wykonane inne kroki: {wynik}", flush=True)
    poprawnie = (KROKI_PETLI, "gotowe", "xxx", "".join(f"{i}," for i in range(6, KROKI_PETLI)))
    return wynik["pl"] == wynik["en"] == poprawnie and 0 < wynik["kontrola"][0] <= 6 and not wynik["kontrola"][3]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--hermes", required=True)
    p.add_argument("--python", required=True)
    p.add_argument("--momentow", type=int, default=24)
    p.add_argument("--krok-ms", type=int, default=100)
    p.add_argument("--tylko-petla", action="store_true", help="zmierz same wykonania powtarzanego kroku i zmianę drogi")
    o = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="dopisek-", ignore_cleanup_errors=True) as k:
        s = None
        try:
            s = Swiat(Path(k), o)
            wid, _ = s.zacznij("ROZGRZEWKA", "rozgrzewka")      # pierwsza tura ładuje biblioteki
            s.cisza(wid, 180)
            if o.tylko_petla:
                return 0 if limit(s) else 1
            dobrze = [konce(s, "tekst", "ZLECENIE", "jarvo", o.momentow, o.krok_ms),
                      konce(s, "krok", "ZLECENIE NARZEDZIE", "jarvo", o.momentow, o.krok_ms)]
            s.sil.rejestr.wybierz_tryb = lambda *a: {"tryb": "lekki", "powod": "Tryb lekki", "powod_en": "Light mode"}
            dobrze.append(konce(s, "lekki", "ZLECENIE", "jarvo-lekki", o.momentow, o.krok_ms))
            s.sil.rejestr.wybierz_tryb = None
            dobrze += [limit(s), restart(s)]
            print("WYNIK", dobrze, flush=True)
            return 0 if all(dobrze) else 1
        except BaseException:
            print((Path(k) / "brama.log").read_text(encoding="utf-8", errors="replace")[-4000:])
            print("\n".join(s.logi[-40:]) if s else "")
            raise
        finally:
            if s:
                s.zabij_brame()
                s.zamknij()


if __name__ == "__main__":
    sys.exit(main())

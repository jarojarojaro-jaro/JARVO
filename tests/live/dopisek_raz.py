#!/usr/bin/env python3
"""Każda wiadomość właściciela wykonana dokładnie raz, w każdym momencie końca tury. Prawdziwa brama Hermesa i panel,
udawany model, puste dane, bez sieci i bez poświadczeń (bwrap; tylko Linux).

    python3 tests/live/dopisek_raz.py --hermes <katalog Hermesa> --panel <jarvo-panel> --rdzen <moduł jarvo_rdzen> \
        [--momentow 64] [--krok-ms 100] [--narzedzie] [--dopiskow 1] [--odstep-ms 300] [--naraz 4]

W osobnych rozmowach: zlecenie, a po `i * krok` ms od jego przyjęcia dopisek z własnym znacznikiem. Potem jedna spokojna
wiadomość wypłukuje to, co zostało w buforze bramy. Model liczy, ile razy znacznik stoi w rozmowie: 0 = zgubiony,
2 = wykonany dwa razy. Kod 0 tylko przy samych jedynkach.
"""
import argparse, collections, concurrent.futures, http.server, json, os, pathlib, re, shutil, signal, sqlite3
import subprocess, sys, tempfile, threading, time, urllib.error, urllib.request

REPO = pathlib.Path(__file__).resolve().parents[2]
PANEL, BRAMA, MODEL = 19371, 19372, 19373
KLUCZ = "proba-" * 6 + "1"
API = f"http://127.0.0.1:{PANEL}/api/plugins/jarvo-hq"
NAG = {"X-Jarvo-Request": "1", "X-Hermes-Session-Token": KLUCZ, "Origin": f"http://127.0.0.1:{PANEL}",
       "Sec-Fetch-Site": "same-origin", "Content-Type": "application/json"}
ZNACZNIK = re.compile(r"DOPISEK-\d+-\d+")
KONIEC = {"gotowe", "blad", "zatrzymane", "anulowane", "przerwane", "wlaczony"}
OPCJE = None


def tekst(m):
    c = m.get("content")
    return c if isinstance(c, str) else " ".join(x.get("text", "") for x in c or [] if isinstance(x, dict))


class Model(http.server.BaseHTTPRequestHandler):
    """Odpowiedź tekstem przez ok. 1,2 s; z --narzedzie najpierw krok narzędzia."""
    protocol_version = "HTTP/1.1"
    log_message = lambda *a: None

    def do_GET(self):
        self._json({"data": [{"id": "proba", "object": "model"}]})

    def _json(self, d):
        b = json.dumps(d).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)

    def do_POST(self):
        d = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        ostatnia = tekst(next((m for m in reversed(d["messages"]) if m["role"] == "user"), {}))
        narz = OPCJE.narzedzie and d["messages"][-1]["role"] == "user" and "ZLECENIE" in ostatnia and d.get("tools")
        if not d.get("stream"):
            return self._json({"id": "x", "object": "chat.completion", "model": "proba", "choices": [{"index": 0,
                "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
        self.send_response(200); self.send_header("Content-Type", "text/event-stream")
        self.send_header("Connection", "close"); self.end_headers(); self.close_connection = True

        def kawalek(delta, koniec=None):
            self.wfile.write(b"data: " + json.dumps({"id": "x", "object": "chat.completion.chunk", "model": "proba",
                "choices": [{"index": 0, "delta": delta, "finish_reason": koniec}]}).encode() + b"\n\n")
            self.wfile.flush()
        try:
            if narz:
                kawalek({"role": "assistant", "tool_calls": [{"index": 0, "id": f"c{time.time_ns()}", "type": "function",
                         "function": {"name": "terminal", "arguments": '{"command": "sleep 0.5"}'}}]})
                kawalek({}, "tool_calls")
            else:
                for i in range(12):
                    kawalek({"role": "assistant", "content": f"Słowo {i}. "}); time.sleep(0.1)
                kawalek({}, "stop")
            self.wfile.write(b"data: [DONE]\n\n")
        except OSError:
            pass


def panel(metoda, sciezka, cialo=None):
    for _ in range(60):
        try:
            z = urllib.request.Request(API + sciezka, method=metoda, headers=NAG, data=None if cialo is None else json.dumps(cialo).encode())
            with urllib.request.urlopen(z, timeout=60) as o:
                return json.loads(o.read() or b"null")
        except urllib.error.HTTPError as e:
            if e.code not in (429, 503):
                raise RuntimeError(f"{metoda} {sciezka}: {e.code} {e.read().decode()[:300]}") from None
            time.sleep(1)
    raise RuntimeError(f"{sciezka}: panel wciąż odmawia")


def cisza(wid, czas=120):
    """Czeka, aż rozmowa nie ma żadnej pracy przez 2 s (ponowna wysyłka dopisku rusza chwilę po końcu tury)."""
    spokoj, koniec = None, time.time() + czas
    while time.time() < koniec:
        if panel("GET", f"/rozmowy/{wid}")["watek"].get("przebiegi_aktywne"):
            spokoj = None
        elif spokoj is None:
            spokoj = time.time()
        elif time.time() - spokoj > 2:
            return
        time.sleep(0.2)
    raise RuntimeError(f"rozmowa {wid} nie skończyła pracy w {czas} s")


def moment(i):
    r = panel("POST", "/rozmowy", {"tytul": f"Proba {i}", "koordynator": "jarvo",
                                   "wiadomosc": {"tekst": f"ZLECENIE {i}", "klucz": f"zlecenie-{i:04d}"}})
    wid, od = r["watek"]["id"], time.time()
    znaki = [f"DOPISEK-{i}-{n}" for n in range(OPCJE.dopiskow)]
    for n, z in enumerate(znaki):
        time.sleep(max(0.0, od + (i * OPCJE.krok_ms + n * OPCJE.odstep_ms) / 1000 - time.time()))
        panel("POST", f"/rozmowy/{wid}/wiadomosci", {"tekst": z, "klucz": f"dopisek-{i:04d}-{n}", "tryb_kolejki": "dopisz"})
    cisza(wid)
    panel("POST", f"/rozmowy/{wid}/wiadomosci", {"tekst": "SPOKOJNA", "klucz": f"spokojna-{i:04d}"})
    cisza(wid)
    os_ = panel("GET", f"/rozmowy/{wid}/os?limit=60")["pozycje"]
    widac = {z: sum(z in json.dumps(p) for p in os_) for z in znaki}
    return i, widac, "[Panel:" in json.dumps(os_)


def policz(dane):
    """Znaczniki w wierszach `user` z zapisu Hermesa, osobno steer w turze i osobna wiadomość."""
    ile = collections.defaultdict(list)
    with sqlite3.connect(f"file:{dane}/profiles/jarvo/state.db?mode=ro", uri=True) as c:
        for tresc, rodzaj in c.execute("SELECT content, display_kind FROM messages WHERE role = 'user' ORDER BY id"):
            # linia panelu w dopisku cytuje wcześniejsze zlecenie, więc liczą się tylko słowa właściciela
            for z in ZNACZNIK.findall(re.sub(r"\[Panel:[^\n]*", "", tresc or "")):
                ile[z].append(rodzaj or "wiadomość")
    return ile


def przygotuj(k):
    dane = k / "dane"
    prof = dane / "profiles/jarvo"
    prof.mkdir(parents=True)
    (dane / "jarvo/state").mkdir(parents=True)
    dostawca = {"proba": {"name": "proba", "api": f"http://127.0.0.1:{MODEL}/v1", "base_url": f"http://127.0.0.1:{MODEL}/v1",
                          "api_key": "x", "transport": "chat_completions", "models": {"proba": {"context_length": 200000}}}}
    konfig = {"_config_version": 60, "model": {"provider": "proba", "default": "proba", "context_length": 200000}, "providers": dostawca,
              "gateway": {"multiplex_profiles": True, "profile_routes": []}, "platforms": {"telegram": {"enabled": False}},
              "plugins": {"enabled": ["jarvo-sesje"], "stream_reasoning_deltas": True, "load_timeout_seconds": 240}, "approvals": {"mode": "off"},
              "memory": {"memory_enabled": False, "user_profile_enabled": False}, "kanban": {"dispatch_in_gateway": False},
              "platform_toolsets": {"api_server": ["terminal"], "cli": ["terminal"]}}
    for kat in (dane, prof):
        (kat / "config.yaml").write_text(json.dumps(konfig))
        (kat / ".env").write_text(f"API_SERVER_KEY={KLUCZ}\nAPI_SERVER_ENABLED=true\nAPI_SERVER_PORT={BRAMA}\n")
        shutil.copytree(REPO / "sesje/plugin", kat / "plugins/jarvo-sesje")
    flota = dane / "plugins/jarvo-hq/dashboard"
    flota.mkdir(parents=True)
    (flota / "fleet.json").write_text(json.dumps({"agents": [{"name": "jarvo", "display": "Jarvo", "aliases": []}]}))
    pakiet = k / "repo/jarvo"
    shutil.copytree(REPO / "jarvo", pakiet)
    shutil.copy(OPCJE.rdzen, pakiet / "jarvo_rdzen.abi3.so")
    return dane


def w_srodku():
    k = pathlib.Path(os.environ["DOPISEK_KATALOG"])
    dane = przygotuj(k)
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", MODEL), Model)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    env = {"HOME": str(k), "PATH": os.environ["PATH"], "HERMES_HOME": str(dane), "JARVO_REPO": str(k / "repo"), "LANG": "C.UTF-8",
           "PYTHONDONTWRITEBYTECODE": "1", "HERMES_GATEWAY_DETACHED": "1", "HERMES_SUPERVISED_CHILD": "1", "JARVO_DATA_DIR": str(dane / "jarvo"),
           "JARVO_PANEL_KEY": KLUCZ, "JARVO_PANEL_PORT": str(PANEL), "JARVO_HERMES_PORT": str(MODEL), "JARVO_PANEL_BEZ_STDIN": "1",
           "JARVO_PANEL_OBSERWATOR": "1", "JARVO_ROOT": str(k / "root")}
    uslugi = [subprocess.Popen(c, env=env, cwd=dane, stdout=open(k / f"{n}.log", "w"), stderr=subprocess.STDOUT, start_new_session=True)
              for n, c in (("brama", [f"{OPCJE.hermes}/venv/bin/python", "-P", "-m", "hermes_cli.main", "gateway", "run", "--external-supervisor"]),
                           ("panel", [OPCJE.panel]))]
    try:
        for adres, nag in ((f"http://127.0.0.1:{BRAMA}/health", {}), (f"{API}/rozmowy", NAG)):
            for _ in range(600):
                try:
                    urllib.request.urlopen(urllib.request.Request(adres, headers=nag), timeout=3).read()
                    break
                except (OSError, urllib.error.URLError):
                    time.sleep(0.5)
            else:
                raise RuntimeError(f"{adres} nie odpowiada")
        moment(0)                            # rozgrzewka: pierwsza tura ładuje biblioteki
        od = time.time()
        with concurrent.futures.ThreadPoolExecutor(OPCJE.naraz) as p:
            wyniki = list(p.map(moment, range(1, OPCJE.momentow + 1)))
        ile = policz(dane)
        zle = 0
        for i, widac, slad in wyniki:
            for z, w in widac.items():
                stan = {0: "ZGUBIONY", 1: "raz"}.get(len(ile[z]), "PODWÓJNY")
                if w != 1 or slad:
                    stan += f" W ROZMOWIE {w}{', ŚLAD PANELU' if slad else ''}"
                zle += stan != "raz"
                print(f"{i * OPCJE.krok_ms / 1000:5.1f} s  {z:15} {stan:9} {', '.join(ile[z])}")
        razem = collections.Counter(min(len(ile[z]), 2) for _, widac, _ in wyniki for z in widac)
        print(f"momentów {OPCJE.momentow}, raz {razem[1]}, podwójnych {razem[2]}, zgubionych {razem[0]}, {time.time() - od:.0f} s")
        return 1 if zle else 0
    finally:
        for u in uslugi:
            os.killpg(u.pid, signal.SIGTERM)
        for u in uslugi:
            try:
                u.wait(20)
            except subprocess.TimeoutExpired:
                os.killpg(u.pid, signal.SIGKILL)
        if OPCJE.dzienniki:
            for plik in [*k.glob("*.log"), *(dane / "logs").glob("*.log"), dane / "profiles/jarvo/state.db"]:
                if plik.is_file():
                    shutil.copy(plik, OPCJE.dzienniki)


def main():
    global OPCJE
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--hermes", required=True, help="środowisko Hermesa (katalog z venv/ i workspace/)")
    p.add_argument("--panel", required=True)
    p.add_argument("--rdzen", required=True)
    p.add_argument("--momentow", type=int, default=64)
    p.add_argument("--krok-ms", type=int, default=100)
    p.add_argument("--naraz", type=int, default=4)
    p.add_argument("--narzedzie", action="store_true", help="tura z krokiem narzędzia przed odpowiedzią")
    p.add_argument("--dopiskow", type=int, default=1, help="ile dopisków w jednej rozmowie")
    p.add_argument("--odstep-ms", type=int, default=300, help="odstęp między nimi; 1300 trafia w ostatnie zdanie każdej kolejnej tury")
    p.add_argument("--dzienniki", help="katalog na dzienniki bramy i panelu")
    OPCJE = p.parse_args()
    if os.environ.get("DOPISEK_KATALOG"):
        return w_srodku()
    dom = pathlib.Path.home()
    ukryte = [d for d in (dom / ".local/share/jarvo/dane", dom / ".ssh", dom / ".secrets", dom / ".config", dom / ".hermes") if d.is_dir()]
    with tempfile.TemporaryDirectory(prefix="dopisek-", dir=dom / ".cache") as k:
        cmd = ["bwrap", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--unshare-net", "--unshare-pid",
               "--die-with-parent", *(x for d in ukryte for x in ("--tmpfs", str(d))), "--bind", k, k]
        if OPCJE.dzienniki:
            cmd += ["--bind", OPCJE.dzienniki, OPCJE.dzienniki]
        return subprocess.run([*cmd, sys.executable, str(pathlib.Path(__file__).resolve()), *sys.argv[1:]],
                              env={**os.environ, "DOPISEK_KATALOG": k}).returncode


if __name__ == "__main__":
    sys.exit(main())

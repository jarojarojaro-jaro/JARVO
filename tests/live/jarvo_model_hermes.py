#!/usr/bin/env python3
"""jarvo-model na prawdziwym Hermesie: dwa profile z osobnymi udawanymi dostawcami, puste dane, bez poświadczeń.
Na maszynie próbnej:

    python tests/live/jarvo_model_hermes.py --hermes <katalog Hermesa> --python <python Hermesa>

Kod 0 tylko, gdy pytanie idzie do dostawcy swojego profilu i nie zostaje po nim ani sesja, ani jego treść w żadnym
pliku danych, `--zapisz` dodaje dokładnie jedną sesję, chwilowy błąd dostawcy nie gubi odpowiedzi, a odmowa daje powód,
nie podstawia odpowiedzi innego modelu i nie zmienia ustawień profilu.
"""
from __future__ import annotations

import argparse
import http.server
import json
import os
import shlex
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))
from jarvo import przyrost  # noqa: E402


class Dostawca(http.server.ThreadingHTTPServer):
    """Zgodny z OpenAI: odpowiada `<nazwa>: <ostatnia wiadomość>`; `bledy` = kody następnych odpowiedzi."""
    daemon_threads = True

    def __init__(self, nazwa: str):
        super().__init__(("127.0.0.1", 0), Obsluga)
        self.nazwa, self.pytania, self.bledy = nazwa, [], []
        self.adres = f"http://127.0.0.1:{self.server_address[1]}/v1"
        threading.Thread(target=self.serve_forever, daemon=True).start()


class Obsluga(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_a):
        pass

    def _wyslij(self, kod: int, typ: str, tresc: bytes):
        self.send_response(kod)
        self.send_header("Content-Type", typ)
        self.send_header("Content-Length", str(len(tresc)))
        self.end_headers()
        self.wfile.write(tresc)

    def do_GET(self):
        self._wyslij(200, "application/json", json.dumps(
            {"data": [{"id": f"model-{self.server.nazwa}", "object": "model"}]}).encode())

    def do_POST(self):
        d = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        c = next(m["content"] for m in reversed(d["messages"]) if m["role"] == "user")
        c = c if isinstance(c, str) else "".join(x.get("text", "") for x in c)
        self.server.pytania.append(c)
        if self.server.bledy:
            kod = self.server.bledy.pop(0)
            return self._wyslij(kod, "application/json", json.dumps({"error": {"message": f"próbny błąd {kod}"}}).encode())
        odp, wspolne = f"{self.server.nazwa}: {c}", {"id": "x", "model": d["model"]}
        if not d.get("stream"):
            return self._wyslij(200, "application/json", json.dumps({**wspolne, "object": "chat.completion", "choices": [
                {"index": 0, "message": {"role": "assistant", "content": odp}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}}).encode())
        kawalki = [{**wspolne, "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": x, "finish_reason": k}]}
                   for x, k in (({"role": "assistant", "content": odp}, None), ({}, "stop"))]
        self._wyslij(200, "text/event-stream", b"".join(b"data: " + json.dumps(k).encode() + b"\n\n" for k in kawalki)
                     + b"data: [DONE]\n\n")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--hermes", required=True)
    ap.add_argument("--python", required=True)
    o = ap.parse_args()
    with tempfile.TemporaryDirectory(prefix="jarvo-model-", ignore_cleanup_errors=True) as k:
        proby(Path(k), o)
    print("OK")
    return 0


def proby(kat: Path, o) -> None:
    root, dane = kat / "root", kat / "root" / "dane"
    (dane / "jarvo").mkdir(parents=True)
    bin_ = kat / "hermes" / "venv" / "bin"
    bin_.mkdir(parents=True)
    for nazwa, reszta in (("python", ""), ("hermes", " -P -m hermes_cli.main")):
        p = bin_ / nazwa
        p.write_text(f"#!/bin/sh\nexport PYTHONPATH={shlex.quote(o.hermes)}\nexec {shlex.quote(o.python)}{reszta} \"$@\"\n")
        p.chmod(0o755)
    (root / "program").mkdir()
    (root / "program" / "current.json").write_text(json.dumps({"hermes": str(kat / "hermes")}))
    a, b = Dostawca("a"), Dostawca("b")

    def dostawcy(*lista):
        return {f"dost-{s.nazwa}": {"name": f"dost-{s.nazwa}", "api": s.adres, "base_url": s.adres, "api_key": "x",
                                    "transport": "chat_completions",
                                    "models": {f"model-{s.nazwa}": {"context_length": 200000}}} for s in lista}
    for profil, s, konta in (("pa", a, (a, b)), ("pb", b, (b,))):
        d = dane / "profiles" / profil
        d.mkdir(parents=True)
        (d / "config.yaml").write_text(json.dumps({
            "_config_version": 60, "model": {"provider": f"dost-{s.nazwa}", "default": f"model-{s.nazwa}"},
            "providers": dostawcy(*konta), "memory": {"memory_enabled": False, "user_profile_enabled": False},
            "fallback_providers": [{"provider": "dost-b", "model": "model-b"}]}))
        (d / ".env").write_text("")

    def pytaj(profil, *argv):
        env = {"PATH": os.environ["PATH"], "HOME": str(kat), "LANG": "C.UTF-8", "JARVO_ROOT": str(root),
               "HERMES_HOME": str(dane / "profiles" / profil), "PYTHONDONTWRITEBYTECODE": "1"}
        r = subprocess.run([sys.executable, str(REPO / "infra/bin/jarvo-model"), *argv], env=env, cwd=kat,
                           capture_output=True, text=True, encoding="utf-8", timeout=240)
        print(f"{profil} {argv}: kod {r.returncode}, {r.stdout.strip()[:120]!r} {r.stderr.strip()[-300:]!r}", flush=True)
        return r

    def slad(znak):
        return [str(p.relative_to(dane)) for p in dane.rglob("*") if p.is_file() and znak.encode() in p.read_bytes()]

    r = pytaj("pa", "--lista")
    assert r.returncode == 0 and "model-a" in r.stdout and "model-b" in r.stdout
    przed = przyrost.migawka(dane)
    for profil, s in (("pa", a), ("pb", b)):
        r = pytaj(profil, "-m", f"model-{s.nazwa}", f"Zagadka-{profil} „ąę”\n> cytat")
        assert (r.returncode, r.stdout) == (0, f"{s.nazwa}: Zagadka-{profil} „ąę”\n> cytat\n")
        assert s.pytania[-1] == f"Zagadka-{profil} „ąę”\n> cytat" and slad(f"Zagadka-{profil}") == []
    konfig = (dane / "profiles/pa/config.yaml").read_bytes()
    a.bledy = [503]
    r = pytaj("pa", "-m", "model-a", "Zagadka-chwilowa")
    assert (r.returncode, r.stdout) == (0, "a: Zagadka-chwilowa\n") and slad("Zagadka-chwilowa") == []
    a.bledy = [400] * 50
    r = pytaj("pa", "-m", "model-a", "Zagadka-odmowa")
    assert r.returncode == 1 and r.stdout == "" and r.stderr.strip() and "b: Zagadka" not in r.stderr
    a.bledy = []
    assert (dane / "profiles/pa/config.yaml").read_bytes() == konfig and slad("Zagadka-odmowa") == []
    assert przyrost.przybylo(przyrost.roznice(przed, przyrost.migawka(dane))) == 0
    r = pytaj("pa", "-m", "model-a", "Zagadka-po-odmowie")
    assert (r.returncode, r.stdout) == (0, "a: Zagadka-po-odmowie\n")
    r = pytaj("pa", "--zapisz", "-m", "model-a", "Zagadka-zapisana")
    assert r.returncode == 0 and r.stdout.startswith("a: ") and "Zagadka-zapisana" in r.stdout
    nowe = przyrost.roznice(przed, przyrost.migawka(dane))
    assert len(nowe["sesje Hermesa"]["nowe"]) == 1 and slad("Zagadka-zapisana"), nowe["sesje Hermesa"]


if __name__ == "__main__":
    sys.exit(main())

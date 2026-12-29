"""Atrapa bramy (tests/atrapa_bramy.py) jako osobny proces z prawdziwym portem, dla prób zabicia bramy w trakcie tury.

    python3 tests/brama_proces.py <dom Hermesa>

Port i klucze czyta z `.env` domu i profili, jak Hermes. Trzyma się Hermesa 1.0.8 w tym, co zostaje po SIGKILL:
dzierżawa tury z numerem martwego procesu, zapisane przyjęcia (`przyjecia.jsonl` w roli jego bazy), a bufor dopisków
ginie razem z procesem. Nowy proces oznacza przerwaną turę `unknown` i wstrzymuje za nią rozmowę aż do
`POST /v1/runs/{id}/resolve-unknown` z numerem przyjęcia i pokoleniem. Dopisek ze znacznikiem `[bufor]` zostaje
w buforze: brama go przyjęła, ale tura już po niego nie sięgnęła.
"""
from __future__ import annotations

import asyncio
import json
import os
import re
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import httpx

sys.path.insert(0, str(Path(__file__).resolve().parent))
from atrapa_bramy import KONCOWE, AtrapaBramy, Przebieg, _blad  # noqa: E402

POKOLENIE = 7


def env(plik: Path) -> dict[str, str]:
    return dict(linia.split("=", 1) for linia in plik.read_text(encoding="utf-8").splitlines() if "=" in linia)


class BramaProcesu(AtrapaBramy):
    def __init__(self, home: Path):
        profile = {p.parent.name: env(p)["API_SERVER_KEY"] for p in home.glob("profiles/*/.env")}
        super().__init__(home, {**profile, "default": env(home / ".env").get("API_SERVER_KEY", "")})
        self.przyjecia = home / "przyjecia.jsonl"
        if self.przyjecia.exists():
            for w in map(json.loads, self.przyjecia.read_text(encoding="utf-8").splitlines()):
                if w["co"] == "start":
                    p = self.przebiegi[w["run_id"]] = Przebieg(w["run_id"], w["agent"], w["cialo"]["session_id"],
                                                                w["cialo"]["input"], w["cialo"])
                    p.status, p.koniec = "unknown", {"admission_id": "adm_" + p.id, "execution_generation": POKOLENIE}
                    self.idem[w["agent"], w["klucz"]] = (w["sha"], p.id)
                else:
                    p = self.przebiegi[w["run_id"]]
                    p.status, p.koniec = w["status"], w["koniec"]

    def _zapisz_przyjecie(self, **w) -> None:
        with self.przyjecia.open("a", encoding="utf-8") as f:
            f.write(json.dumps(w, ensure_ascii=False) + "\n")

    def dzierzawa(self, agent, sid, *, sekund=300.0, platforma="api_server"):
        ns = os.readlink("/proc/self/ns/pid").strip("pid:[]")
        self._zapisz(agent, "INSERT OR REPLACE INTO session_turn_leases (conversation_id, holder, acquired_at, expires_at) "
                            "VALUES (?, ?, ?, ?)", (sid, f"pid={os.getpid()}:pidns={ns}:turn=x:platform={platforma}",
                                                    time.time(), time.time() + sekund))

    def _start(self, agent, dane, surowe, klucz):
        byl = (agent, klucz) in self.idem
        wynik = super()._start(agent, dane, surowe, klucz)
        if not byl and wynik[0] == 202:
            self._zapisz_przyjecie(co="start", run_id=wynik[1]["run_id"], agent=agent, klucz=klucz,
                                   sha=self.idem[agent, klucz][0], cialo=dane)
        return wynik

    def _koniec(self, p, status, **pola):
        super()._koniec(p, status, **pola)
        p.koniec["pending_steer"] = None                  # reszta zostaje w buforze, nie na pokwitowaniu
        self._zapisz_przyjecie(co="koniec", run_id=p.id, status=status, koniec=p.koniec)

    async def _tura(self, p):
        if any(q.sid == p.sid and q.status == "unknown" for q in self.przebiegi.values()):
            p.kolejka.put_nowait({"event": "run.failed", "error": "unknown_execution"})
            await p.zwolnij.wait()
            if p.status in KONCOWE:
                return
        await super()._tura(p)

    async def _zadanie(self, metoda, sciezka, agent, dane, surowe, naglowki):
        if sciezka == "/jarvo/dopisek/odbierz":
            for p in self.przebiegi.values():
                if any(dane["znak"] in t for t in p.dopisane):
                    return 200, {"los": "weszla"}, {}
                if any(dane["znak"] in t for t in p.oczekujace):
                    p.oczekujace = [t for t in p.oczekujace if dane["znak"] not in t]
                    return 200, {"los": "wycofany"}, {}
            return 200, {"los": "brak"}, {}
        m = re.match(r"^/v1/runs/([^/]+)/(steer|resolve-unknown|stop)$", sciezka)
        p = self.przebiegi.get(m[1]) if m else None
        if p and m[2] == "steer" and "[bufor]" in str(dane.get("input")) and p.status == "running":
            p.oczekujace.append(str(dane["input"]).strip())
            return 202, {"accepted": True}, {}
        if p and m[2] == "stop" and p.status == "queued":
            p.status = "cancelled"
            return 200, {"run_id": p.id, "status": "cancelled"}, {}
        if p and m[2] == "resolve-unknown":
            if p.status != "unknown" or dane != p.koniec:
                return _blad(409, "unknown_execution")
            self._koniec(p, "cancelled")
            for q in self.przebiegi.values():
                if q.sid == p.sid and q.status == "queued":
                    q.zwolnij.set()
            return 200, {"status": "cancelled"}, {}
        return await super()._zadanie(metoda, sciezka, agent, dane, surowe, naglowki)


def obsluga(brama: BramaProcesu):
    def na_petli(coro):
        return asyncio.run_coroutine_threadsafe(coro, brama.loop).result()

    class Obsluga(BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def zadanie(self):
            cialo = self.rfile.read(int(self.headers.get("Content-Length") or 0))
            odp = httpx.Response(200, json={"status": "ok"}) if self.path == "/health" else na_petli(
                brama.obsluz(httpx.Request(self.command, "http://brama" + self.path, content=cialo,
                                           headers=list(self.headers.items()))))
            self.send_response(odp.status_code)
            for k, v in odp.headers.items():
                self.send_header(k, v)
            self.end_headers()
            kawalki = odp.stream.__aiter__()
            try:
                while True:
                    self.wfile.write(na_petli(kawalki.__anext__()))
                    self.wfile.flush()
            except (StopAsyncIteration, OSError):
                pass

        do_GET = do_POST = do_PATCH = zadanie

    return Obsluga


def main() -> None:
    home = Path(sys.argv[1])
    brama = BramaProcesu(home)
    pid = home / "gateway.pid"
    pid.unlink(missing_ok=True)
    pid.write_text(json.dumps({"pid": os.getpid()}), encoding="utf-8")
    ThreadingHTTPServer(("127.0.0.1", int(env(home / ".env")["API_SERVER_PORT"])), obsluga(brama)).serve_forever()


if __name__ == "__main__":
    main()

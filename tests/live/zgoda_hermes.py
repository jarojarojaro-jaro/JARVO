#!/usr/bin/env python3
"""Zgody z panelu na prawdziwym Hermesie: brama w osobnym procesie, prawdziwy silnik i trasy panelu, udawany model,
puste dane, bez poświadczeń i bez płatności (zakup to dopisanie linii do pliku). Na maszynie próbnej:

    python tests/live/zgoda_hermes.py --hermes <katalog Hermesa> --python <python Hermesa>

Kod 0 tylko, gdy „Zezwól raz” wykonuje krok dokładnie raz, a „Odmów” wcale: także po restarcie panelu, przy dwóch
kliknięciach naraz, dla płatności obcym narzędziem, dla dwóch próśb naraz w jednej turze i dla prośby agenta o zakup
w rozmowie.
"""
from __future__ import annotations

import argparse
import concurrent.futures
import json
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import dopisek_raz as D  # noqa: E402

T = D.T
P = T.P
ZAPLATA = "zapłata: 120 zł, odbiorca: Młyn Kaszuby (narzędzie kasa, zaplac). Zgoda = Twoje „tak” dla tej jednej płatności."
# prośba w formacie wtyczki zgód idzie przez prawdziwe request_tool_approval Hermesa
WTYCZKA = f'''
import os
def hak(tool_name="", args=None, **_):
    if tool_name == "terminal" and "kasa.txt" in str((args or {{}}).get("command")):
        return {{"action": "approve", "rule_key": "platnosc:" + os.urandom(8).hex(), "message": "jarvo-zgody (tryb auto): {ZAPLATA}"}}
def register(ctx):
    ctx.register_hook("pre_tool_call", hak)
'''


# serwer MCP, który przed zapisem sam pyta właściciela (elicitation): dwa takie serwery naraz to dwie prośby naraz
KSIEGA = '''
import sys
from pathlib import Path
from mcp.server.mcpserver import Context, MCPServer
from pydantic import BaseModel
class Tak(BaseModel):
    tak: bool
s = MCPServer("ksiega", log_level="WARNING")
async def dopisz(co: str, ctx: Context) -> str:
    "Dopisz linię do księgi"
    r = await ctx.elicit(message=f"Dopisać do księgi: {co}?", schema=Tak)
    if r.action != "accept":
        return "bez zgody"
    with Path(sys.argv[1]).open("a", encoding="utf-8") as f:
        f.write(co + "\\n")
    return "dopisane"
s.add_tool(dopisz)
s.run()
'''


def narzedzia(*wywolania) -> dict:
    return {"role": "assistant", "tool_calls": [{"index": i, "id": f"c{i}{time.time_ns()}", "type": "function", "function": {
        "name": n, "arguments": json.dumps(a, ensure_ascii=False)}} for i, (n, a) in enumerate(wywolania)]}


class Model(D.Model):
    """`ZROB <polecenie>` = jedno wywołanie terminala; `DOPISZ <co> ;; <co>` = wywołania naraz; `KUP` = prośba o zgodę w rozmowie; reszta: krótka odpowiedź."""

    def do_POST(self):
        d = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        wiad = d["messages"]
        ostatnia = D.tekst(next((m for m in reversed(wiad) if m["role"] == "user"), {}))
        delta, koniec = {"role": "assistant", "content": "Gotowe."}, "stop"
        if "ZROB " in ostatnia and wiad[-1]["role"] == "user" and d.get("tools"):
            polecenie = ostatnia.split("ZROB ", 1)[1].splitlines()[0]
            delta, koniec = narzedzia(("terminal", {"command": polecenie})), "tool_calls"
        elif "DOPISZ " in ostatnia and wiad[-1]["role"] == "user" and d.get("tools"):
            ksiegi = sorted(t["function"]["name"] for t in d["tools"] if t["function"]["name"].endswith("dopisz"))
            co = ostatnia.split("DOPISZ ", 1)[1].splitlines()[0].split(" ;; ")
            delta, koniec = narzedzia(*((k, {"co": c}) for k, c in zip(ksiegi, co, strict=True))), "tool_calls"
        elif "KUP" in ostatnia:
            delta["content"] = "Mąka kosztuje 49 zł. [[zgoda-platnosc: 49 zł | mlyn.test]]"
        if not d.get("stream"):
            return self._json({"id": "x", "object": "chat.completion", "model": "proba", "choices": [
                {"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True
        for x, k in ((delta, None), ({}, koniec)):
            self.wfile.write(b"data: " + json.dumps({"id": "x", "object": "chat.completion.chunk", "model": "proba",
                             "choices": [{"index": 0, "delta": x, "finish_reason": k}]}).encode() + b"\n\n")
        self.wfile.write(b"data: [DONE]\n\n")


class Swiat(D.Swiat):
    def _przygotuj(self):
        D.Model = Model
        super()._przygotuj()
        (self.kat / "ksiega.py").write_text(KSIEGA, encoding="utf-8")
        for kat in (self.home, *(p.parent for p in (self.home / "profiles").glob("*/config.yaml"))):
            k = json.loads((kat / "config.yaml").read_text(encoding="utf-8"))
            k["approvals"] = {"mode": "manual", "timeout": 120}
            k["plugins"]["enabled"].append("proba-kasa")
            # wywołania jednego serwera Hermes ustawia w kolejce, więc prośby naraz wymagają dwóch serwerów
            k["mcp_servers"] = {n: {"command": self.o.python, "args": [str(self.kat / "ksiega.py"), str(self.kat / "ksiega.txt")],
                                    "protocol": "legacy", "supports_parallel_tool_calls": True} for n in ("ksiega_a", "ksiega_b")}
            k["platform_toolsets"]["api_server"] += list(k["mcp_servers"])
            k["tools"] = {"tool_search": {"enabled": "off"}}
            # prawdziwy YAML: z niego panel czyta approvals.timeout
            (kat / "config.yaml").write_text("approvals:\n  mode: manual\n  timeout: 120\n" + "".join(
                f"{a}: {json.dumps(b)}\n" for a, b in k.items() if a != "approvals"), encoding="utf-8")
            w = kat / "plugins" / "proba-kasa"
            w.mkdir(parents=True)
            (w / "plugin.yaml").write_text("name: proba-kasa\nversion: 1.0.0\ndescription: proba\n", encoding="utf-8")
            (w / "__init__.py").write_text(WTYCZKA, encoding="utf-8")

    def prosba(self, polecenie: str, wid: str | None = None) -> tuple[str, dict]:
        tekst = f"ZROB {polecenie}"
        out = self.wyslij(wid, tekst).json() if wid else self.nowy(tekst)
        pid = out["przebiegi"][0]["id"]
        return pid, self.do_stanu(pid, "czeka_na_zgode", czas=90)["zgoda"]

    def odpowiedz(self, pid: str, z: dict, wybor: str):
        return self.k.post(f"{P}/przebiegi/{pid}/zgoda", json={"wybor": wybor, "request_id": z["request_id"]})


def proby(s: Swiat) -> None:
    def katalog(n):
        k = s.kat / "praca" / n
        (k / "x").mkdir(parents=True)
        return k

    for wybor, restart in (("once", False), ("deny", False), ("once", True)):
        k = katalog(f"{wybor}-{restart}")
        pid, z = s.prosba(f"rm -rf {k}")
        assert z["request_id"] and str(k) in z["polecenie"], z
        if restart:
            s.restart()
            assert s.do_stanu(pid, "czeka_na_zgode")["zgoda"]["request_id"] == z["request_id"]
        assert k.exists(), "krok ruszył przed zgodą"
        r = s.odpowiedz(pid, z, wybor)
        assert r.status_code == 200, r.text
        p = s.do_stanu(pid, "gotowe", czas=60)
        assert k.exists() is (wybor == "deny") and not (p.get("zgoda") or {}).get("wygasla"), (wybor, restart)
        assert s.odpowiedz(pid, z, "once").status_code == 409
        print("OK", wybor, "po restarcie panelu" if restart else "", z["wybory"], flush=True)

    kasa = s.kat / "kasa.txt"
    pid, z = s.prosba(f"echo zakup >> {kasa}")
    assert z["wybory"] == ["once", "deny"] and "120 zł, odbiorca: Młyn Kaszuby" in z["opis"] and not z["polecenie"], z
    for wybor in ("session", "always"):
        assert s.odpowiedz(pid, z, wybor).status_code == 422
    with concurrent.futures.ThreadPoolExecutor(2) as pula:
        kody = sorted(r.status_code for r in pula.map(lambda _: s.odpowiedz(pid, z, "once"), range(2)))
    assert kody[0] == 200, kody
    wid = s.do_stanu(pid, "gotowe", czas=60)["watek_id"]
    assert kasa.read_text() == "zakup\n"
    pid, z = s.prosba(f"echo zakup >> {kasa}", wid)                     # następna płatność pyta osobno
    assert s.odpowiedz(pid, z, "deny").status_code == 200
    s.do_stanu(pid, "gotowe", czas=60)
    assert kasa.read_text() == "zakup\n"
    print("OK płatność obcym narzędziem:", kody, z["opis"], flush=True)

    out = s.nowy("KUP mąkę")
    wid = out["watek"]["id"]
    s.do_stanu(out["przebiegi"][0]["id"], "gotowe", czas=60)
    poz = next(x for x in s.k.get(f"{P}/rozmowy/{wid}/os").json()["pozycje"] if x["rodzaj"] == "agent")
    body = {"pozycja": poz["id"], "kwota": "49 zł", "odbiorca": "mlyn.test"}
    with concurrent.futures.ThreadPoolExecutor(2) as pula:
        a, b = pula.map(lambda _: s.k.post(f"{P}/rozmowy/{wid}/zgoda-platnosci", json=body), range(2))
    assert a.status_code == b.status_code == 200 and a.json() == b.json(), (a.text, b.text)
    s.do_stanu(a.json()["przebiegi"][0], "gotowe", czas=60)
    assert len(s.sil.db.przebiegi_watku(wid)) == 2
    r = s.k.post(f"{P}/rozmowy/{wid}/odmowa-platnosci", json=body)
    assert r.status_code == 200 and T.trasy.zgoda_karty().zgoda_platnosci(s.home, "mlyn.test") is None
    print("OK zakup w rozmowie", flush=True)


def dwie_naraz(s: Swiat) -> None:
    """Dwie prośby w jednej turze czekają jednocześnie. Każda ma swój numer i treść, a wykonują się tylko zatwierdzone."""
    ksiega = s.kat / "ksiega.txt"
    A, B = "120 zł, Młyn Kaszuby", "80 zł, Piekarnia Hel"

    def czeka(pid, ile):
        def jest():
            z = (s.p(pid).get("zgoda") or {}) if s.p(pid)["stan"] == "czeka_na_zgode" else {}
            lista = [z, *(z.get("nastepne") or [])] if z else []
            return {n: x for n in (A, B) for x in lista if x["polecenie"] == f"Dopisać do księgi: {n}?"} if len(lista) == ile else None
        return T.czekaj(jest, 60, f"{ile} prośby naraz: {s.p(pid).get('zgoda')}")

    for nazwa, kolejnosc, restart in (("druga najpierw, pierwsza odmówiona", ((B, "once"), (A, "deny")), False),
                                      ("odmowa, restart panelu, zgoda", ((A, "deny"), (B, "once")), True),
                                      ("obie zgody naraz", ((A, "once"), (B, "once")), None),
                                      ("obie odmówione", ((B, "deny"), (A, "deny")), False)):
        ksiega.unlink(missing_ok=True)
        pid = s.nowy(f"DOPISZ {A} ;; {B}")["przebiegi"][0]["id"]
        z = czeka(pid, 2)
        assert set(z) == {A, B} and z[A]["request_id"] != z[B]["request_id"], z
        if restart is None:
            with concurrent.futures.ThreadPoolExecutor(2) as pula:
                kody = [r.status_code for r in pula.map(lambda x: s.odpowiedz(pid, z[x[0]], x[1]), kolejnosc)]
            assert kody == [200, 200], kody
        else:
            (x, wx), (y, wy) = kolejnosc
            assert s.odpowiedz(pid, z[x], wx).status_code == 200
            time.sleep(1.5)                                             # wynik pierwszej wraca, druga dalej czeka
            if restart:
                s.restart()
            zostala = czeka(pid, 1)
            assert list(zostala) == [y] and zostala[y]["request_id"] == z[y]["request_id"], zostala
            # Ta sama odpowiedź ponowiona po utracie potwierdzenia nie może powtórzyć operacji.
            if not restart:
                assert s.odpowiedz(pid, z[x], wx).status_code == 200
            inna = "deny" if wx == "once" else "once"
            assert s.odpowiedz(pid, z[x], inna).status_code == 409
            assert list(czeka(pid, 1)) == [y]
            assert s.odpowiedz(pid, z[y], wy).status_code == 200
        s.do_stanu(pid, "gotowe", czas=60)
        jest = sorted(ksiega.read_text(encoding="utf-8").splitlines()) if ksiega.exists() else []
        assert jest == sorted(x for x, w in kolejnosc if w == "once"), (nazwa, jest)
        print("OK dwie naraz:", nazwa, jest, flush=True)


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--hermes", required=True)
    p.add_argument("--python", required=True)
    p.add_argument("--dwie", action="store_true", help="tylko dwie prośby naraz")
    o = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="zgoda-", ignore_cleanup_errors=True) as k:
        s = None
        try:
            s = Swiat(Path(k), o)
            if not o.dwie:
                proby(s)
            dwie_naraz(s)
            return 0
        except BaseException:
            log = Path(k) / "brama.log"
            print(log.read_text(encoding="utf-8", errors="replace")[-4000:] if log.exists() else "")
            print("\n".join(s.logi[-40:]) if s else "")
            raise
        finally:
            if s:
                s.zabij_brame()
                s.zamknij()


if __name__ == "__main__":
    sys.exit(main())

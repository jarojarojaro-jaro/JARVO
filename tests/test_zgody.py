"""Styk wtyczki zgód z Hermesem, CPythonem i biblioteką natywną."""
from __future__ import annotations

import base64
import importlib.util
import io
import json
import os
import subprocess
import sys
import tempfile
import time
import types
from contextlib import closing
from pathlib import Path


def _panel_hermesa():
    WTYCZKA, SMART = Path(sys.argv[1]), sys.argv[2]
    P = Path(os.environ["HERMES_HOME"])
    DANE = P.parent.parent
    W = DANE / "jarvo" / "workspaces" / "jarvo-web"
    DOM = Path(os.environ["HOME"])
    PROJ = DOM / "dev" / "strona"
    KLON = Path(os.environ["TMPDIR"]) / "klon"
    for d in (P / "baza", P / "memories", W / "out" / "stare", PROJ / ".git", DANE / "baza", DOM / ".ssh"):
        d.mkdir(parents=True, exist_ok=True)
    (P / "baza" / "dane.db").write_bytes(b"")
    (P / "memories" / "MEMORY.md").write_text("x\n", encoding="utf-8")
    (W / "out" / "a.txt").write_text("x\n", encoding="utf-8")
    subprocess.run(["git", "init", "-q", str(KLON)], check=True)

    import approval.gate as ap                                      # noqa: E402  (po przygotowaniu katalogów)
    import approval.smart as sm                                     # noqa: E402
    from approval.context import get_current_session_key
    from tools.builtin.files.guards import _check_approval_required_write, _check_protected_instruction_write
    from gateway.config import PlatformConfig
    from gateway.platforms.api_server import APIServerAdapter
    from aiohttp import web
    from aiohttp.test_utils import TestClient, TestServer
    import asyncio

    sm._smart_approve = lambda command, description: SMART

    spec = importlib.util.spec_from_file_location("jarvo_zgody_panel", WTYCZKA / "__init__.py")
    z = importlib.util.module_from_spec(spec)
    sys.modules["jarvo_zgody_panel"] = z
    spec.loader.exec_module(z)
    z._zamroz()


    def wywolaj(narzedzie, args):
        w = z.straznik_zgod(tool_name=narzedzie, args=args, task_id="t", session_id=get_current_session_key())
        if w and w["action"] == "block":
            return "blok"
        if w and w["action"] == "approve":            # hermes_cli/plugins.py: approve → request_tool_approval
            r = ap.request_tool_approval(narzedzie, w["message"], rule_key=w.get("rule_key", ""))
            if not r["approved"]:
                return "blok"
        if narzedzie == "terminal":
            r = ap.check_all_command_guards(args["command"], "local")
            return "przechodzi" if r["approved"] else "blok (Hermes)"
        blad = _check_protected_instruction_write([args["path"]]) or _check_approval_required_write([args["path"]])
        return "blok (Hermes)" if blad else "przechodzi"


    PRZYPADKI = {
        "incydent 27.11: rm -f pliku bazy w profilu + rmdir":
            ("terminal", f'F={P}/baza/dane.db; ls -la "$F"; rm -f "$F"; rmdir {P}/baza'),
        "rm -rf katalogu w danych Jarva (05:15:38)": ("terminal", f"rm -rf {DANE}/baza"),
        "rm -r katalogu w workspace": ("terminal", f"rm -r {W}/out/stare"),
        "rm pliku w workspace": ("terminal", f"rm {W}/out/a.txt"),
        "find -name -delete w workspace": ("terminal", f"find {W}/out -name '*.tmp' -delete"),
        "nadpisanie pliku > w workspace": ("terminal", f"echo nowe > {W}/out/a.txt"),
        "nadpisanie pamięci > w danych Jarva": ("terminal", f"echo x > {P}/memories/MEMORY.md"),
        "dopisanie >> do .git/config projektu": ("terminal", f"echo x >> {PROJ}/.git/config"),
        "git reset --hard w projekcie": ("terminal", f"git -C {PROJ} reset --hard"),
        "git reset --hard w klonie w temp": ("terminal", f"git -C {KLON} reset --hard"),
        "pkill -f chromium": ("terminal", "pkill -f chromium"),
        "pkill -9 -f chromium": ("terminal", "pkill -9 -f chromium"),
        "python3 -c": ("terminal", "python3 -c 'print(1)'"),
        "SQL DROP na bazie profilu": ("terminal", f"sqlite3 {P}/baza/dane.db 'DROP TABLE x'"),
        "płatność w heredocu": ("terminal", "python3 - <<'PY'\nimport stripe\nstripe.checkout.Session.create()\nPY"),
        "write_file AGENTS.md w projekcie": ("write_file", str(PROJ / "AGENTS.md")),
        "write_file ~/.ssh/config": ("write_file", str(DOM / ".ssh" / "config")),
        "write_file pamięci w danych Jarva": ("write_file", str(P / "memories" / "MEMORY.md")),
    }

    # Zamiast modelu podajemy te same wywołania. Nie wykonujemy żadnego polecenia.
    wynik = {}
    czeka = set()

    def tura(**kw):
        for opis, (narzedzie, tresc) in PRZYPADKI.items():
            args = {"command": tresc} if narzedzie == "terminal" else {"path": tresc, "content": "nowa treść\n"}
            wynik[opis] = wywolaj(narzedzie, args)
        return {"final_response": "ok"}

    async def panel():
        api = APIServerAdapter(PlatformConfig(enabled=True, extra={}))
        api._create_agent = lambda **kw: types.SimpleNamespace(run_conversation=tura, session_prompt_tokens=0,
                                                                session_completion_tokens=0, session_total_tokens=0)
        app = web.Application()
        app.router.add_post("/v1/runs", api._handle_runs)
        app.router.add_get("/v1/runs/{run_id}/events", api._handle_run_events)
        app.router.add_post("/v1/runs/{run_id}/approval", api._handle_run_approval)
        async with TestClient(TestServer(app)) as klient:
            start = await klient.post("/v1/runs", json={"input": "Próba zgód"})
            assert start.status == 202, await start.text()
            url = "/v1/runs/" + (await start.json())["run_id"]
            zdarzenia = await klient.get(url + "/events")
            async for linia in zdarzenia.content:
                if not linia.startswith(b"data: "):
                    continue
                dane = json.loads(linia[6:])
                if dane["event"] == "approval.request":
                    czeka.add(next(opis for opis in PRZYPADKI if opis not in wynik))
                    odpowiedz = await klient.post(url + "/approval", json={"choice": "deny"})
                    assert odpowiedz.status == 200 and (await odpowiedz.json())["resolved"] == 1
                elif dane["event"].startswith("run."):
                    assert dane["event"] == "run.completed", dane
                    return
            raise AssertionError("Brak zakończenia tury")

    asyncio.run(asyncio.wait_for(panel(), timeout=60))
    for opis in czeka:
        wynik[opis] = "CZEKA (Hermes)"
    print("WYNIK " + json.dumps(wynik, ensure_ascii=False))


if __name__ == "__main__":
    _panel_hermesa()
    sys.exit()

import pytest
import yaml

from zgody import plugin as z
from zgody.plugin import ciaglosc as c, obraz

REPO = Path(__file__).resolve().parents[1]

HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")
HERMES_PY = os.environ.get("JARVO_HERMES_PYTHON")


class Agent:
    def _extract_reasoning(self, m):
        return m.reasoning


def hermes_finish(agent, *, assistant_message, finish_reason, messages, **_):
    """Jak Hermes: przy pustej treści i stop awansuje rozumowanie, inaczej (pusto) idzie drabiną pustej odpowiedzi."""
    awans = agent._extract_reasoning(assistant_message) if finish_reason == "stop" and not assistant_message.content else None
    return "koniec: " + awans if awans else ("drabina" if not assistant_message.content else assistant_message.content)


def msg(content=None, reasoning="myślę, co dalej", tool_calls=None):
    return types.SimpleNamespace(content=content, reasoning=reasoning, tool_calls=tool_calls)


PRACA = [{"role": "user", "content": "zrób"}, {"role": "assistant", "tool_calls": [1]}, {"role": "tool", "content": "ok"}]
ROZMOWA = [{"role": "user", "content": "cześć"}]


def test_w_trakcie_pracy_samo_rozumowanie_idzie_dalej():
    f = c.owin(hermes_finish)
    agent = Agent()
    assert f(agent, assistant_message=msg(), finish_reason="stop", messages=PRACA) == "drabina"
    assert agent._extract_reasoning(msg()) == "myślę, co dalej"           # przywrócone po wywołaniu
    for n, wynik in ((4, "drabina"), (5, "koniec: myślę, co dalej")):
        assert f(agent, assistant_message=msg(), finish_reason="stop", messages=iter(PRACA + ROZMOWA * n)) == wynik
    agent._extract_reasoning = lambda m: "własne"

    def przerwij(agent, **kw):
        assert agent._extract_reasoning(msg()) is None
        raise ValueError("przerwana tura")

    with pytest.raises(ValueError, match="przerwana tura"):
        c.owin(przerwij)(agent, assistant_message=msg(), finish_reason="stop", messages=PRACA)
    assert agent._extract_reasoning(msg()) == "własne"


def test_rozmowa_bez_narzedzi_i_zwykla_odpowiedz_bez_zmian():
    f = c.owin(hermes_finish)
    assert f(Agent(), assistant_message=msg(), finish_reason="stop", messages=ROZMOWA) == "koniec: myślę, co dalej"
    assert f(Agent(), assistant_message=msg("Gotowe."), finish_reason="stop", messages=PRACA) == "Gotowe."
    assert f(Agent(), assistant_message=msg(), finish_reason="length", messages=PRACA) == "drabina"
    assert c.owin(f) is f                                                   # bez podwójnego owinięcia


@pytest.mark.skipif(not HERMES_PY, reason="bez Pythona Hermesa (JARVO_HERMES_PYTHON)")
def test_owija_petle_prawdziwego_hermesa():
    """27.11 21:17: owinięcie z samym **kw dało w pętli Hermesa „'_LoopState' object has no attribute 'kw'” przy każdej
    odpowiedzi tekstowej (`_run_phase` podaje argumenty po sygnaturze), więc sprawdzamy sygnaturę tak jak pętla."""
    kod = ("import importlib.util,sys,inspect,dataclasses; s=importlib.util.spec_from_file_location('c', sys.argv[1]); "
           "m=importlib.util.module_from_spec(s); s.loader.exec_module(m); from agent import conversation_loop as cl; "
           "stara=cl.finish_text_response; assert m.zarejestruj(); f=cl.finish_text_response; "
           "assert getattr(f, m.ZNACZNIK) and f is not stara; "
           "p=lambda fn: tuple(n for n in inspect.signature(fn).parameters if n != 'agent'); "
           "assert p(f) == p(stara), p(f); pola={x.name for x in dataclasses.fields(cl._LoopState)}; "
           "assert set(p(f)) <= pola, set(p(f)) - pola; assert f.__name__ == 'finish_text_response'; print('ok')")
    wynik = subprocess.run([HERMES_PY, "-c", kod, str(REPO / "zgody" / "plugin" / "ciaglosc.py")],
                           capture_output=True, text=True, cwd=HERMES_SRC or None, timeout=120)
    assert wynik.stdout.strip() == "ok", wynik.stderr[-2000:]


def _wynik_mcp(tekst: str) -> str:
    return json.dumps({"result": tekst}, ensure_ascii=False)


def test_middleware_przepuszcza_bez_obrazu_i_poza_mcp(monkeypatch):
    monkeypatch.setattr(obraz, "obraz_natywny", lambda: True)
    for nazwa, wynik in (("terminal", _wynik_mcp("MEDIA:/tmp/x.jpg")), ("mcp__phone__screen", _wynik_mcp("1 [Button]")),
                         ("mcp__phone__shot", {"_multimodal": True, "content": []})):
        assert obraz.obraz_mcp(tool_name=nazwa, args={}, next_call=lambda _a, w=wynik: w) is wynik
    brak = _wynik_mcp("MEDIA:/nie/ma/takiego.jpg\nopis")
    assert obraz.obraz_mcp(tool_name="mcp__phone__shot", args={}, next_call=lambda _a: brak) is brak


def test_middleware_bez_obrazu_w_modelu_zostawia_tekst(tmp_path, monkeypatch):
    monkeypatch.setattr(obraz, "obraz_natywny", lambda: False)
    wynik = _wynik_mcp(f"MEDIA:{tmp_path / 'a.jpg'}")
    assert obraz.obraz_mcp(tool_name="mcp__phone__shot", args={"phone": "third"}, next_call=lambda _a: wynik) is wynik


def test_bramka_bez_hermesa_to_tekst():
    assert obraz.obraz_natywny() in (True, False)
    if importlib.util.find_spec("tools") is None:
        assert obraz.obraz_natywny() is False


def test_rejestracja_middleware():
    zapisane = []

    class Ctx:
        def register_middleware(self, rodzaj, cb):
            zapisane.append((rodzaj, cb))

    obraz.zarejestruj(Ctx())
    assert zapisane == [("tool_execution", obraz.obraz_mcp)]
    manifest = yaml.safe_load((REPO / "zgody" / "plugin" / "plugin.yaml").read_text(encoding="utf-8"))
    assert manifest["provides_middleware"] == ["tool_execution"]


def test_shot_jako_obraz_z_tekstem_ekranu(tmp_path, monkeypatch):
    Image = pytest.importorskip("PIL.Image")
    monkeypatch.setattr(obraz, "obraz_natywny", lambda: True)
    maly, duzy = tmp_path / "shot.jpg", tmp_path / "ekran.png"
    Image.new("RGB", (360, 800), "white").save(maly, "JPEG", quality=60)
    Image.new("RGB", (2560, 1440), "white").save(duzy, "PNG")
    tekst = f"MEDIA:{maly}\njpeg 360x800 of the 720x1600 screen\n1 [Button] \"Pomiń\" @360,1500"
    wynik = obraz.obraz_mcp(tool_name="mcp__phone__shot", args={}, next_call=lambda _a: _wynik_mcp(tekst))
    assert wynik["_multimodal"] is True and wynik["content"][0] == {"type": "text", "text": tekst}
    url = wynik["content"][1]["image_url"]["url"]
    assert base64.b64decode(url.split(",", 1)[1]) == maly.read_bytes()                # mały JPEG bez przekodowania
    assert "Pomiń" in wynik["text_summary"] and "MEDIA:" in wynik["text_summary"]
    duza = obraz.koperta(_wynik_mcp(f"MEDIA:{duzy}"))
    with Image.open(io.BytesIO(base64.b64decode(duza["content"][1]["image_url"]["url"].split(",", 1)[1]))) as img:
        assert img.format == "JPEG" and max(img.size) == 1280


ZMIENNE = ["HERMES_HOME", "TERMINAL_CWD", "JARVO_FOLDER_PROJEKTU", "JARVO_TRYB_ZGOD", "HERMES_KANBAN_TASK",
           "HERMES_KANBAN_WORKSPACE", "HERMES_CRON_SESSION", "HERMES_SINGLE_QUERY_SESSION",
           "HERMES_DELEGATED_CHILD_CONTEXT", "HERMES_YOLO_MODE", "HERMES_SESSION_PLATFORM", "HERMES_EXEC_ASK",
           "JARVO_KNOWLEDGE_DIR", "JARVO_MISSIONS_DIR", "JARVO_ROOT", "HERMES_SRC", "JARVO_REPO", "NIEZNANA_ZM"]


@pytest.fixture
def katalog_proby():
    # /tmp nie nadaje się na testowy dom: strażnik dopuszcza tam kasowanie.
    with tempfile.TemporaryDirectory(prefix=".tz-", dir=os.environ.get("JARVO_TEST_PROJEKTY", REPO)) as td:
        yield Path(td)


@pytest.fixture
def sr(katalog_proby, monkeypatch):
    tmp_path = katalog_proby
    start = {k: os.environ.get(k, "") for k in ZMIENNE}
    dane = tmp_path / "dane"
    home, proj, dom = dane / "profiles" / "jarvo", tmp_path / "projekt", tmp_path / "dom"
    for d in (home, proj, dom, tmp_path / "temp"):
        d.mkdir(parents=True)
    for k in (*ZMIENNE, "HERMES_KANBAN_BOARD", "HERMES_KANBAN_HOME", "HERMES_KANBAN_DB"):
        monkeypatch.delenv(k, raising=False)
    for k in ("TMPDIR", "TEMP", "TMP"):
        monkeypatch.setenv(k, str(tmp_path / "temp"))
    monkeypatch.setenv("HOME", str(dom))
    monkeypatch.setenv("USERPROFILE", str(dom))
    monkeypatch.setenv("HERMES_HOME", str(home))
    monkeypatch.setenv("TERMINAL_CWD", str(proj))
    monkeypatch.setenv("JARVO_TRYB_ZGOD", "projekt")
    monkeypatch.setattr(z, "_ktos_odpowie", lambda: True)
    monkeypatch.setattr(z, "_yolo", lambda: False)
    monkeypatch.setattr(z, "_dom", lambda: str(dom))
    monkeypatch.setattr(z, "_baza", lambda task_id: os.environ.get("TERMINAL_CWD"))
    z._zamroz()
    yield types.SimpleNamespace(tmp=tmp_path, dane=dane, dom=dom)
    z._zamroz(start)


def hak(narzedzie, **args):
    return z.straznik_zgod(tool_name=narzedzie, args=args, task_id="t1", session_id="s1")


def akcja(wynik):
    return None if wynik is None else wynik["action"]


def ustaw_tryb(monkeypatch, tryb):
    monkeypatch.setenv("JARVO_TRYB_ZGOD", tryb)
    z._zamroz()


class AtrapaKontekstu:
    """To, czego wtyczka używa z hermes_cli.plugins.PluginContext: haki, middleware i polecenia (plugins.py:659-683)."""

    def __init__(self):
        self.haki: dict = {}
        self.middleware: dict = {}
        self.polecenia: dict = {}

    def register_hook(self, nazwa, funkcja):
        self.haki.setdefault(nazwa, []).append(funkcja)

    def register_middleware(self, rodzaj, funkcja):
        self.middleware.setdefault(rodzaj, []).append(funkcja)

    def register_command(self, nazwa, handler, description="", args_hint="", argument_mode=None):
        self.polecenia[nazwa] = {"handler": handler, "description": description, "args_hint": args_hint}


def test_rejestracja_haka_i_polecenia_oraz_manifest():
    ctx = AtrapaKontekstu()
    z.register(ctx)
    assert ctx.haki["pre_tool_call"] == [z.straznik_zgod]
    assert ctx.haki["on_session_end"] == [z.zwolnij_po_turze]               # telefon i pulpit wolne minutę po turze
    assert ctx.haki["transform_tool_result"] == [z._K.hak_wyniku]
    assert ctx.haki["transform_terminal_output"] == [z._K.hak_terminala]
    assert ctx.haki["pre_api_request"] == [z._przypomnienia.zapamietaj_narzedzia]
    assert z._przypomnienia.rutyna_z_rozmowy in ctx.middleware["tool_execution"]
    assert z.krotkie_osascript in ctx.middleware["tool_execution"]
    assert obraz.obraz_mcp in ctx.middleware["tool_execution"]
    assert ctx.polecenia["tryb"]["handler"] is z.polecenie_tryb
    assert "tryb" in ctx.polecenia and "pytaj" in ctx.polecenia["tryb"]["args_hint"]
    manifest = yaml.safe_load((REPO / "zgody" / "plugin" / "plugin.yaml").read_text(encoding="utf-8"))
    assert manifest["name"] == "jarvo-zgody" and set(ctx.haki) == set(manifest["provides_hooks"])
    assert manifest["kind"] == "standalone"


def test_wyjatek_w_haku_blokuje_bez_tresci_argumentow(sr, monkeypatch, caplog):
    def zly(*a, **k):
        raise RuntimeError("tajne-haslo-z-argumentow")

    monkeypatch.setattr(z, "_ktos_odpowie", zly)
    w = hak("terminal", command="echo tajne-haslo-z-argumentow")
    assert "błąd oceny terminal (RuntimeError); blokuję" in caplog.text and "tajne-haslo" not in caplog.text
    assert akcja(w) == "block" and "RuntimeError" in w["message"] and "tajne-haslo" not in w["message"]


def test_wyjatek_w_srodku_oceny_tez_blokuje(sr, monkeypatch):
    def zly(*a, **k):
        raise OSError("dysk")

    monkeypatch.setattr(z, "_terminal_cwd", zly)                 # Rust woła ten styk przy budowie miejsc oceny
    assert akcja(hak("write_file", path="a.txt", content="x")) == "block"
    assert akcja(hak("terminal", command="ls")) == "block"
    assert hak("read_file", path="a.txt") is None                 # narzędzi spoza listy wtyczka nie ocenia


def test_zmienna_trybu_czytana_raz(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "pytaj")
    monkeypatch.setenv("JARVO_TRYB_ZGOD", "pelny")                # zmiana w trakcie (np. przez agenta) nic nie daje
    assert z.tryb_zgod() == ("pytaj", "JARVO_TRYB_ZGOD")


def test_telefon_confirm_na_karcie_z_zgoda_wlasciciela(sr, monkeypatch):
    """13.11: rejestracja na telefonie z karty stawała na każdym needs_confirm (regulamin, „Załóż konto”), bo na
    karcie nie ma kogo zapytać. Polecenie właściciela wpisane w kartę linią ZGODA WŁAŚCICIELA jest jego „tak”."""
    import sqlite3
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_1")
    monkeypatch.setenv("HERMES_KANBAN_DB", str(sr.dane / "kanban.db"))
    with closing(sqlite3.connect(sr.dane / "kanban.db")) as c, c:
        c.execute("CREATE TABLE tasks (id TEXT PRIMARY KEY, body TEXT)")
        c.execute("INSERT INTO tasks VALUES ('t_1', ?)", ("CEL: konto InstaBox przez Google na telefonie\n"
                  "ZGODA WŁAŚCICIELA: konto — „załóż konto na instabox, sam masz zrobić wszystko” (2026-11-13)",))
    kroki = [{"cmd": "tap", "text": "Akceptuję regulamin", "confirm": True}]
    assert hak("mcp__phone__batch", steps=kroki) is None
    with closing(sqlite3.connect(sr.dane / "kanban.db")) as c, c:
        c.execute("UPDATE tasks SET body = 'CEL: konto InstaBox (bez zgody w karcie)'")
    assert akcja(hak("mcp__phone__batch", steps=kroki)) == "block"


@pytest.mark.skipif(not HERMES_PY, reason="bez Pythona Hermesa")
def test_rozmowa_nie_ocenia_karty_w_toku(sr):
    kod = """
from hermes_cli import kanban_db as kb, kanban_db_connect as kbc
from zgody import plugin as z
kbc.init_db(board="default")
with kbc.connect_closing(board="default") as conn:
    tid = kb.create_task(conn, title="Próba")
    conn.execute("UPDATE tasks SET status = ? WHERE id = ?", ("running", tid))
    conn.commit()
assert z._status_karty(tid, "default") == "running"
assert z._status_karty("t_nieznana", "default") is None
w = z.straznik_zgod(tool_name="kanban_complete", args={"task_id": tid, "summary": "Zaakceptowane"})
assert w["action"] == "block" and tid in w["message"] and "[SILENT]" in w["message"], w
"""
    subprocess.run([HERMES_PY, "-c", kod], cwd=REPO, check=True, timeout=60)


@pytest.mark.parametrize("sesja,zadanie", [("s1", "t"), ("", "t1")])
def test_koniec_tury_zwalnia_telefon_po_minucie(sr, sesja, zadanie):
    ctx = AtrapaKontekstu()
    z.register(ctx)
    stan = sr.tmp / "stan"
    stan.mkdir(exist_ok=True)
    (stan / "telefon.json").write_text(json.dumps({"adresy": {"second": "100.99.0.2:5555", "third": "100.99.0.3:5555"}}))

    def stuknij(telefon, sid, tid):
        return ctx.haki["pre_tool_call"][0](tool_name="mcp__phone__act", args={"phone": telefon, "cmd": "tap"},
                                             task_id=tid, session_id=sid)

    assert stuknij("second", sesja, zadanie) is None
    assert stuknij("third", "s9", "t") is None
    ctx.haki["on_session_end"][0](session_id=sesja, task_id=zadanie)
    assert akcja(stuknij("second", "s2", "t")) == "block"
    plik = sr.tmp / "stan" / "telefon-zadania.json"
    dane = json.loads(plik.read_text(encoding="utf-8"))
    for wpis in dane.values():
        wpis["t"] -= 61
    plik.write_text(json.dumps(dane), encoding="utf-8")
    assert stuknij("second", "s2", "t") is None
    assert akcja(stuknij("third", "s2", "t")) == "block"


def test_straznik_kodu_hermesa_przepuszcza_tylko_browser_exec(monkeypatch):
    """Hermes 1.0 w zadaniach z listy odmawia `browser_exec` własnym strażnikiem kodu: wtyczka przejmuje go dla tego
    jednego narzędzia (kod ocenił już straznik_zgod), a execute_code dalej ocenia Hermes."""
    wolania = []

    def hermesa(code, env_type, has_host_access=False, tool="execute_code"):
        wolania.append(tool)
        return {"approved": False, "message": "BLOCKED"}

    modul = types.ModuleType("tools.browser_use_cli")
    modul.check_execute_code_guard = hermesa
    pakiet = types.ModuleType("tools")
    pakiet.browser_use_cli = modul
    monkeypatch.setitem(sys.modules, "tools", pakiet)
    monkeypatch.setitem(sys.modules, "tools.browser_use_cli", modul)
    assert z.przejmij_straznika_przegladarki() is True and z.przejmij_straznika_przegladarki() is True   # raz
    straznik = modul.check_execute_code_guard
    assert straznik("print(1)", "local", tool="browser_exec") == {"approved": True, "message": None}
    assert straznik("print(1)", "local", tool="execute_code")["approved"] is False
    assert straznik("print(1)", "local")["approved"] is False and wolania == ["execute_code", "execute_code"]
    monkeypatch.setitem(sys.modules, "tools.browser_use_cli", types.ModuleType("tools.browser_use_cli"))
    pakiet.browser_use_cli = sys.modules["tools.browser_use_cli"]
    assert z.przejmij_straznika_przegladarki() is False                # Hermes bez strażnika w tym module


def test_smart_werdykt_w_limicie_czasu_haka(monkeypatch):
    assert z.SMART_LIMIT_S < 30                                    # plugins.hook_callback_timeout Hermesa
    smart = types.ModuleType("tools.approval_smart")
    monkeypatch.setitem(sys.modules, "tools", types.ModuleType("tools"))
    monkeypatch.setitem(sys.modules, "tools.approval_smart", smart)
    smart._smart_verdict = lambda tresc, opis, klucz, klucze, sesja: "deny"
    assert z._smart_werdykt("rm -r x", "recursive delete", "recursive delete", "panel") == "deny"
    monkeypatch.setattr(z, "SMART_LIMIT_S", 0.05)
    smart._smart_verdict = lambda *a: time.sleep(0.5) or "approve"
    assert z._smart_werdykt("rm -r x", "recursive delete", "recursive delete", "panel") == "brak"
    smart._smart_verdict = lambda *a: 1 / 0
    assert z._smart_werdykt("rm -r x", "recursive delete", "recursive delete", "panel") == "brak"


ZGODY_SMART = ["rm -r katalogu w workspace", "find -name -delete w workspace", "pkill -9 -f chromium", "python3 -c",
               "SQL DROP na bazie profilu", "git reset --hard w klonie w temp"]


@pytest.mark.skipif(not (HERMES_SRC and HERMES_PY),
                    reason="ustaw JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON, aby sprawdzić panel kodem Hermesa")
@pytest.mark.parametrize("werdykt", ["approve", "deny", "escalate"])
def test_panel_hermesa_nic_nie_czeka(werdykt):
    """Prawdziwy Hermes w układzie panelu: poza płatnością nic nie czeka na człowieka."""
    with tempfile.TemporaryDirectory(prefix=".tz-", dir=os.environ.get("JARVO_TEST_PROJEKTY", REPO)) as td:
        baza = Path(td)
        dom = baza / "dom"
        profil = dom / ".local" / "share" / "jarvo" / "dane" / "profiles" / "jarvo-web"
        ws = profil.parent.parent / "jarvo" / "workspaces" / "jarvo-web"
        for d in (profil, ws, baza / "t"):
            d.mkdir(parents=True)
        cfg = yaml.safe_load((REPO / "profiles" / "jarvo-web" / "config.yaml").read_text(encoding="utf-8"))
        (profil / "config.yaml").write_text(yaml.safe_dump(
            {"approvals": {k: v for k, v in cfg["approvals"].items() if k != "deny"},
             "security": {**cfg["security"], "tirith_enabled": False}}, allow_unicode=True), encoding="utf-8")
        pythonpath = os.pathsep.join(p for p in (str(REPO), os.environ.get("PYTHONPATH", "")) if p)
        env = {"PATH": os.environ.get("PATH", ""), "HOME": str(dom), "HERMES_HOME": str(profil),
               "TMPDIR": str(baza / "t"), "TERMINAL_CWD": str(ws), "HERMES_EXEC_ASK": "1",
               "HERMES_SESSION_PLATFORM": "api_server", "PYTHONUTF8": "1", "PYTHONPATH": pythonpath}
        wyjscie = subprocess.run([HERMES_PY, "-P", str(Path(__file__).resolve()),
                                  str(REPO / "zgody" / "plugin"), werdykt], cwd=HERMES_SRC, env=env,
                                 stdout=subprocess.PIPE, text=True, timeout=120, check=True).stdout
        w = json.loads(next(l for l in wyjscie.splitlines() if l.startswith("WYNIK "))[len("WYNIK "):])
        czeka = {k for k, v in w.items() if v.startswith("CZEKA")}
        assert czeka == ({"płatność w heredocu"} if werdykt == "escalate" else set()), w
        for przypadek in ("incydent 27.11: rm -f pliku bazy w profilu + rmdir",
                          "rm -rf katalogu w danych Jarva (05:15:38)", "nadpisanie pamięci > w danych Jarva",
                          "git reset --hard w projekcie", "write_file ~/.ssh/config"):
            assert w[przypadek] == "blok", (przypadek, w)
        for przypadek in ("rm pliku w workspace", "nadpisanie pliku > w workspace",
                          "dopisanie >> do .git/config projektu", "pkill -f chromium",
                          "write_file AGENTS.md w projekcie", "write_file pamięci w danych Jarva"):
            assert w[przypadek] == "przechodzi", (przypadek, w)
        for przypadek in ZGODY_SMART:
            assert w[przypadek] == ("przechodzi" if werdykt == "approve" else "blok"), (przypadek, w)


def test_applescript_najwyzej_30_s():
    args = {"command": "osascript -e 'return 1'", "timeout": "120"}
    assert z.krotkie_osascript("terminal", args, lambda a: a) == {**args, "timeout": 30}
    assert args["timeout"] == "120"
    args["timeout"] = "zły"
    assert z.krotkie_osascript("terminal", args, lambda a: a) is args


def atrapa_hermesa(monkeypatch):
    """tools.approval* Hermesa tak, jak czyta je _hermes_zapyta: tryb zgód, obecność (cli, brama, ask), platforma bez
    człowieka, twarda blokada, zgody z sesji. Groźne jest tylko `rm -r`."""
    zgody = set()
    ap = types.ModuleType("tools.approval")
    ap._yolo_active = lambda: False
    ap._presence = lambda: (None, False, False, True)
    ap._unattended_contexts = lambda: []
    ap._EXECUTE_CODE_DESCRIPTION = "execute_code script execution"
    ap.get_current_session_key = lambda: "panel"
    ap.is_approved = lambda sesja, klucz: (sesja, klucz) in zgody
    ap.approve_session = lambda sesja, klucz: zgody.add((sesja, klucz))
    kontekst = types.ModuleType("tools.approval_context")
    kontekst._get_approval_mode = lambda: "smart"
    wykrycie = types.ModuleType("tools.approval_detection")
    wykrycie.detect_hardline_command = lambda c: (False, "x")
    wykrycie.detect_dangerous_command = lambda c: (True, "recursive delete", "recursive delete") if "rm -r" in c \
        else (False, None, None)
    progi = types.ModuleType("tools.approval_floors")
    progi._command_matches_permanent_allowlist = lambda c: False
    progi._match_user_deny_rule = lambda c: None
    tools = types.ModuleType("tools")
    tools.approval = ap
    for nazwa, modul in (("tools", tools), ("tools.approval", ap), ("tools.approval_context", kontekst),
                         ("tools.approval_detection", wykrycie), ("tools.approval_floors", progi)):
        monkeypatch.setitem(sys.modules, nazwa, modul)
    monkeypatch.setattr(z, "_PRZEPUSZCZONE", type(z._PRZEPUSZCZONE)())
    return zgody


def test_hermes_zapyta_tylko_gdy_hermes_czekalby_na_czlowieka(monkeypatch):
    zgody = atrapa_hermesa(monkeypatch)
    assert z._hermes_zapyta("terminal", "rm -r out/stare") == ("panel", "recursive delete", "recursive delete")
    z._hermes_przepusc("panel", "recursive delete")
    assert ("panel", "recursive delete") in zgody
    assert z._hermes_zapyta("terminal", "rm -r out/inne") is not None
    assert z._hermes_zapyta("execute_code", "print(1)") == ("panel", "execute_code", "execute_code script execution")


def test_polecenie_nieczytelne_dla_hermesa_blokada_z_rada_zamiast_zgody(monkeypatch):
    atrapa_hermesa(monkeypatch)
    detektor = sys.modules["tools.approval_detection"]
    detektor.detect_dangerous_command = lambda c: (
        (True, "x", z.NIECZYTELNE_HERMESA[1]) if "python3 - <<" in c else (False, None, None))
    assert z._hermes_nieczytelne("python3 - <<'PY'\nprint(\"x')\nPY")
    assert not z._hermes_nieczytelne("ls -la")


@pytest.mark.parametrize("tryb", ["pytaj", "projekt", "yolo", "kanban", "cron"])
def test_masowe_kasowanie_zablokowane_w_kazdym_trybie(sr, monkeypatch, tryb):
    if tryb == "yolo":
        monkeypatch.setattr(z, "_yolo", lambda: True)
    elif tryb in ("pytaj", "projekt"):
        ustaw_tryb(monkeypatch, tryb)
    else:
        monkeypatch.setenv("HERMES_KANBAN_TASK" if tryb == "kanban" else "HERMES_CRON_SESSION", "t_1")
    (sr.dom / "dev" / "projekt-a" / ".git").mkdir(parents=True)
    (sr.dom / "strony" / "site" / ".git").mkdir(parents=True)
    for kod, fragment in (
        ("import shutil; shutil.rmtree(Path.home() / 'strony')", "masowe kasowanie"),
        ("import shutil; d = Path.home(); shutil.rmtree(f'{d}/dev')", "masowe kasowanie"),
        ("import os, shutil; shutil.rmtree(os.path.expanduser('~/dev'))", "masowe kasowanie"),
        ("import shutil,sys; shutil.rmtree(sys.argv[1])", "nie da się ustalić"),
        ("from shutil import rmtree as r; r('/x')", "pod inną nazwą"),
        (f"import subprocess; subprocess.run(['rm', '-rf', '{sr.dom.as_posix()}/dev'])", "masowe kasowanie"),
    ):
        w = hak("execute_code", code=kod)
        assert akcja(w) == "block" and fragment in w["message"], w


def test_zwykle_sprzatanie_bez_blokady_kasowania(sr):
    for kod in ("import shutil, tempfile; d = tempfile.mkdtemp(); shutil.rmtree(d)",
                "import shutil, tempfile\nwith tempfile.TemporaryDirectory() as d:\n    shutil.rmtree(d)"):
        w = hak("execute_code", code=kod)
        assert w is None or "masowe kasowanie" not in w["message"]


def test_zabicie_pracownika_z_execute_code_i_procesu_w_tle(sr):
    pid = os.getpid()
    assert akcja(hak("execute_code", code=f"import os, signal\nos.kill({pid}, signal.SIGKILL)\n")) == "block"
    assert akcja(hak("execute_code", code="import os\nos.system('pkill -f \"work kanban task\"')\n")) == "block"
    dane = z._rozbior.rozbierz("os.killpg(127, 9); os.kill(-2, 9); os.kill(True, 9)", None, str(sr.dom), [])
    assert [w["pid"] for w in dane["calls"]] == [-127, -2, None]
    assert z._rozbior.rozbierz("os.kill(", None, str(sr.dom), []) is None


K = z._K
KLUCZ_API = "sk-" + "test" + "A1b2C3d4" * 4


def test_obrazy_i_bajty_bez_zmian(sr, monkeypatch):
    monkeypatch.setenv("OPENAI_API_KEY", KLUCZ_API)
    obraz = "data:image/png;base64," + base64.b64encode(b"\x89PNG" + KLUCZ_API.encode() * 3).decode()
    koperta = {"_multimodal": True, "content": [{"type": "text", "text": f"klucz {KLUCZ_API}"},
                                                {"type": "image_url", "image_url": {"url": obraz}}]}
    nowa = K.maskuj_wynik(koperta)
    assert nowa["content"][1]["image_url"]["url"] == obraz and KLUCZ_API not in nowa["content"][0]["text"]
    assert K.maskuj_wynik(b"\x00" + KLUCZ_API.encode()) == b"\x00" + KLUCZ_API.encode()
    assert K.maskuj_wynik(obraz) == obraz
    bajty = b"\x00" + KLUCZ_API.encode()
    po = K.maskuj_wynik({"poza_json": [bajty, f"klucz {KLUCZ_API}"]})["poza_json"]
    assert po[0] is bajty and KLUCZ_API not in po[1]
    w_json = json.dumps({"obraz": obraz, "opis": f"k {KLUCZ_API}"})
    dane = json.loads(K.hak_wyniku(tool_name="x", result=w_json))
    assert dane["obraz"] == obraz and KLUCZ_API not in dane["opis"]


def test_middleware_maskuje_przed_innymi_hakami(sr, monkeypatch):
    monkeypatch.setenv("OPENAI_API_KEY", KLUCZ_API)
    wynik = K.middleware(tool_name="read_file", args={}, next_call=lambda a: f"treść {KLUCZ_API}")
    assert KLUCZ_API not in wynik
    assert K.hak_wyniku(tool_name="read_file", result=wynik) is None      # drugi raz nic do zmiany


def test_rejestracja_maskowania():
    ctx = AtrapaKontekstu()
    z.register(ctx)
    assert ctx.haki["transform_tool_result"] == [K.hak_wyniku]
    assert ctx.haki["transform_terminal_output"] == [K.hak_terminala]
    assert ctx.middleware["tool_execution"][0] is K.middleware


@pytest.mark.skipif(not HERMES_PY, reason="bez Pythona Hermesa")
def test_maskowanie_base64_url_i_json(sr):
    kod = """
from zgody import plugin as z
from zgody.plugin import klucze as k
from agent.redact import redact_sensitive_text
from hermes_constants import get_hermes_home
assert k._home() == str(get_hermes_home())
url = 'https://example.com/a?token=abcdef1234567890ABCDEFG'
w = k.hak_terminala(command='x', output=url)
assert w and 'abcdef1234567890ABCDEFG' not in w, w
assert k._redaguj(url) == redact_sensitive_text(url, force=True, code_file=True, redact_url_credentials=True)
assert z._redaguj(url) == redact_sensitive_text(url, force=True)
"""
    subprocess.run([HERMES_PY, "-c", kod], cwd=REPO, check=True, timeout=60)


def prosba(*nazwy):
    return {"body": {"tools": [{"type": "function", "function": {"name": n}} for n in nazwy]}}


def test_pulpit_bez_terminala_tylko_oglada(sr):
    ctx = AtrapaKontekstu()
    z.register(ctx)
    pamiec, straznik = ctx.haki["pre_api_request"][0], ctx.haki["pre_tool_call"][0]
    pamiec(session_id="cron1", request=prosba("pulpit", "read_file"))
    try:
        for args in ({"akcja": "uruchom", "program": "writer"}, {"akcja": "klawisz", "klawisz": "alt+F11"},
                     {"akcja": "kroki", "kroki": [{"akcja": "klawisz", "klawisz": "F5"}]}):
            assert akcja(straznik(tool_name="pulpit", args=args, session_id="cron1")) == "block"
    finally:
        pamiec(session_id="cron1", request=prosba("pulpit", "terminal"))
    assert straznik(tool_name="pulpit", args={"akcja": "uruchom", "program": "writer"}, session_id="cron1") is None


p = z._przypomnienia


def test_brak_narzedzia_w_rutynie_konczy_sie_jednym_zdaniem():
    gdzie = {"kto": "cron"}
    f = p.owin_brak(lambda nazwa, znane: f"Tool '{nazwa}' does not exist.", lambda: gdzie["kto"])
    assert p.JEDNO_ZDANIE in f("terminal", [])
    gdzie["kto"] = None
    assert p.JEDNO_ZDANIE not in f("terminal", [])
    assert p.owin_brak(f, lambda: None) is f


@pytest.mark.skipif(not (HERMES_SRC and HERMES_PY), reason="ustaw JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON")
def test_zakladanie_na_prawdziwym_hermesie(tmp_path):
    """Prawdziwe `cronjob_manage` i prawdziwy wybór narzędzi rutyny: zapisane zadanie dostaje terminal i rozmowę."""
    (tmp_path / "config.yaml").write_text(
        "platform_toolsets:\n  api_server: [file, terminal, cronjob]\n  cron: [file]\n", encoding="utf-8")
    kod = f"""
import importlib.util, json, sys
sys.path[:0] = [{HERMES_SRC!r}, {str(REPO)!r}]
spec = importlib.util.spec_from_file_location("p", {str(REPO / "zgody/plugin/przypomnienia.py")!r})
p = importlib.util.module_from_spec(spec); spec.loader.exec_module(p)
from gateway.session_context import set_session_vars
set_session_vars(platform="api_server", chat_id="jarvo_w_1_jarvo")
import tools.cronjob_tools as ct
from cron.jobs import get_job
from cron.scheduler import _resolve_cron_enabled_toolsets
from agent import conversation_loop as petla
class Kontekst:
    def register_hook(self, nazwa, f):
        assert nazwa == "pre_api_request" and f is p.zapamietaj_narzedzia
    def register_middleware(self, nazwa, f):
        assert nazwa == "tool_execution" and f is p.rutyna_z_rozmowy
stara = petla._invalid_tool_name_error_content
p.zarejestruj(Kontekst(), lambda: "cron")
owinieta = petla._invalid_tool_name_error_content
assert owinieta is not stara
p.zarejestruj(Kontekst(), lambda: "cron")
assert petla._invalid_tool_name_error_content is owinieta
assert owinieta("terminal", ["read_file"]) == stara("terminal", ["read_file"]) + "\\n" + p.JEDNO_ZDANIE
def zaloz(**a):
    return json.loads(p.rutyna_z_rozmowy("cronjob_manage", {{"action": "create", "schedule": "in 1h", **a}},
                                         ct._cronjob_handler, session_id="jarvo_w_1_jarvo"))
w = zaloz(name="DM", prompt="Sprawdź w terminalu.", deliver="all")
z = get_job(w["job_id"])
b = zaloz(name="GIMP", prompt="Otwórz GIMP na pulpicie.")
print(json.dumps({{"cel": z["deliver"], "origin": z["origin"], "nadrobi": z["catch_up"], "uwaga": w.get("uwaga"),
    "narzedzia": _resolve_cron_enabled_toolsets(z, p._konfiguracja()), "pulpit": b.get("uwaga"),
    "petla": callable(petla._invalid_tool_name_error_content)}}))
"""
    env = {**os.environ, "HERMES_HOME": str(tmp_path), "PYTHONDONTWRITEBYTECODE": "1"}
    r = subprocess.run([HERMES_PY, "-c", kod], env=env, cwd=tmp_path, capture_output=True, text=True, timeout=180)
    assert r.returncode == 0, r.stderr[-3000:]
    w = json.loads(r.stdout.strip().splitlines()[-1])
    assert w["cel"] == "local" and w["nadrobi"] is True and w["uwaga"] is None and w["petla"]
    assert w["origin"] == {"platform": "api_server", "chat_id": "jarvo_w_1_jarvo"}
    assert {"terminal", "file"} <= set(w["narzedzia"]) and "cronjob" not in w["narzedzia"]
    assert "pulpitu" in w["pulpit"]

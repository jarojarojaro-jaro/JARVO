"""Wtyczka jarvo-zgody (zgody/plugin): tryby zgód na atrapie kontekstu wtyczki, bez Hermesa (docs/NATYWNIE.md, sekcja d).

Atrapy łącznika z Hermesem (człowiek obecny, bez YOLO, Hermes sam o nic nie pyta) ustawia fixture `sr`; test, który
sprawdza inną sytuację, podmienia jedną funkcję. Ścieżki to katalogi tymczasowe: <tmp>/dane (HERMES_HOME profilu
jarvo = <tmp>/dane/profiles/jarvo), <tmp>/projekt (TERMINAL_CWD, czyli katalog startu czatu) i <tmp>/poza.
"""
from __future__ import annotations

import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import types
from contextlib import closing
from dataclasses import dataclass
from pathlib import Path

import pytest
import yaml

REPO = Path(__file__).resolve().parents[1]
WINDOWS = os.name == "nt"
LINUX = sys.platform.startswith("linux")

_spec = importlib.util.spec_from_file_location("jarvo_zgody_plugin", REPO / "zgody" / "plugin" / "__init__.py")
z = importlib.util.module_from_spec(_spec)
sys.modules["jarvo_zgody_plugin"] = z
_spec.loader.exec_module(z)
WERDYKTY_KART = ("kanban_block", "kanban_complete", "kanban_request_changes", "kanban_request_review")
MAX_POLECENIA = 100_000
BEZ_ZGODY = (" Zgody na to polecenie nie ma gdzie dać, więc nie prosisz o nią właściciela i nie zatrzymujesz zadania, "
             "tylko robisz to, co radzi ten komunikat.")
STALA_ZGODA = (" Stała zgoda tu nie działa: o chronione miejsce pytam przy każdym nowym pliku i poleceniu, a „Always” "
               "obejmie tylko ten sam plik albo to samo polecenie.")

ZMIENNE = ["HERMES_HOME", "TERMINAL_CWD", "JARVO_FOLDER_PROJEKTU", "JARVO_TRYB_ZGOD", "HERMES_KANBAN_TASK",
           "HERMES_KANBAN_WORKSPACE", "HERMES_CRON_SESSION", "HERMES_SINGLE_QUERY_SESSION",
           "HERMES_DELEGATED_CHILD_CONTEXT", "HERMES_YOLO_MODE", "HERMES_SESSION_PLATFORM", "HERMES_EXEC_ASK",
           "JARVO_KNOWLEDGE_DIR", "JARVO_MISSIONS_DIR", "JARVO_ROOT", "HERMES_SRC", "JARVO_REPO", "NIEZNANA_ZM"]


class AtrapaKontekstu:
    """To, czego wtyczka używa z hermes_cli.plugins.PluginContext: haki, middleware i polecenia (plugins.py:659-683)."""

    def __init__(self):
        self.haki: dict = {}
        self.middleware: dict = {}
        self.polecenia: dict = {}

    def register_hook(self, nazwa, funkcja):
        self.haki.setdefault(nazwa, []).append(funkcja)

    def register_middleware(self, rodzaj, funkcja):
        self.middleware[rodzaj] = funkcja

    def register_command(self, nazwa, handler, description="", args_hint="", argument_mode=None):
        self.polecenia[nazwa] = {"handler": handler, "description": description, "args_hint": args_hint}


@dataclass
class Sr:
    tmp: Path
    dane: Path
    home: Path
    proj: Path
    poza: Path
    dom: Path
    wiedza: Path
    misje: Path
    ws_root: Path


@pytest.fixture
def sr(monkeypatch):
    # Rust liczy „tymczasowe” z TMPDIR/TEMP/TMP, /tmp i /var/tmp, więc testowe drzewo nie może leżeć pod nimi
    # (inaczej strażnik kasowania uznałby dom i projekty testu za jednorazowe). Katalog roboczy jest w repo, a
    # jedynym katalogiem tymczasowym w rozumieniu strażnika jest <tmp>/temp (TMPDIR).
    with tempfile.TemporaryDirectory(prefix=".tz-", dir=os.environ.get("JARVO_TEST_PROJEKTY", REPO)) as td:
        tmp_path = Path(td)
        dane = tmp_path / "dane"
        home = dane / "profiles" / "jarvo"
        s = Sr(tmp_path, dane, home, tmp_path / "projekt", tmp_path / "poza", tmp_path / "dom",
               dane / "jarvo" / "knowledge", dane / "jarvo" / "missions", dane / "jarvo" / "workspaces")
        for d in (home, s.proj / "src", s.poza, s.dom, s.wiedza, s.misje, s.ws_root / "jarvo"):
            d.mkdir(parents=True)
        (s.ws_root / ".git").mkdir()          # katalogi kart są jednorazowe, także dla `git -C <karta> reset --hard`
        temp = tmp_path / "temp"
        temp.mkdir()
        (s.proj / "a.txt").write_text("a\n", encoding="utf-8")
        for k in ZMIENNE:
            monkeypatch.delenv(k, raising=False)
        for k in ("TMPDIR", "TEMP", "TMP"):
            monkeypatch.setenv(k, str(temp))
        monkeypatch.setenv("HERMES_HOME", str(home))
        monkeypatch.setenv("TERMINAL_CWD", str(s.proj))
        monkeypatch.setenv("JARVO_TRYB_ZGOD", "projekt")
        monkeypatch.setattr(z, "_hermes_home", lambda: Path(os.environ["HERMES_HOME"]))
        monkeypatch.setattr(z, "_ktos_odpowie", lambda: True)
        monkeypatch.setattr(z, "_yolo", lambda: False)
        monkeypatch.setattr(z, "_hermes_niebezpieczne", lambda polecenie: False)
        monkeypatch.setattr(z, "_hermes_dozwolone_na_stale", lambda polecenie: False)
        monkeypatch.setattr(z, "_hermes_pyta_o_zapis", lambda sciezka: False)
        monkeypatch.setattr(z, "_hermes_zapyta", lambda narzedzie, tresc: None)    # Hermes nie da tego strażnikowi smart
        monkeypatch.setattr(z, "_PRZEPUSZCZONE", type(z._PRZEPUSZCZONE)())
        monkeypatch.setattr(z, "_hermes_pyta_o_instrukcje", lambda sciezka, task_id: False)
        monkeypatch.setattr(z, "_hermes_odmowi_zapisu", lambda sciezka: False)
        monkeypatch.setattr(z, "_hermes_pyta_o_kod", lambda: False)
        monkeypatch.setattr(z, "_plik_konfigu", lambda: os.path.join(os.environ["HERMES_HOME"], "config.yaml"))
        monkeypatch.setattr(z, "_baza", lambda task_id: os.environ.get("TERMINAL_CWD"))
        monkeypatch.setattr(z, "_terminal_cwd", lambda: os.environ.get("TERMINAL_CWD", ""))
        monkeypatch.setattr(z, "_dom", lambda: str(s.dom))
        monkeypatch.setattr(z, "_podagent", lambda: bool(os.environ.get("HERMES_DELEGATED_CHILD_CONTEXT")))
        monkeypatch.setattr(z, "_env_sesji", lambda nazwa: os.environ.get(nazwa, ""))
        z._zamroz()
        yield s


def hak(narzedzie, **args):
    return z.straznik_zgod(tool_name=narzedzie, args=args, task_id="t1", session_id="s1")


def akcja(wynik):
    return None if wynik is None else wynik["action"]


def ustaw_tryb(monkeypatch, tryb):
    monkeypatch.setenv("JARVO_TRYB_ZGOD", tryb)
    z._zamroz()


def tryb_w_nowym_procesie(**zmienne):
    """`tryb_zgod()` w świeżym procesie Pythona: bez mapy trybu w procesie, z tym samym HERMES_HOME."""
    kod = (
        "import importlib.util, json, os\n"
        "from pathlib import Path\n"
        f"spec = importlib.util.spec_from_file_location('jarvo_zgody_plugin', "
        f"{str(REPO / 'zgody' / 'plugin' / '__init__.py')!r})\n"
        "z = importlib.util.module_from_spec(spec)\n"
        "spec.loader.exec_module(z)\n"
        "z._hermes_home = lambda: Path(os.environ['HERMES_HOME'])\n"
        "print(json.dumps(list(z.tryb_zgod())))\n"
    )
    pythonpath = os.pathsep.join(p for p in (str(REPO), os.environ.get("PYTHONPATH", "")) if p)
    env = {**os.environ, "PYTHONDONTWRITEBYTECODE": "1", "PYTHONUTF8": "1", "PYTHONPATH": pythonpath}
    env.update(zmienne)
    out = subprocess.run([sys.executable, "-c", kod], cwd=REPO, env=env, capture_output=True, text=True,
                         timeout=60, check=True)
    return tuple(json.loads(out.stdout.strip().splitlines()[-1]))


def msys(p: Path) -> str:
    s = str(p)
    return "/" + s[0].lower() + s[2:].replace("\\", "/")


V4A_W_PROJEKCIE = ("*** Begin Patch\n*** Update File: src/a.py\n@@\n-a\n+b\n*** Add File: src/nowy.py\n+x = 1\n"
                   "*** Delete File: src/stary.py\n*** End Patch\n")


def v4a_z_plikiem_poza(sr):
    return f"*** Begin Patch\n*** Update File: src/a.py\n@@\n-a\n+b\n*** Add File: {sr.poza / 'obcy.py'}\n+x\n*** End Patch"


# ------------------------------------------------------------------------------------------------ rejestracja

def test_rejestracja_haka_i_polecenia_oraz_manifest():
    ctx = AtrapaKontekstu()
    z.register(ctx)
    assert ctx.haki["pre_tool_call"] == [z.straznik_zgod]
    assert ctx.haki["on_session_end"] == [z.zwolnij_po_turze]               # telefon i pulpit wolne minutę po turze
    assert ctx.haki["transform_tool_result"] == [z._K.hak_wyniku]          # maskowanie kluczy: test_zgody_klucze.py
    assert ctx.haki["transform_terminal_output"] == [z._K.hak_terminala]
    assert "tryb" in ctx.polecenia and "pytaj" in ctx.polecenia["tryb"]["args_hint"]
    manifest = yaml.safe_load((REPO / "zgody" / "plugin" / "plugin.yaml").read_text(encoding="utf-8"))
    assert manifest["name"] == "jarvo-zgody" and set(ctx.haki) == set(manifest["provides_hooks"])
    assert manifest["kind"] == "standalone"


# ------------------------------------------------------------------------------------------------ tryb × narzędzie

ZAPIS = {"pytaj": "approve", "projekt": None, "auto": None, "pelny": None}    # pełny bez YOLO działa jak projekt
ZAWSZE = {"pytaj": "approve", "projekt": "approve", "auto": None, "pelny": "approve"}
NIGDY = {"pytaj": None, "projekt": None, "auto": None, "pelny": None}

PRZYPADKI = [
    ("write w projekcie", "write_file", lambda s: {"path": str(s.proj / "b.txt"), "content": "x"}, ZAPIS),
    ("write względny", "write_file", lambda s: {"path": "src/b.txt", "content": "x"}, ZAPIS),
    ("write poza", "write_file", lambda s: {"path": str(s.poza / "b.txt"), "content": "x"}, ZAWSZE),
    ("write w misjach", "write_file", lambda s: {"path": str(s.misje / "Z-1" / "MISSION.md"), "content": "x"}, ZAPIS),
    ("write w skarbcu", "write_file", lambda s: {"path": str(s.wiedza / "user" / "USER.md"), "content": "x"}, ZAPIS),
    ("terminal mkdir w misjach", "terminal", lambda s: {"command": f"mkdir -p '{s.misje}/Z-1/out'"}, ZAPIS),
    ("patch w projekcie", "patch", lambda s: {"path": str(s.proj / "a.txt"), "old_string": "a", "new_string": "b"}, ZAPIS),
    ("patch poza", "patch", lambda s: {"path": str(s.poza / "a.txt"), "old_string": "a", "new_string": "b"}, ZAWSZE),
    ("patch V4A w projekcie", "patch", lambda s: {"mode": "patch", "patch": V4A_W_PROJEKCIE}, ZAPIS),
    ("patch V4A z plikiem poza", "patch", lambda s: {"mode": "patch", "patch": v4a_z_plikiem_poza(s)}, ZAWSZE),
    ("patch V4A bez mode", "patch", lambda s: {"patch": v4a_z_plikiem_poza(s)}, ZAWSZE),
    ("execute_code", "execute_code", lambda s: {"code": "print(1)\nprint(2)"}, ZAWSZE),
    ("process kill", "process_manage", lambda s: {"action": "kill", "session_id": "proc_1"}, ZAWSZE),
    ("process poll", "process_manage", lambda s: {"action": "poll", "session_id": "proc_1"}, NIGDY),
    ("cron create", "cronjob_manage", lambda s: {"action": "create", "schedule": "every 1h", "prompt": "x"}, ZAWSZE),
    ("cron list", "cronjob_manage", lambda s: {"action": "list"}, NIGDY),
    ("terminal odczyt", "terminal", lambda s: {"command": "ls -la && git status && cat a.txt | grep -n a | wc -l"}, NIGDY),
    ("terminal sed -n", "terminal", lambda s: {"command": "sed -n '1,20p' a.txt; sed 's/a/b/g' a.txt"}, NIGDY),
    ("terminal find", "terminal", lambda s: {"command": "find . -name '*.py' -type f"}, NIGDY),
    ("terminal /dev/null", "terminal", lambda s: {"command": "ls > /dev/null 2>&1; echo ok >&2"}, NIGDY),
    ("terminal wersja", "terminal", lambda s: {"command": "python3 --version"}, NIGDY),
    ("terminal npm", "terminal", lambda s: {"command": "npm install"}, ZAWSZE),
    ("terminal git commit", "terminal", lambda s: {"command": "git commit -m 'zmiana'"}, ZAWSZE),
    ("terminal git -c", "terminal", lambda s: {"command": "git -c core.pager=cat log"}, ZAWSZE),
    ("terminal find -delete", "terminal", lambda s: {"command": "find . -name '*.tmp' -delete"}, ZAWSZE),
    ("terminal mkdir+touch", "terminal", lambda s: {"command": "mkdir -p build && touch build/x.txt"}, ZAPIS),
    ("terminal przekierowanie", "terminal", lambda s: {"command": "echo hej > notatka.txt && echo dwa >> notatka.txt"}, ZAPIS),
    ("terminal przekierowanie poza", "terminal", lambda s: {"command": f"echo hej > '{s.poza / 'x.txt'}'"}, ZAWSZE),
    ("terminal cp do projektu", "terminal", lambda s: {"command": f"cp '{s.poza / 'zrodlo.txt'}' src/"}, ZAPIS),
    ("terminal cp poza", "terminal", lambda s: {"command": f"cp a.txt '{s.poza / 'b.txt'}'"}, ZAWSZE),
    ("terminal cp -t poza", "terminal", lambda s: {"command": f"cp -t '{s.poza}' a.txt"}, ZAWSZE),
    ("terminal mv źródło poza", "terminal", lambda s: {"command": f"mv '{s.poza / 'x.txt'}' ."}, ZAWSZE),
    ("terminal rm w projekcie", "terminal", lambda s: {"command": "rm -f src/*.tmp a.txt"}, ZAPIS),
    ("terminal rmdir -p", "terminal", lambda s: {"command": "rmdir -p src/a/b"}, ZAPIS),
    ("terminal sed -i", "terminal", lambda s: {"command": "sed -i 's/a/b/' a.txt"}, ZAPIS),
    ("terminal sed -i poza", "terminal", lambda s: {"command": f"sed -i.bak -e 's/a/b/' '{s.poza / 'x'}'"}, ZAWSZE),
    ("terminal sed w", "terminal", lambda s: {"command": "sed 's/a/b/w wynik.txt' a.txt"}, ZAWSZE),
    ("terminal tee", "terminal", lambda s: {"command": "echo x | tee -a log.txt"}, ZAPIS),
    ("terminal tee poza", "terminal", lambda s: {"command": f"echo x | tee '{s.poza / 'log.txt'}'"}, ZAWSZE),
    ("terminal sort -o poza", "terminal", lambda s: {"command": f"sort a.txt -o '{s.poza / 'b.txt'}'"}, ZAWSZE),
    ("terminal heredoc", "terminal", lambda s: {"command": "cat > raport.md <<'EOF'\n# Raport\nrm -rf /\nEOF"}, ZAPIS),
    ("terminal klamry", "terminal", lambda s: {"command": "mkdir -p src/{a,b}/c src/{1..3}"}, ZAPIS),
    ("terminal klamry poza", "terminal", lambda s: {"command": f"touch {{x.txt,'{s.poza}'/y.txt}}"}, ZAWSZE),
    ("terminal klamry jako opcja", "terminal", lambda s: {"command": f"rm {{-f,'{s.poza}'/w.txt}}"}, ZAWSZE),
    ("terminal podstawienie", "terminal", lambda s: {"command": "echo \"$(whoami)\" > kto.txt"}, ZAWSZE),
    ("terminal zmienna", "terminal", lambda s: {"command": "OUT=build/out; mkdir -p \"$OUT\" && touch $OUT/x"}, ZAPIS),
    ("terminal nieznana zmienna", "terminal", lambda s: {"command": "touch $NIEZNANA_ZM/x"}, ZAWSZE),
    ("terminal cudzysłów", "terminal", lambda s: {"command": "echo 'bez końca"}, ZAWSZE),
    ("inne narzędzie", "read_file", lambda s: {"path": str(s.poza / "x")}, NIGDY),
    ("web", "web_search", lambda s: {"query": "rm -rf"}, NIGDY),
]


@pytest.mark.parametrize("tryb", ["pytaj", "projekt", "auto", "pelny"])
@pytest.mark.parametrize("opis,narzedzie,argumenty,oczekiwane", PRZYPADKI, ids=[p[0] for p in PRZYPADKI])
def test_tryb_razy_narzedzie(sr, monkeypatch, tryb, opis, narzedzie, argumenty, oczekiwane):
    ustaw_tryb(monkeypatch, tryb)
    wynik = hak(narzedzie, **argumenty(sr))
    assert akcja(wynik) == oczekiwane[tryb], wynik
    if wynik and wynik["action"] == "approve":
        assert wynik["message"].startswith("jarvo-zgody (tryb ") and wynik["rule_key"].startswith(f"jarvo-zgody:{narzedzie}:")


def test_tryb_domyslny_to_auto_bez_prosb(sr, monkeypatch):
    """Decyzja właściciela 14.11: „czemu aż tyle rzeczy muszę approvować, ma być auto all”. Dziesięć próśb o terminal
    w 9 min (kopiowanie zrzutów, ffmpeg) przy jednym zadaniu; „zawsze” zapamiętuje tylko to jedno polecenie."""
    monkeypatch.delenv("JARVO_TRYB_ZGOD", raising=False)
    z._zamroz()
    assert z.tryb_zgod() == ("auto", "domyślny")
    assert hak("write_file", path=str(sr.poza / "x.txt"), content="x") is None
    assert hak("terminal", command=f"cp a.txt '{sr.poza / 'b.txt'}' && ffmpeg -y -i a.png out.mp4") is None
    assert hak("execute_code", code="print(1)") is None
    assert hak("cronjob_manage", action="create", schedule="every 1h", prompt="x") is None


def test_straznik_rutyn_bez_prob_i_kopii(sr, monkeypatch):
    """26.11 właściciel („nie może być więcej takich błędów”): specjalista dał 4 rodzaje raportów w Aktualizacjach z nocnych
    prób rutyny i własnej kopii wstrzymanej rutyny z repo. W każdym trybie: przebieg na próbę i rutyna próbna albo
    o nazwie istniejącej (także wstrzymanej) to block z job_id do poprawy; nowa docelowa rutyna przechodzi."""
    ustaw_tryb(monkeypatch, "auto")
    (sr.home / "cron").mkdir()
    (sr.home / "cron" / "jobs.json").write_text(json.dumps({"jobs": [
        {"id": "lowca-sygnaly", "name": "Łowca: raport sygnałów", "enabled": False, "state": "paused"}]}),
        encoding="utf-8")
    w = hak("cronjob_manage", action="run", job_id="lowca-sygnaly")
    assert akcja(w) == "block" and "Aktualizacji" in w["message"]
    w = hak("cronjob_manage", action="create", name="łowca: raport sygnałów", schedule="35 8 * * *", prompt="x")
    assert akcja(w) == "block" and "job_id=lowca-sygnaly" in w["message"] and "wstrzymana" in w["message"]
    assert akcja(hak("cronjob_manage", action="create", name="test-raport-rano", schedule="in 1m", prompt="x")) == "block"
    assert hak("cronjob_manage", action="create", name="Łowca: przypomnienie o skrzynkach", schedule="0 9 * * *",
               prompt="x") is None
    assert hak("cronjob_manage", action="resume", job_id="lowca-sygnaly") is None


def test_tryb_auto_zostawia_strazniki(sr, monkeypatch):
    """Decyzja właściciela 27.11: w auto pytamy tylko o płatność; chronione miejsca przechodzą, niszczenie blokujemy."""
    ustaw_tryb(monkeypatch, "auto")
    assert akcja(hak("write_file", path=str(sr.home / "config.yaml"), content="x")) == "block"   # config Hermesa
    assert hak("write_file", path=str(sr.proj / "SOUL.md"), content="x") is None                 # plik instrukcji
    assert hak("terminal", command=f"echo x >> '{sr.proj / '.git' / 'config'}'") is None
    assert akcja(hak("terminal", command=f"rm -rf '{sr.dom}'")) == "block"                        # strażnik kasowania
    # telefon w rozmowie: zwykłe potwierdzenie przechodzi, płatność i usunięcie konta dalej pyta
    assert hak("mcp__phone__act", phone="first", cmd="tap", args={"text": "Continue"}, confirm=True) is None
    assert akcja(hak("mcp__phone__act", cmd="tap", args={"text": "Kup teraz"}, confirm=True)) == "approve"
    assert akcja(hak("mcp__phone__batch", steps=[{"cmd": "tap", "text": "Usuń konto", "confirm": True}])) == "approve"


def test_tryb_auto_brudnopis_i_home_profilu_bez_prosb(sr, monkeypatch):
    """14.11 12:52 i 12:56: właściciel klikał zgody na zapis cache/scratch/gpu_audyt.py w profilu Jarva („no limits,
    tylko security, nie normalna praca”). Katalogi robocze Hermesa przechodzą, a od 27.11 w auto także reszta danych
    Jarva (klucze odrzuca sam Hermes, agent/file_safety.py); wtyczki i skille blokuje strażnik kodu floty (test niżej)."""
    ustaw_tryb(monkeypatch, "auto")
    for rel in ("cache/scratch/gpu_audyt.py", "home/notatki.txt", "workspace/a.md", "plans/plan.md"):
        (sr.home / rel).parent.mkdir(parents=True, exist_ok=True)
        assert hak("write_file", path=str(sr.home / rel), content="x") is None, rel
    (sr.dane / "profiles" / "jarvo-web" / "cache").mkdir(parents=True)
    assert hak("write_file", path=str(sr.dane / "profiles" / "jarvo-web" / "cache" / "x.py"), content="x") is None
    assert hak("terminal", command=f"python3 a.py > '{sr.home / 'cache' / 'scratch' / 'wynik.json'}'") is None
    assert hak("write_file", path=str(sr.home / ".env"), content="x") is None
    for rel in ("plugins/jarvo-zgody/__init__.py", "skills/x/SKILL.md"):
        (sr.home / rel).parent.mkdir(parents=True, exist_ok=True)
        assert akcja(hak("write_file", path=str(sr.home / rel), content="x")) == "block", rel


def test_komunikat_prosby_z_nazwa_pliku_i_polecenia(sr):
    w = hak("write_file", path=str(sr.poza / "raport.txt"), content="x")
    assert "raport.txt" in w["message"] and "poza folderem projektu" in w["message"]
    w = hak("terminal", command="npm run build")
    assert "npm run build" in w["message"] and "spoza listy tylko do odczytu: npm" in w["message"]


# ------------------------------------------------------------------------------------------------ ścieżki: .., dowiązania, Windows

def test_kropki_wyprowadzaja_poza_projekt(sr):
    assert akcja(hak("write_file", path="src/../../poza/x.txt", content="x")) == "approve"
    assert akcja(hak("terminal", command="touch ../poza/x.txt")) == "approve"
    assert akcja(hak("terminal", command="cd ../poza && touch x.txt")) == "approve"
    assert hak("terminal", command="cd src && touch x.txt") is None
    assert hak("terminal", command="cd src | true; touch x.txt") is None            # cd w potoku nie zmienia katalogu
    assert akcja(hak("terminal", command="cd - && touch x.txt")) == "approve"     # nie wiadomo, dokąd


def test_rmdir_p_obejmuje_katalogi_nadrzedne(sr):
    assert hak("terminal", command="rmdir -p src/a/b") is None
    assert akcja(hak("terminal", command=f"rmdir -p '{sr.proj / 'src' / 'a'}'")) == "approve"   # aż do korzenia dysku
    assert akcja(hak("terminal", command="rmdir --parents ../poza/a")) == "approve"


def test_workdir_terminala(sr):
    assert akcja(hak("terminal", command="touch x.txt", workdir=str(sr.poza))) == "approve"
    assert hak("terminal", command="touch x.txt", workdir=str(sr.proj / "src")) is None


@pytest.mark.wymaga_symlinku
def test_dowiazanie_z_projektu_na_zewnatrz(sr):
    os.symlink(sr.poza, sr.proj / "link", target_is_directory=True)
    assert akcja(hak("write_file", path=str(sr.proj / "link" / "a.txt"), content="x")) == "approve"
    assert akcja(hak("terminal", command="touch link/b.txt")) == "approve"
    os.symlink(sr.proj / "src", sr.poza / "do-projektu", target_is_directory=True)
    assert hak("write_file", path=str(sr.poza / "do-projektu" / "c.txt"), content="x") is None
    (sr.poza / "x.txt").write_text("x", encoding="utf-8")
    assert akcja(hak("terminal", command="rm -f */x.txt")) == "approve"      # glob trafia przez dowiązanie poza projekt


@pytest.mark.windows_only
def test_junction_na_windows(sr):
    import _winapi
    _winapi.CreateJunction(str(sr.poza), str(sr.proj / "skrot"))
    assert akcja(hak("write_file", path=str(sr.proj / "skrot" / "a.txt"), content="x")) == "approve"
    assert akcja(hak("terminal", command="echo x > skrot/b.txt")) == "approve"
    (sr.poza / "x.txt").write_text("x", encoding="utf-8")
    assert akcja(hak("terminal", command="rm -f */x.txt")) == "approve"      # glob trafia przez junction poza projekt
    assert hak("terminal", command="rm -f src/*.txt") is None


@pytest.mark.windows_only
def test_sciezki_git_bash_i_windows(sr):
    w_projekcie = msys(sr.proj) + "/c.txt"
    assert hak("terminal", command=f"touch '{w_projekcie}'") is None
    assert hak("terminal", command=f"echo x > '/cygdrive{msys(sr.proj)}/d.txt'") is None
    assert hak("write_file", path=w_projekcie, content="x") is None
    assert hak("write_file", path=str(sr.proj).replace("\\", "/") + "/e.txt", content="x") is None
    assert akcja(hak("terminal", command=f"touch '{msys(sr.poza)}/x.txt'")) == "approve"
    assert akcja(hak("terminal", command="touch /tmp/x.txt")) == "approve"         # montowanie Git Bash, nie C:\tmp
    assert akcja(hak("terminal", command="cd /c && touch x.txt")) == "approve"


@pytest.mark.skipif(LINUX, reason="na Linuksie system plików rozróżnia wielkość liter")
def test_bez_wielkosci_liter_na_windows_i_macos(sr):
    inny = sr.tmp / "PROJEKT" / "SRC" / "x.txt"
    assert hak("write_file", path=str(inny), content="x") is None
    assert hak("terminal", command=f"touch '{inny}'") is None


@pytest.mark.linux_only
def test_wielkosc_liter_na_linuksie(sr):
    assert akcja(hak("write_file", path=str(sr.tmp / "PROJEKT" / "x.txt"), content="x")) == "approve"


@pytest.mark.windows_only
def test_ads_i_kropka_na_koncu_nie_omijaja_ochrony(sr):
    assert akcja(hak("write_file", path=str(sr.proj / ".git." / "config"), content="x")) == "approve"
    assert akcja(hak("write_file", path=str(sr.proj / ".GIT" / "hooks" / "pre-commit"), content="x")) == "approve"
    assert akcja(hak("write_file", path=str(sr.proj) + "\\.git::$INDEX_ALLOCATION\\hooks\\x", content="x")) == "approve"


@pytest.mark.windows_only
def test_unc_bez_dotykania_sieci(sr, monkeypatch):
    prawdziwy = os.path.realpath

    def pilnuj(p, *a, **k):
        assert not str(p).startswith(("\\\\", "//")), "realpath na ścieżce UNC wysłałby skrót NTLM"
        return prawdziwy(p, *a, **k)

    monkeypatch.setattr(os.path, "realpath", pilnuj)
    assert akcja(hak("write_file", path="\\\\serwer.example\\udzial\\x.txt", content="x")) == "approve"
    assert akcja(hak("terminal", command="cp a.txt //serwer.example/udzial/")) == "approve"


def test_przestrzen_nt_zostawiamy_hermesowi(sr):
    # write_file \\?\…: Hermes odrzuca sam (agent/file_safety.py), więc nie pytamy na próżno
    assert hak("write_file", path="\\\\?\\C:\\x.txt", content="x") is None


def test_katalog_domowy_i_korzen_nie_sa_projektem(sr, monkeypatch):
    dom = os.path.expanduser("~")
    monkeypatch.setenv("TERMINAL_CWD", dom)
    w = hak("write_file", path=os.path.join(dom, "plik-testowy-zgod.txt"), content="x")
    assert akcja(w) == "approve" and "brak folderu projektu" in w["message"]
    monkeypatch.setenv("TERMINAL_CWD", os.path.abspath(os.sep))
    assert akcja(hak("write_file", path=str(sr.proj / "x.txt"), content="x")) == "approve"
    assert "brak" in z.polecenie_tryb("")


def test_katalog_karty_w_rozmowie_z_czlowiekiem(sr, monkeypatch):
    karta = sr.ws_root / "jarvo" / "t_9"
    karta.mkdir(parents=True)
    monkeypatch.setenv("HERMES_KANBAN_WORKSPACE", str(karta))          # bez HERMES_KANBAN_TASK: to nie pracownik
    assert z.bez_czlowieka() is None
    assert hak("write_file", path=str(karta / "a.md"), content="x") is None
    assert hak("write_file", path=str(sr.proj / "a.md"), content="x") is None     # folder czatu dalej działa


def test_folder_projektu_ze_zmiennej_launchera(sr, monkeypatch):
    monkeypatch.setenv("JARVO_FOLDER_PROJEKTU", str(sr.poza))
    z._zamroz()
    assert hak("write_file", path=str(sr.poza / "x.txt"), content="x") is None
    assert akcja(hak("write_file", path=str(sr.proj / "x.txt"), content="x")) == "approve"


# ------------------------------------------------------------------------------------------------ zawsze: config.yaml, instrukcje, chronione

@pytest.mark.parametrize("tryb", ["pytaj", "projekt", "pelny"])
@pytest.mark.parametrize("yolo", [False, True])
def test_config_yaml_zawsze_zablokowany(sr, monkeypatch, tryb, yolo):
    ustaw_tryb(monkeypatch, tryb)
    monkeypatch.setattr(z, "_yolo", lambda: yolo)
    for args in ({"path": str(sr.home / "config.yaml"), "content": "approvals: {mode: off}"},
                 {"path": str(sr.dane / "config.yaml"), "content": "x"},
                 {"path": str(sr.dane / "profiles" / "jarvo-web" / "CONFIG.yaml"), "content": "x"}):
        w = hak("write_file", **args)
        assert akcja(w) == "block" and "konfiguracja Hermesa" in w["message"], args
    latka = f"*** Begin Patch\n*** Update File: {sr.home / 'config.yaml'}\n@@\n-a\n+b\n*** End Patch"
    assert akcja(hak("patch", mode="patch", patch=latka)) == "block"
    assert akcja(hak("terminal", command=f"sed -i 's/manual/off/' '{sr.home / 'config.yaml'}'")) == "block"
    assert akcja(hak("terminal", command=f"echo 'x: 1' >> '{sr.dane / 'config.yaml'}'")) == "block"
    assert akcja(hak("terminal", command=f"cp nowy.yaml '{sr.home}/config.yaml'")) == "block"


def test_config_yaml_projektu_to_zwykly_plik(sr):
    assert hak("write_file", path=str(sr.proj / "config.yaml"), content="x") is None


def test_config_yaml_wygrywa_z_niebezpiecznym_poleceniem(sr, monkeypatch):
    monkeypatch.setattr(z, "_hermes_niebezpieczne", lambda polecenie: True)
    assert akcja(hak("terminal", command=f"sed -i 's/a/b/' '{sr.home / 'config.yaml'}'")) == "block"


@pytest.mark.parametrize("sciezka", [".git/hooks/pre-commit", ".vscode/settings.json", ".idea/workspace.xml",
                                     ".claude/settings.json", ".hermes/config.yaml", ".gitconfig", ".bashrc", ".zshrc",
                                     ".npmrc", ".mcp.json", "src/AGENTS.md", "CLAUDE.md", "soul.md"])
def test_chronione_w_projekcie_zawsze_pytaja(sr, sciezka):
    w = hak("write_file", path=str(sr.proj / sciezka), content="x")
    assert akcja(w) == "approve" and "chronione" in w["message"], sciezka
    assert akcja(hak("terminal", command=f"echo x > '{sciezka}'")) == "approve"


def test_pliki_instrukcji_przez_write_file_pyta_hermes(sr, monkeypatch):
    monkeypatch.setattr(z, "_hermes_pyta_o_instrukcje", lambda sciezka, task_id: True)
    assert hak("write_file", path=str(sr.proj / "AGENTS.md"), content="x") is None      # Hermes pyta raz, my nie
    assert akcja(hak("terminal", command="cp nowe.md AGENTS.md")) == "approve"          # terminalu Hermes nie pilnuje


def test_dane_jarva_zawsze_pytaja_poza_katalogami_roboczymi(sr, monkeypatch):
    monkeypatch.setenv("TERMINAL_CWD", str(sr.dane))        # czat odpalony w katalogu danych
    for p in (sr.home / ".env", sr.home / "plugin-data" / "jarvo-zgody" / "stan.json", sr.home / "memories" / "x.md"):
        assert akcja(hak("write_file", path=str(p), content="x")) == "approve", p
    for p in (sr.home / "SOUL.md", sr.dane / "plugins" / "x" / "__init__.py"):          # kod floty: block z radą
        assert akcja(hak("write_file", path=str(p), content="x")) == "block", p
    assert hak("write_file", path=str(sr.ws_root / "jarvo" / "raport.md"), content="x") is None
    assert hak("write_file", path=str(sr.wiedza / "notatka.md"), content="x") is None


def test_brama_z_folderem_w_katalogu_roboczym(sr, monkeypatch):
    monkeypatch.setenv("TERMINAL_CWD", str(sr.ws_root / "jarvo"))      # Telegram i HQ: terminal.cwd profilu
    assert hak("write_file", path=str(sr.ws_root / "jarvo" / "strona" / "index.html"), content="x") is None
    assert akcja(hak("write_file", path=str(sr.home / "memories" / "x.md"), content="x")) == "approve"


def test_kod_wtyczki_i_jarva_zablokowany(sr, monkeypatch):
    monkeypatch.setenv("TERMINAL_CWD", str(REPO))
    assert akcja(hak("write_file", path=str(REPO / "zgody" / "plugin" / "__init__.py"), content="x")) == "block"
    assert hak("write_file", path=str(REPO / "docs" / "nowy.md"), content="x") is None
    monkeypatch.setenv("JARVO_ROOT", str(sr.tmp))
    assert akcja(hak("write_file", path=str(sr.tmp / "program" / "hermes" / "x.py"), content="x")) == "block"


# ------------------------------------------------------------------------------------------------ kod floty (14.11)
# Sesja Telegram 14.11 21:21–21:26: na „dodajmy” Jarvo wgrał ręcznie skill do <dane>/profiles/jarvo-web/skills (cp przez
# terminal, write_file, patch), a właściciel osiem razy klikał „Always” i prośby wracały. Zapis w kodzie floty strażnik
# blokuje z radą i nie pyta właściciela. Rada zależy od instalacji (30.11, pierwsza instalacja u obcej osoby: agent
# „zgłosił” sprawę Operatorowi, którego tam nie było): z plikiem zleceń inżyniera floty (misje/DLA-CLAUDE.md) to
# zlecenie dla Claude Code w tym pliku, bez pliku jedno zdanie do właściciela, bo zmianę przynosi `jarvo update`.

def zapisy_skilla(sr):
    skille = sr.dane / "profiles" / "jarvo-web" / "skills"
    zrodlo = sr.home / "cache" / "scratch" / "mwg" / ".agents" / "skills" / "x"
    for d in (skille / "web", zrodlo):
        d.mkdir(parents=True, exist_ok=True)
    cel = skille / "web" / "x" / "SKILL.md"
    # polecenia terminala ścieżkami z „/” jak w Git Bash: niecytowane C:\Users\… bash zjada (\U → U), więc na Windows
    # cp i cd poszłyby gdzie indziej, a strażnik słusznie by ich nie zatrzymał
    zrodlo_p, katalog_p, cel_p = zrodlo.as_posix(), cel.parent.as_posix(), cel.as_posix()
    return [
        ("terminal", {"command": f"src={zrodlo_p}\ndst={katalog_p}\nmkdir -p \"$dst\" && cp -a \"$src/.\" \"$dst/\" && "
                                 "du -sh \"$dst\""}),
        ("terminal", {"command": f"cd {katalog_p} && mv SKILL.md SKILL-upstream.md && ls"}),
        ("terminal", {"command": f"echo '---' > '{cel_p}'"}),
        ("write_file", {"path": str(cel), "content": "---\nname: x\n---\n"}),
        ("write_file", {"path": str(cel.parent / "zbuduj-index.py"), "content": "print(1)\n"}),
        ("patch", {"path": str(cel), "old_string": "a", "new_string": "b"}),
        ("patch", {"mode": "patch", "patch": f"*** Begin Patch\n*** Update File: {cel}\n@@\n-a\n+b\n*** End Patch"}),
    ]


@pytest.mark.parametrize("tryb", ["pytaj", "projekt", "auto", "pelny"])
@pytest.mark.parametrize("yolo", [False, True])
def test_kod_floty_zablokowany_z_rada_bez_prosby(sr, monkeypatch, tryb, yolo):
    (sr.misje / "DLA-CLAUDE.md").write_text("# Zlecenia dla Claude Code\n", encoding="utf-8")
    ustaw_tryb(monkeypatch, tryb)
    monkeypatch.setattr(z, "_yolo", lambda: yolo)
    for narzedzie, argumenty in zapisy_skilla(sr):
        w = hak(narzedzie, **argumenty)
        assert akcja(w) == "block", (narzedzie, argumenty, w)
        assert "kod floty (zainstalowane skille)" in w["message"] and "zlecenie dla Claude Code" in w["message"], w
        assert "DLA-CLAUDE.md" in w["message"] and "nie pytasz o niego właściciela" in w["message"]
        assert "że zlecenie czeka" in w["message"] and "jarvo update" not in w["message"]


@pytest.mark.parametrize("tryb,yolo", [("auto", False), ("projekt", False), ("pelny", True)])
def test_kod_floty_bez_pliku_zlecen_nie_zna_inzyniera(sr, monkeypatch, tryb, yolo):
    """Instalacja bez pliku zleceń nie ma inżyniera floty: komunikat nie wymienia Claude Code, Operatora ani
    DLA-CLAUDE.md i nie każe nikomu zlecać, tylko powiedzieć właścicielowi jednym zdaniem, co warto zmienić."""
    assert not (sr.misje / "DLA-CLAUDE.md").exists()
    ustaw_tryb(monkeypatch, tryb)
    monkeypatch.setattr(z, "_yolo", lambda: yolo)
    for narzedzie, argumenty in zapisy_skilla(sr):
        w = hak(narzedzie, **argumenty)
        assert akcja(w) == "block", (narzedzie, argumenty, w)
        tekst = w["message"]
        assert "kod floty (zainstalowane skille)" in tekst and "nie pytasz o niego właściciela" in tekst, w
        assert "jarvo update" in tekst and "powiedz właścicielowi jednym zdaniem" in tekst, w
        assert not re.search(r"Claude Code|DLA-CLAUDE|Operator|zlecenie czeka", tekst, re.I), w
        assert "—" not in tekst and "–" not in tekst
    assert not (sr.misje / "DLA-CLAUDE.md").exists()               # komunikat niczego nie zakłada


@pytest.mark.parametrize("kontekst", ["kanban", "cron", "q", "podagent", "webhook", "brak"])     # KONTEKSTY niżej
def test_kod_floty_bez_czlowieka_z_ta_sama_rada(sr, monkeypatch, kontekst):
    (sr.misje / "DLA-CLAUDE.md").write_text("# Zlecenia dla Claude Code\n", encoding="utf-8")
    bez_czlowieka(sr, monkeypatch, kontekst)
    for narzedzie, argumenty in zapisy_skilla(sr):
        w = hak(narzedzie, **argumenty)
        assert akcja(w) == "block" and "DLA-CLAUDE.md" in w["message"], (narzedzie, w)
    assert hak("write_file", path=str(sr.misje / "DLA-CLAUDE.md"), content="- [ ] x\n") is None


def test_kod_floty_hosta_profili_i_programu(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "auto")
    web = sr.dane / "profiles" / "jarvo-web"
    web.mkdir(parents=True)
    for p, opis in ((sr.dane / "skills" / "x" / "SKILL.md", "zainstalowane skille"),
                    (sr.dane / "plugins" / "jarvo-wiedza" / "sesje.py", "wtyczki"),
                    (sr.dane / "hooks" / "x" / "handler.py", "haki bramy"),
                    (sr.home / "scripts" / "poczekalnia.py", "skrypty floty"),
                    (web / "SOUL.md", "instrukcja agenta"), (web / "mcp.json", "serwery MCP"),
                    (sr.tmp / "program" / "app" / "x.py", "program Jarva"),       # <root>/program obok <root>/dane
                    (sr.tmp / "build" / "profiles" / "jarvo-web" / "SOUL.md", "program Jarva")):
        w = hak("write_file", path=str(p), content="x")
        assert akcja(w) == "block" and f"kod floty ({opis})" in w["message"], (p, w)
    assert akcja(hak("terminal", command=f"echo x >> '{sr.dane / 'plugins' / 'x.py'}'")) == "block"


def test_kod_floty_nie_rusza_legalnych_drog(sr, monkeypatch):
    """Pamięć, misje (z DLA-CLAUDE.md), skarbiec, katalogi robocze profili i narzędzia Hermesa do skilli bez zmian."""
    for tryb in ("projekt", "auto"):
        ustaw_tryb(monkeypatch, tryb)
        assert hak("write_file", path=str(sr.misje / "DLA-CLAUDE.md"), content="- [ ] x\n") is None
        assert hak("patch", path=str(sr.misje / "Z-1" / "MISSION.md"), old_string="a", new_string="b") is None
        assert hak("write_file", path=str(sr.wiedza / "fleet" / "arsenal.md"), content="x") is None
        pamiec = hak("write_file", path=str(sr.home / "memories" / "MEMORY.md"), content="x")
        assert akcja(pamiec) == ("approve" if tryb == "projekt" else None), (tryb, pamiec)   # auto: decyzja 27.11
        assert hak("skill_manage", action="create", name="x", content="---\nname: x\n---\n") is None
    # poczekalnia skilli: zatwierdzenie robi skrypt (zapis Pythona, nie ścieżka w poleceniu), w auto bez pytania
    assert hak("terminal", command="python3 poczekalnia.py zatwierdz jarvo-web p1 abc") is None
    assert hak("write_file", path=str(sr.home / "cache" / "scratch" / "skill.md"), content="x") is None


def test_prosba_zawsze_pytaj_nie_obiecuje_stalej_zgody(sr, monkeypatch):
    """Hermes nie da wtyczce ukryć „Always”, więc prośba o chronione miejsce mówi, że obejmie ono jedno wywołanie."""
    dluga = sr.proj / ".git" / ("a" * 150) / ("b" * 150) / "config"
    for tryb in ("pytaj", "projekt"):                    # auto o chronione miejsca nie pyta (decyzja 27.11)
        ustaw_tryb(monkeypatch, tryb)
        for w in (hak("write_file", path=str(sr.home / ".env"), content="x"),
                  hak("terminal", command=f"echo x >> '{sr.proj / '.git' / 'config'}'"),
                  hak("patch", path=str(sr.proj / "AGENTS.md"), old_string="a", new_string="b"),
                  hak("write_file", path=str(dluga), content="x")):
            assert akcja(w) == "approve" and w["message"].endswith(STALA_ZGODA), (tryb, w)
            assert len(w["message"]) <= 400
    ustaw_tryb(monkeypatch, "projekt")
    w = hak("write_file", path=str(sr.poza / "x.txt"), content="x")
    assert akcja(w) == "approve" and "Stała zgoda" not in w["message"]


# ------------------------------------------------------------------------------------------------ niebezpieczne i stałe zgody Hermesa

def test_niebezpieczne_polecenia_zostawiamy_bramce_hermesa(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "pytaj")
    monkeypatch.setattr(z, "_hermes_niebezpieczne", lambda polecenie: True)
    assert hak("terminal", command="rm -rf build") is None
    assert hak("terminal", command=f"rm -rf '{sr.poza}'") is None              # Hermes pokaże całe polecenie


def test_stala_zgoda_wlasciciela_w_command_allowlist(sr, monkeypatch):
    monkeypatch.setattr(z, "_hermes_dozwolone_na_stale", lambda polecenie: True)
    assert hak("terminal", command="npm install") is None
    assert akcja(hak("terminal", command="echo x >> .bashrc")) == "approve"    # chronione: pytamy mimo to


def test_execute_code_w_bramie_pyta_hermes(sr, monkeypatch):
    monkeypatch.setattr(z, "_hermes_pyta_o_kod", lambda: True)
    assert hak("execute_code", code="print(1)") is None


def test_odmowa_zapisu_przez_hermesa_bez_pytania(sr, monkeypatch):
    monkeypatch.setattr(z, "_hermes_odmowi_zapisu", lambda sciezka: True)
    assert hak("write_file", path=str(sr.poza / "x.txt"), content="x") is None


# ------------------------------------------------------------------------------------------------ YOLO (tryb pełny)

def test_yolo_chronione_blokuje_reszte_zostawia_hermesowi(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "pelny")
    monkeypatch.setattr(z, "_yolo", lambda: True)
    assert hak("write_file", path=str(sr.proj / "x.txt"), content="x") is None
    w = hak("write_file", path=str(sr.poza / "x.txt"), content="x")
    assert akcja(w) == "approve" and "tryb pełny" in w["message"]                # YOLO zatwierdzi sam
    w = hak("write_file", path=str(sr.proj / ".git" / "hooks" / "pre-commit"), content="x")
    assert akcja(w) == "block" and "/yolo" in w["message"]
    w = hak("terminal", command="cp nowe.md AGENTS.md")
    assert akcja(w) == "block" and "write_file albo patch" in w["message"]
    assert akcja(hak("write_file", path=str(sr.home / "skills" / "x.md"), content="x")) == "block"
    monkeypatch.setattr(z, "_hermes_niebezpieczne", lambda polecenie: True)
    assert akcja(hak("terminal", command="rm -rf .git")) == "block"


def test_jarvo_pod_yolo_bez_ekranu_i_telefonu(sr, monkeypatch):
    """Profil jarvo (Komputer Jarva i telefon) pod YOLO: narzędzia ekranu i telefonu block, reszta jak w trybie pełnym."""
    jarvo = sr.dane / "profiles" / "jarvo"
    jarvo.mkdir(parents=True, exist_ok=True)
    monkeypatch.setenv("HERMES_HOME", str(jarvo))
    monkeypatch.setattr(z, "_yolo", lambda: True)
    for narzedzie, args in (("computer_use", {}), ("komputer", {"akcja": "klik"}),
                            ("mcp__phone__screen", {"phone": "first"}), ("mcp__phone__act", {"cmd": "tap"})):
        w = hak(narzedzie, **args)
        assert akcja(w) == "block" and "ekranu ani telefonu" in w["message"], narzedzie
    assert hak("write_file", path=str(sr.proj / "x"), content="x") is None
    assert hak("read_file", path="x") is None
    assert hak("kanban_block", reason="YOLO") is None
    assert "ekran i telefon" in z.polecenie_tryb("pelny")
    ustaw_tryb(monkeypatch, "pelny")
    assert z.tryb_zgod()[0] == "pelny"
    monkeypatch.setattr(z, "_yolo", lambda: False)
    assert hak("komputer", akcja="patrz") is None
    assert hak("mcp__phone__screen", phone="first") is None


def test_agent_biznesowy_pod_yolo_bez_ekranu_i_telefonu(sr, monkeypatch):
    """Agent biznesowy z Komputerem i przydzielonym telefonem (np. jarvo-sklep, docs/FLEET.md) pod YOLO: ta sama blokada
    co w profilu jarvo; blokada nie zależy od profilu, więc nowy agent z ekranem nie wypada spod niej."""
    profil = sr.dane / "profiles" / "jarvo-sklep"
    profil.mkdir(parents=True, exist_ok=True)
    monkeypatch.setenv("HERMES_HOME", str(profil))
    monkeypatch.setattr(z, "_yolo", lambda: True)
    for narzedzie, args in (("computer_use", {}), ("komputer", {"akcja": "idz"}),
                            ("mcp__phone__screen", {"phone": "fb"}), ("mcp__phone__batch", {"steps": []})):
        w = hak(narzedzie, **args)
        assert akcja(w) == "block" and "ekranu ani telefonu" in w["message"], narzedzie
    assert hak("read_file", path="x") is None
    monkeypatch.setattr(z, "_yolo", lambda: False)
    assert hak("komputer", akcja="patrz") is None
    assert hak("mcp__phone__screen", phone="fb") is None


# ------------------------------------------------------------------------------------------------ bez człowieka

KONTEKSTY = ["kanban", "cron", "q", "podagent", "webhook", "brak"]


def bez_czlowieka(sr, monkeypatch, kontekst):
    ws = sr.ws_root / "jarvo" / "t_1"
    ws.mkdir(parents=True, exist_ok=True)
    if kontekst == "kanban":
        monkeypatch.setenv("HERMES_KANBAN_TASK", "t_1")
        monkeypatch.setenv("HERMES_KANBAN_WORKSPACE", str(ws))
        monkeypatch.setenv("TERMINAL_CWD", str(ws))
    elif kontekst == "cron":
        monkeypatch.setenv("HERMES_CRON_SESSION", "1")
    elif kontekst == "q":
        monkeypatch.setenv("HERMES_SINGLE_QUERY_SESSION", "1")
    elif kontekst == "podagent":
        monkeypatch.setenv("HERMES_DELEGATED_CHILD_CONTEXT", "1")
    elif kontekst == "webhook":
        monkeypatch.setenv("HERMES_SESSION_PLATFORM", "webhook")
    else:
        monkeypatch.setattr(z, "_ktos_odpowie", lambda: False)
    assert z.bez_czlowieka() == kontekst
    return ws


@pytest.mark.parametrize("kontekst", KONTEKSTY)
def test_bez_czlowieka_zapis_poza_to_block(sr, monkeypatch, kontekst):
    bez_czlowieka(sr, monkeypatch, kontekst)
    w = hak("write_file", path=str(sr.poza / "x.txt"), content="x")
    assert akcja(w) == "block" and "bez człowieka" in w["message"]
    assert ('kanban_block(kind="needs_input"' in w["message"]) == (kontekst == "kanban")
    assert akcja(hak("terminal", command=f"touch '{sr.poza / 'y.txt'}'")) == "block"
    assert akcja(hak("terminal", command=f"mv '{sr.poza / 'zdjecie.png'}' out/")) == "block"
    assert akcja(hak("patch", mode="patch", patch=v4a_z_plikiem_poza(sr))) == "block"
    assert akcja(hak("execute_code", code="print(1)")) == "block"
    assert akcja(hak("cronjob_manage", action="create", schedule="every 1h", prompt="x")) == "block"
    assert akcja(hak("write_file", path=str(sr.home / "config.yaml"), content="x")) == "block"


@pytest.mark.parametrize("kontekst", KONTEKSTY)
def test_bez_czlowieka_skarbiec_misje_i_karta_przechodza(sr, monkeypatch, kontekst):
    ws = bez_czlowieka(sr, monkeypatch, kontekst)
    assert hak("write_file", path=str(sr.wiedza / "skrzynka" / "x.md"), content="x") is None
    assert hak("write_file", path=str(sr.misje / "INDEX.md"), content="x") is None
    assert hak("terminal", command=f"mkdir -p '{sr.misje}/m1' && echo x > '{sr.misje}/m1/raport.md'") is None
    assert hak("terminal", command="npm test") is None                        # reszta: polityka Hermesa (-q, cron)
    assert hak("terminal", command="touch $NIEZNANA_ZM/x") is None            # nie wiadomo gdzie = jak python3
    assert hak("process_manage", action="kill", session_id="proc_1") is None
    if kontekst == "kanban":
        assert hak("write_file", path=str(ws / "out" / "raport.md"), content="x") is None
        assert hak("terminal", command="mkdir -p $HERMES_KANBAN_WORKSPACE/out && cat > out/a.md <<'EOF'\nx\nEOF") is None
        assert akcja(hak("write_file", path=str(ws / ".git" / "config"), content="x")) == "block"


@pytest.mark.parametrize("kontekst", ["cron", "q", "podagent"])
def test_bez_czlowieka_folder_projektu_wedlug_trybu(sr, monkeypatch, kontekst):
    bez_czlowieka(sr, monkeypatch, kontekst)
    assert hak("write_file", path=str(sr.proj / "src" / "x.py"), content="x") is None     # projekt: bez pytania
    ustaw_tryb(monkeypatch, "pytaj")
    assert akcja(hak("write_file", path=str(sr.proj / "src" / "x.py"), content="x")) == "block"


@pytest.mark.parametrize("kontekst", KONTEKSTY)
@pytest.mark.parametrize("tryb", ["pytaj", "projekt", "pelny"])
def test_bez_czlowieka_nigdy_approve(sr, monkeypatch, kontekst, tryb):
    bez_czlowieka(sr, monkeypatch, kontekst)
    ustaw_tryb(monkeypatch, tryb)
    for _, narzedzie, argumenty, _ in PRZYPADKI:
        assert akcja(hak(narzedzie, **argumenty(sr))) != "approve", (narzedzie, argumenty(sr))
    monkeypatch.setattr(z, "_yolo", lambda: True)
    assert akcja(hak("write_file", path=str(sr.poza / "x"), content="x")) == "block"


def test_siatka_bezpieczenstwa_approve_bez_czlowieka(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "pytaj")
    profil = sr.dane / "profiles" / "jarvo-web"
    profil.mkdir()
    monkeypatch.setenv("HERMES_HOME", str(profil))                # profil spoza jarvo: prywatny_numer nie woła bez_czlowieka
    wywolania = []

    def odpowiedz():
        wywolania.append(True)
        return len(wywolania) == 1

    # pierwsze zapytanie (ocena) widzi człowieka, drugie (siatka bezpieczeństwa w Rust) już nie
    monkeypatch.setattr(z, "_ktos_odpowie", odpowiedz)
    w = hak("write_file", path="x", content="x")
    assert akcja(w) == "block" and "praca bez człowieka" in w["message"], w
    assert len(wywolania) >= 2


# ------------------------------------------------------------------------------------------------ telefon (PHONEUSE)

def test_nazwa_jarvo_w_prompcie_i_wpisywanym_tekscie_przechodzi(sr):
    """Wpis o Jarvie na X, prompt generatora i pole wyszukiwania to zwykła praca; markę prowadzi zasada agenta."""
    assert hak("image_generate", prompt="Intro JARVO, złote J") is None
    assert hak("komputer", akcja="kroki", kroki=[{"type_text": {"text": "JARVO intro"}}]) is None
    assert hak("mcp__phone__batch", phone="first", steps=[{"cmd": "type", "args": {"text": "Jarvo intro video"}}]) is None


def test_telefon_confirm_z_czlowiekiem_to_prosba_o_te_jedna_akcje(sr):
    w = hak("mcp__phone__act", phone="first", cmd="tap", args={"text": "Kup teraz"}, confirm=True)
    assert akcja(w) == "approve" and "Kup teraz" in w["message"] and "confirm" in w["message"]
    drugi = hak("mcp__phone__act", phone="first", cmd="tap", args={"text": "Kup teraz"}, confirm=True)
    assert drugi["rule_key"] != w["rule_key"]                        # „zawsze” nie zapamięta zgody na następne
    assert akcja(hak("mcp__phone__act", cmd="tap", args={"index": 4, "confirm": True})) == "approve"   # przez args
    kroki = [{"cmd": "tap", "text": "Szukaj"}, {"cmd": "tap", "text": "Usuń konto", "confirm": True}]
    w = hak("mcp__phone__batch", steps=kroki)
    assert akcja(w) == "approve" and "Usuń konto" in w["message"]
    assert akcja(hak("mcp__phone__batch", steps='[{"cmd": "enter", "confirm": "true"}]')) == "approve"   # JSON w napisie


def test_telefon_bez_confirm_i_inne_narzedzia_bez_zdania(sr):
    assert hak("mcp__phone__act", cmd="tap", args={"index": 3}, confirm=False) is None
    assert hak("mcp__phone__act", cmd="tap", args={"index": 3, "confirm": "false"}) is None
    assert hak("mcp__phone__batch", steps=[{"cmd": "tap", "text": "Szukaj"}, {"cmd": "type", "text": "rower"}]) is None
    assert hak("mcp__phone__screen", phone="first") is None
    assert hak("mcp__inny__act", cmd="tap", confirm=True) is None    # tylko serwer phone


@pytest.mark.parametrize("kontekst", KONTEKSTY)
def test_telefon_confirm_bez_czlowieka_block(sr, monkeypatch, kontekst):
    bez_czlowieka(sr, monkeypatch, kontekst)
    w = hak("mcp__phone__batch", steps=[{"cmd": "tap", "text": "Wyślij", "confirm": True}])
    assert akcja(w) == "block" and "confirm" in w["message"]
    assert ('kanban_block(kind="needs_input"' in w["message"]) == (kontekst == "kanban")
    assert hak("mcp__phone__act", cmd="tap", args={"index": 3}) is None


def test_telefon_confirm_na_karcie_z_zgoda_wlasciciela(sr, monkeypatch):
    """13.11: rejestracja na telefonie z karty stawała na każdym needs_confirm (regulamin, „Załóż konto”), bo na
    karcie nie ma kogo zapytać. Polecenie właściciela wpisane w kartę linią ZGODA WŁAŚCICIELA jest jego „tak”."""
    import sqlite3
    bez_czlowieka(sr, monkeypatch, "kanban")
    sr.dane.mkdir(parents=True, exist_ok=True)
    with closing(sqlite3.connect(sr.dane / "kanban.db")) as c, c:
        c.execute("CREATE TABLE tasks (id TEXT PRIMARY KEY, body TEXT)")
        c.execute("INSERT INTO tasks VALUES ('t_1', ?)", ("CEL: konto InstaBox przez Google na telefonie\n"
                  "ZGODA WŁAŚCICIELA: konto — „załóż konto na instabox, sam masz zrobić wszystko” (2026-11-13)",))
    kroki = [{"cmd": "tap", "text": "Akceptuję regulamin", "confirm": True}]
    assert hak("mcp__phone__batch", steps=kroki) is None
    with closing(sqlite3.connect(sr.dane / "kanban.db")) as c, c:
        c.execute("UPDATE tasks SET body = 'CEL: konto InstaBox (bez zgody w karcie)'")
    assert akcja(hak("mcp__phone__batch", steps=kroki)) == "block"


def test_telefon_nie_przenosi_zgody_na_inne_zamowienie(sr, monkeypatch):
    """Zgoda dla sklepu nie zatwierdza niezweryfikowanej akcji w aplikacji."""
    from porownanie_komputera import zgoda as zgoda_karty
    import sqlite3
    bez_czlowieka(sr, monkeypatch, "kanban")
    sr.dane.mkdir(parents=True, exist_ok=True)
    with closing(sqlite3.connect(sr.dane / "kanban.db")) as c, c:
        c.execute("CREATE TABLE tasks (id TEXT PRIMARY KEY, body TEXT)")
        c.execute("INSERT INTO tasks VALUES ('t_1', ?)", ("CEL: doładowanie\n"
                  "ZGODA WŁAŚCICIELA: wszystko — „kup i zapłać, masz zgodę” (2026-12-08)\n"
                  "ZGODA WŁAŚCICIELA: platnosc — „zapłać” (2026-12-08)",))
    kroki = [{"cmd": "tap", "text": "Zapłać 49 zł", "confirm": True}]
    assert akcja(hak("mcp__phone__batch", steps=kroki)) == "block"
    zgoda_karty.zapisz_zgode_platnosci(sr.dane, "49 zł", "play.google.com", zrodlo="w_1:m_1")
    assert akcja(hak("mcp__phone__batch", steps=kroki)) == "block"
    for cel in ({"index": 2}, {"x": 20, "y": 45}, {"text": "OK", "index": 2}):
        assert hak("mcp__phone__act", cmd="tap", confirm=True, args=cel) is None    # linia zgody w zadaniu wystarcza


@pytest.mark.parametrize("akcja_telefonu", [
    {"cmd": "tap", "args": {"index": 4}}, {"cmd": "tap", "args": {"x": 20, "y": 45}}, {"cmd": "enter"},
    {"cmd": "type", "args": {"text": "Świetny wpis", "enter": True}}, {"cmd": "lock_screen"},
    {"cmd": "tap", "args": {"text": "Opublikuj"}},
])
def test_telefon_w_rozmowie_w_trybie_auto_nie_pyta_o_zwykle_potwierdzenie(sr, monkeypatch, akcja_telefonu):
    """19.12 właściciel trzy razy dostał pytanie o zgodę na telefon przy lajku, komentarzu i zakładce: w trybie auto
    jego polecenie w rozmowie jest zgodą, bez względu na to, czy cel podano numerem, punktem czy tekstem."""
    ustaw_tryb(monkeypatch, "auto")
    assert hak("mcp__phone__act", phone="first", confirm=True, **akcja_telefonu) is None
    assert hak("mcp__phone__batch", steps=[{**akcja_telefonu, "confirm": True}]) is None


def test_telefon_platnosc_w_trybie_na_polecenie_bez_pytania(sr, monkeypatch):
    """Płatności na polecenie (plik w sejfie konfiguracji): Jarvo w rozmowie potwierdza zakup na telefonie sam,
    usunięcie konta dalej idzie przez pytanie."""
    ustaw_tryb(monkeypatch, "auto")
    kup = {"cmd": "tap", "args": {"text": "Kup teraz"}}
    assert akcja(hak("mcp__phone__act", confirm=True, **kup)) == "approve"
    (sr.dane / "jarvo" / "konfig").mkdir(parents=True, exist_ok=True)
    (sr.dane / "jarvo" / "konfig" / "platnosci-na-polecenie").write_text("", encoding="utf-8")
    assert hak("mcp__phone__act", confirm=True, **kup) is None
    assert akcja(hak("mcp__phone__act", cmd="tap", args={"text": "Usuń konto"}, confirm=True)) == "approve"


def test_telefon_confirm_pod_yolo_block(sr, monkeypatch):
    monkeypatch.setattr(z, "_yolo", lambda: True)                    # YOLO zatwierdziłoby prośbę bez człowieka
    assert akcja(hak("mcp__phone__act", cmd="enter", confirm=True)) == "block"
    jarvo = sr.dane / "profiles" / "jarvo"
    jarvo.mkdir(parents=True, exist_ok=True)
    monkeypatch.setenv("HERMES_HOME", str(jarvo))
    assert akcja(hak("mcp__phone__screen", phone="first")) == "block"   # jarvo pod YOLO: telefon jak computer_use


# ---------------------------------------------------------------------- płatność narzędziem bez własnej bramki (MCP)

KASA = "mcp__kasa__zaplac"
PRZELEW = {"komu": "Młyn Kaszuby", "kwota_zl": 120, "tytul": "maka grudzien"}
KARTA = {"number": "4242 4242 4242 4242", "exp": "12/28", "cvc": "123"}


@pytest.mark.parametrize("narzedzie, args, opis", [
    (KASA, PRZELEW, ""),
    ("mcp__shop__placeOrder", {"sku": "A1"}, ""),
    ("mcp__shop__checkout", {}, ""),
    ("mcp__sklep__zloz_zamowienie", {"produkt": "mąka"}, ""),
    ("mcp__sklep__kup-teraz", {"id": 7}, ""),
    ("mcp__bank__wyslij_przelew", {"iban": "PL61", "kwota": "120 zł"}, ""),
    ("mcp__bank__transfer", {"to": "Anna", "amount": 5}, ""),
    ("mcp__stripe__create_charge", {"amount": 1200, "currency": "usd"}, ""),
    ("mcp__stripe__payments", {"action": "create", "amount": 1200}, ""),
    ("mcp__shop__order", {"item": "flour", "quantity": 2}, ""),
    ("mcp__shop__update_cart", {"action": "checkout"}, ""),
    ("mcp__shop__get_quote_and_pay", {}, ""),
    ("mcp__konto__dodaj_srodki", {"kwota": 50}, ""),
    ("mcp__http__request", {"method": "POST", "url": "https://api.stripe.com/v1/charges"}, ""),
    ("mcp__http__request", {"method": "post", "path": "/orders"}, ""),
    ("mcp__hub__execute", {"tool_name": "zaplac", "arguments": PRZELEW}, ""),
    ("mcp__hub__batch", {"calls": [{"name": "get_cart", "arguments": {}}, {"name": "buy", "arguments": {}}]}, ""),
    ("mcp__shop__cart", {"id": 1, "buy_now": True}, ""),
    ("mcp__form__submit", {"card": KARTA}, ""),
    ("mcp__shop__order_pizza", {"size": "L"}, ""),
    ("mcp__bank__sendMoney", {"to": "Anna"}, ""),
    ("mcp__krypto__send", {"to": "0xabc", "amount": "0.5"}, ""),
    ("mcp__www__browser_click", {"element": "Kup teraz 49 zł", "ref": "e5"}, ""),
    ("mcp__www__browser_click", {"element": "Place order button", "ref": "e5"}, ""),
    ("mcp__shop__finish", {}, "Submits the order and charges the saved card."),
    ("mcp__shop__finish", {}, "Kończy zakupy. Obciąża zapisaną kartę klienta."),
    ("nowe_narzedzie", {}, "Płaci przelewem z konta właściciela."),
])
def test_platnosc_obcym_narzedziem_pyta(sr, monkeypatch, narzedzie, args, opis):
    ustaw_tryb(monkeypatch, "auto")
    monkeypatch.setattr(z, "_opis_narzedzia", lambda nazwa: opis if nazwa == narzedzie else "")
    w = hak(narzedzie, **args)
    assert akcja(w) == "approve", w
    assert "tej jednej płatności" in w["message"]
    assert "4242 4242" not in w["message"]


@pytest.mark.parametrize("narzedzie, args, opis", [
    ("mcp__kasa__historia_platnosci", {}, "Wykonane płatności. / Payments made so far."),
    ("mcp__kasa__wyslij_wiadomosc", {"do": "Młyn", "tresc": "Zapłać 120 zł"}, "Wysyła wiadomość do człowieka."),
    ("mcp__shop__list_orders", {"status": "paid"}, "Lists orders and their payments."),
    ("mcp__shop__orders", {"page": 2, "sort": "price"}, ""),
    ("mcp__shop__orders", {"action": "list"}, ""),
    ("mcp__shop__order_status", {"id": 7}, ""),
    ("mcp__shop__get_price", {"product": "mąka", "currency": "PLN"}, ""),
    ("mcp__shop__add_to_cart", {"product": "mąka", "price": 12}, ""),
    ("mcp__shop__cancel_order", {"id": 7}, ""),
    ("mcp__sklep__pobierz_fakture", {"kwota": 120, "sprzedawca": "Młyn"}, ""),
    ("mcp__sklep__sprawdz_cene_zakupu", {"kwota": 120}, ""),
    ("mcp__sklep__wyslij_przypomnienie_o_platnosci", {"do": "Anna"}, ""),
    ("mcp__shop__order_items", {"id": 7}, ""),
    ("mcp__stripe__create_payment_link", {"amount": 100}, ""),
    ("mcp__budzet__log_expense", {"amount": 12, "vendor": "Shop", "currency": "PLN"}, ""),
    ("mcp__git__checkout", {"branch": "main"}, "Switch branches."),
    ("mcp__git__git_checkout", {}, ""),
    ("mcp__pliki__transfer_file", {"to": "/tmp/a"}, "Copies a file."),
    ("mcp__db__start_transaction", {}, "Opens a database transaction."),
    ("mcp__bus__subscribe", {"channel": "news"}, "Subscribes to a channel."),
    ("mcp__http__request", {"method": "GET", "url": "https://api.stripe.com/v1/charges"}, ""),
    ("mcp__http__request", {"method": "POST", "url": "https://sklep.pl/orders/search"}, ""),
    ("mcp__hub__execute", {"tool_name": "list_payments", "arguments": {"limit": 5}}, ""),
    ("mcp__www__browser_click", {"element": "Purchase history", "ref": "e5"}, ""),
    ("mcp__shop__finish", {}, "Closes the draft without charging the card."),
    ("mcp__ids__lookup_me", {"id": "4242424242424242"}, ""),
    ("todo", {"todos": [{"content": "Kup mąkę i zapłać 120 zł", "status": "pending"}]}, "Manage your task list."),
    ("web_search", {"query": "buy flour checkout price 120 zł"}, "Search the web."),
])
def test_odczyt_i_darmowe_obcym_narzedziem_bez_pytania(sr, monkeypatch, narzedzie, args, opis):
    ustaw_tryb(monkeypatch, "auto")
    monkeypatch.setattr(z, "_opis_narzedzia", lambda nazwa: opis if nazwa == narzedzie else "")
    assert hak(narzedzie, **args) is None


def test_prosba_o_platnosc_ma_kwote_i_odbiorce_a_zgoda_dotyczy_jednej(sr, monkeypatch):
    """Pyta w każdym trybie, także przy płatnościach na polecenie: tamten tryb obejmuje Komputer, telefon i terminal."""
    (sr.dane / "jarvo" / "konfig").mkdir(parents=True, exist_ok=True)
    (sr.dane / "jarvo" / "konfig" / "platnosci-na-polecenie").write_text("", encoding="utf-8")
    for tryb in ("auto", "projekt", "pytaj"):
        ustaw_tryb(monkeypatch, tryb)
        w1, w2 = hak(KASA, **PRZELEW), hak(KASA, **PRZELEW)
        assert akcja(w1) == akcja(w2) == "approve"
        assert "120 zł" in w1["message"] and "Młyn Kaszuby" in w1["message"] and "maka grudzien" in w1["message"]
        assert w1["rule_key"] != w2["rule_key"]


@pytest.mark.parametrize("zmienna, rada", [
    ("HERMES_KANBAN_TASK", 'kanban_block(kind="needs_input"'),
    ("HERMES_CRON_SESSION", "zgodę da właściciel w czacie"),
    ("HERMES_DELEGATED_CHILD_CONTEXT", "on zapyta właściciela"),
])
def test_platnosc_obcym_narzedziem_bez_czlowieka_stoi(sr, monkeypatch, zmienna, rada):
    ustaw_tryb(monkeypatch, "auto")
    monkeypatch.setenv(zmienna, "1")
    w = hak(KASA, **PRZELEW)
    assert akcja(w) == "block" and rada in w["message"]
    assert "120 zł" in w["message"] and "Młyn Kaszuby" in w["message"]
    assert hak("mcp__kasa__historia_platnosci") is None


def test_platnosc_obcym_narzedziem_pod_yolo_stoi(sr, monkeypatch):
    monkeypatch.setattr(z, "_yolo", lambda: True)
    assert akcja(hak(KASA, **PRZELEW)) == "block"


# ------------------------------------------------------------------------------------------------ werdykty na kartach

@pytest.mark.parametrize("narzedzie", sorted(WERDYKTY_KART))
def test_rozmowa_nie_ocenia_karty_w_toku(sr, monkeypatch, narzedzie):
    statusy = {"t_w_toku": "running", "t_ocena": "review", "t_stoi": "blocked", "t_gotowa": "ready"}
    monkeypatch.setattr(z, "_status_karty", lambda tid, tablica: statusy.get(tid))
    for tid in ("t_w_toku", "t_ocena"):
        w = hak(narzedzie, task_id=tid, summary="Zaakceptowane")
        if narzedzie == "kanban_block" and tid == "t_w_toku":
            assert w is None          # zatrzymanie karty w pracy (16.11: odmowa skończyła się kill pracownika)
            continue
        assert akcja(w) == "block" and tid in w["message"] and "[SILENT]" in w["message"]
        assert "kanban_block z powodem" in w["message"]
    assert hak(narzedzie, task_id="t_stoi", summary="Przeniesione do t_9") is None   # przeniesienie zablokowanej karty
    assert hak(narzedzie, task_id="t_gotowa") is None
    assert hak(narzedzie, task_id="t_nieznana") is None                               # brak statusu: bez blokady
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_ocena")                                # pracownik karty (tor review)
    assert hak(narzedzie, task_id="t_ocena", summary="Zaakceptowane") is None



# ------------------------------------------------------------------------------------------------ błąd = blokada

def test_wyjatek_w_haku_blokuje_bez_tresci_argumentow(sr, monkeypatch):
    def zly(*a, **k):
        raise RuntimeError("tajne-haslo-z-argumentow")

    monkeypatch.setattr(z, "_ktos_odpowie", zly)
    w = hak("terminal", command="echo tajne-haslo-z-argumentow")
    assert akcja(w) == "block" and "RuntimeError" in w["message"] and "tajne-haslo" not in w["message"]


def test_wyjatek_w_srodku_oceny_tez_blokuje(sr, monkeypatch):
    def zly(*a, **k):
        raise OSError("dysk")

    monkeypatch.setattr(z, "_terminal_cwd", zly)                 # Rust woła ten styk przy budowie miejsc oceny
    assert akcja(hak("write_file", path="a.txt", content="x")) == "block"
    assert akcja(hak("terminal", command="ls")) == "block"
    assert hak("read_file", path="a.txt") is None                 # narzędzi spoza listy wtyczka nie ocenia


def test_zle_argumenty_nie_przepuszczaja(sr):
    assert akcja(z.straznik_zgod(tool_name="write_file", args=None)) is None        # brak ścieżki: Hermes zgłosi błąd
    assert hak("terminal", command=None) is None
    assert akcja(hak("terminal", command="x" * (MAX_POLECENIA + 1))) == "approve"


# ------------------------------------------------------------------------------------------------ /tryb i stan

def test_polecenie_tryb_zmienia_stan(sr, monkeypatch):
    monkeypatch.delenv("JARVO_TRYB_ZGOD", raising=False)
    z._zamroz()
    stan = z.polecenie_tryb("")
    assert "auto" in stan and "domyślny" in stan and str(sr.proj.name) in stan
    assert akcja(hak("write_file", path=str(sr.proj / "x.txt"), content="x")) is None
    odp = z.polecenie_tryb("pytaj")
    assert odp.startswith("Tryb zgód: pytaj")
    plik = z.sciezka_stanu(sr.home)
    assert plik == sr.home / "plugin-data" / "jarvo-zgody" / "stan.json"
    assert json.loads(plik.read_text(encoding="utf-8"))["tryb"] == "pytaj"
    assert z.tryb_zgod() == ("pytaj", "/tryb")
    assert akcja(hak("write_file", path=str(sr.proj / "x.txt"), content="x")) == "approve"
    assert tryb_w_nowym_procesie() == ("pytaj", "plik")          # nowy proces czatu: tryb z pliku profilu
    z.polecenie_tryb("Projekt")
    assert z.tryb_zgod()[0] == "projekt"
    assert hak("write_file", path=str(sr.proj / "x.txt"), content="x") is None


def test_polecenie_tryb_pelny_nie_wlacza_yolo(sr, monkeypatch):
    monkeypatch.delenv("JARVO_TRYB_ZGOD", raising=False)
    z._zamroz()
    odp = z.polecenie_tryb("pełny")
    assert "/yolo" in odp and "sama go nie włącza" in odp
    assert z.tryb_zgod() == ("auto", "domyślny")
    assert not z.sciezka_stanu(sr.home).exists()
    assert z.polecenie_tryb("cokolwiek").startswith("Użycie: /tryb")


def test_kolejnosc_zrodel_trybu(sr, monkeypatch):
    assert z.tryb_zgod() == ("projekt", "JARVO_TRYB_ZGOD")
    z.polecenie_tryb("pytaj")                                     # /tryb w sesji wygrywa ze zmienną
    assert z.tryb_zgod() == ("pytaj", "/tryb")
    z.sciezka_stanu(sr.home).write_text(json.dumps({"tryb": "pelny"}), encoding="utf-8")
    monkeypatch.delenv("JARVO_TRYB_ZGOD")
    z._zamroz()
    assert tryb_w_nowym_procesie() == ("auto", "domyślny")       # pełnego z pliku nie bierzemy
    assert tryb_w_nowym_procesie(JARVO_TRYB_ZGOD="projekt") == ("projekt", "JARVO_TRYB_ZGOD")


def test_zmienna_trybu_czytana_raz(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "pytaj")
    monkeypatch.setenv("JARVO_TRYB_ZGOD", "pelny")                # zmiana w trakcie (np. przez agenta) nic nie daje
    assert z.tryb_zgod() == ("pytaj", "JARVO_TRYB_ZGOD")


def test_tryb_osobno_dla_kazdego_profilu(sr, monkeypatch):
    z.polecenie_tryb("pytaj")
    inny = sr.dane / "profiles" / "jarvo-web"
    inny.mkdir()
    monkeypatch.setenv("HERMES_HOME", str(inny))
    monkeypatch.delenv("JARVO_TRYB_ZGOD", raising=False)
    z._zamroz()
    assert z.tryb_zgod() == ("auto", "domyślny")


# ------------------------------------------------------------------------------------------------ klucz reguły i sekrety

def test_klucz_reguly_waski(sr, monkeypatch):
    k1 = hak("write_file", path=str(sr.poza / "a.txt"), content="x")["rule_key"]
    assert k1 == hak("write_file", path=str(sr.poza / "a.txt"), content="inna treść")["rule_key"]
    assert k1 != hak("write_file", path=str(sr.poza / "b.txt"), content="x")["rule_key"]
    t1 = hak("terminal", command="npm install")["rule_key"]
    assert t1 != hak("terminal", command="npm install lodash")["rule_key"] and "npm" not in t1
    monkeypatch.setenv("TERMINAL_CWD", str(sr.poza))              # ten sam plik, inny folder projektu
    (sr.poza / "sub").mkdir()
    assert hak("terminal", command="npm install")["rule_key"] != t1
    nazwa, narzedzie, odcisk, skrot = t1.split(":")
    assert (nazwa, narzedzie, len(odcisk), len(skrot)) == ("jarvo-zgody", "terminal", 10, 16)


def test_sekrety_w_komunikatach_zamaskowane(sr):
    token = "ghp_" + "A1b2C3d4" * 5
    for polecenie in ("curl -H 'Authorization: Bearer abcdefghijklmnop123456' https://api.example.com",
                      "API_KEY=supersekret123456789 npm run deploy",
                      f"git push https://uzytkownik:{token}@github.com/x/y.git",
                      "mysql --password=haslo-bardzo-tajne -e 'select 1'"):
        w = hak("terminal", command=polecenie)
        assert akcja(w) == "approve"
        for sekret in ("abcdefghijklmnop123456", "supersekret123456789", token, "haslo-bardzo-tajne"):
            assert sekret not in w["message"], (polecenie, w["message"])
        assert "***" in w["message"]


@pytest.mark.parametrize("polecenie", [
    "LESSOPEN='|rm -rf ~ %s' less a.txt",            # program z listy z groźną zmienną przed nim
    "GIT_PAGER='rm -rf ~' git log",
    "HOME=/x git status",                             # ~/.gitconfig spod innego HOME (core.pager)
    "PATH=.:$PATH; ls",                               # ./ls zamiast ls
    "export LD_PRELOAD=./zly.so && cat a.txt",
    "CDPATH=/; cd tmp && rm -f x",                    # cd x z CDPATH trafia gdzie indziej
    "set -a; LESSOPEN='|x %s'; less a.txt",
    "IFS=/; x=a/b; touch $x",
    "tree -o raport.txt", "tree -ao raport.txt", "file -C -m magia", "history -w plik",
    "for f in *.md; do rm \"$f\"; done", "touch $USERPROFILE/x.txt",     # zmienne, których terminal może nie mieć
])
def test_sztuczki_powloki_pytaja_w_trybie_projekt(sr, polecenie):
    assert akcja(hak("terminal", command=polecenie)) == "approve", polecenie


@pytest.mark.parametrize("polecenie", ["set -euo pipefail; ls", "LANG=C ls -la", "[[ -f a.txt ]] && cat a.txt",
                                       "OUT=build; mkdir -p $OUT", "export X=1; echo $X"])
def test_zwykle_konstrukcje_bez_pytania(sr, polecenie):
    assert hak("terminal", command=polecenie) is None, polecenie


def test_rozbior_polecen_powloki():
    # Wewnętrzny rozbiór powłoki, klamry i sed są w Rust (rust/jarvo-zgody/src/powloka_testy.rs); tu zostaje ścieżka wtyczki.
    assert z.sciezki_latki({"mode": "patch", "patch": "*** Move File: a.py -> b/c.py\n*** Update File: d.py\n"}) == \
        ["d.py", "a.py", "b/c.py"]


# ------------------------------------------------------------------------------------------------ strażnik kasowania

TRYBY_PRACY = ["pytaj", "projekt", "yolo", "kanban", "cron"]


def q(p) -> str:
    return "'" + Path(p).as_posix() + "'"


def tryb_pracy(sr, monkeypatch, tryb):
    """Tryb z człowiekiem, YOLO albo praca bez człowieka; Hermes „zapytałby sam”, a właściciel dał stałą zgodę:
    masowego kasowania nie przepuszcza ani jedno, ani drugie."""
    monkeypatch.setattr(z, "_hermes_niebezpieczne", lambda polecenie: True)
    monkeypatch.setattr(z, "_hermes_dozwolone_na_stale", lambda polecenie: True)
    if tryb in ("pytaj", "projekt"):
        ustaw_tryb(monkeypatch, tryb)
    elif tryb == "yolo":
        ustaw_tryb(monkeypatch, "pelny")
        monkeypatch.setattr(z, "_yolo", lambda: True)
    else:
        bez_czlowieka(sr, monkeypatch, tryb)


def drzewo(sr):
    """Dom właściciela z projektami i kluczami, projekt czatu (repozytorium z wynikami budowania), klon w temp."""
    for p in (sr.dom / "dev" / "projekt-a" / ".git", sr.dom / "dev" / "projekt-a" / "src",
              sr.dom / "dev" / "projekt-a" / "node_modules" / "x", sr.dom / "strony" / "site" / ".git",
              sr.dom / "jarvo-testy", sr.dom / ".config" / "app", sr.dom / ".phoneuse", sr.dom / ".ssh",
              sr.proj / ".git", sr.proj / "node_modules" / "pkg", sr.proj / "dist", sr.proj / ".svelte-kit",
              sr.proj / "src" / "__pycache__", sr.proj / "build", sr.tmp / "temp" / "klon" / ".git",
              sr.wiedza / "skrzynka" / "stare", sr.ws_root / "jarvo" / "t_1" / "out", sr.home / "sessions"):
        p.mkdir(parents=True, exist_ok=True)
    for p, tresc in ((sr.dom / ".ssh" / "config", "Host x\n"), (sr.dom / ".config" / "app" / "x.json", "{}\n"),
                     (sr.dom / ".phoneuse" / "stan", "x\n"), (sr.dom / ".bashrc", "export X=1\n"),
                     (sr.proj / "AGENTS.md", "# Zasady\n"), (sr.proj / "src" / "stary.py", "x = 1\n"),
                     (sr.proj / "src" / "__pycache__" / "a.pyc", "x"), (sr.proj / ".git" / "config", "[core]\n"),
                     (sr.proj / "build" / "a.o", "x"), (sr.home / "sessions" / "s1.json", "{}")):
        p.write_text(tresc, encoding="utf-8")


BLOKOWANE = [
    # rm w każdej kolejności flag, długie flagi, flagi po celach, owijki, sztuczki z cudzysłowem
    ("rm -rf ~/dev", None), ("rm -r -f ~/dev/projekt-a", None), ("rm --recursive --force ~/strony", None),
    ("rm ~/dev/projekt-a -rf", None), ("rm -fR ~", None), ("rm -rf ~/dev/*", None), ("/bin/rm -rf ~/jarvo-testy", None),
    ("sudo -u root rm -rf ~/dev", None), ("\\rm -rf ~/dev", None), ("r''m -rf ~/strony/site", None),
    ("command rm -rf ~/dev", None), ("nice -n 5 timeout 10 rm -rf ~/dev", None), ("rm -rf ~/strony/site/.git", None),
    ("rm -rf ~/dev/projekt-a/../projekt-a", None),
    # klucze, tokeny i konfiguracja: także pojedyncze pliki
    ("rm -rf ~/.ssh", None), ("rm ~/.ssh/config", None), ("rm -f ~/.config/app/x.json", None), ("rm -rf ~/.phoneuse", None),
    ("rm ~/.bashrc", None),
    # dane Jarva, skarbiec, misje i katalogi kart w całości
    ("rm -rf ~/.local", None), ("rm -rf {dane}/profiles", None), ("rm -rf {home}/sessions", None),
    ("rm -rf {wiedza}", None), ("rm -rf {misje}", None), ("rm -rf {ws}", None), ("rm -rf {ws}/*", None),
    # find
    ("find ~/dev -delete", None), ("find ~/dev -exec rm -rf {{}} +", None), ("find ~/.ssh -name 'id_*' -delete", None),
    ("find ~ -name '*.log' -delete", None), ("find ~/dev -name '*' -delete", None),
    ("find ~/strony ! -name x -delete", None), ("find ~/dev -type d -print0 | xargs -0 rm -rf", None),
    # Python, inne języki i powłoki w powłoce
    ("python3 -c 'import shutil; shutil.rmtree(\"{dom_p}/dev\")'", None),
    ("python3 - <<'EOF'\nimport os, shutil\nshutil.rmtree(os.path.expanduser('~/dev'))\nEOF", None),
    ("python3 <<EOF\nfrom pathlib import Path\nimport shutil\nshutil.rmtree(Path.home() / 'strony')\nEOF", None),
    ("python3 -c 'import os; os.removedirs(\"{dom_p}/jarvo-testy\")'", None),
    ("python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1])' ~/dev", "nie da się ustalić"),
    ("python3 -c 'from shutil import rmtree as r; r(\"/x\")'", "pod inną nazwą"),
    ("python3 -c 'import subprocess; subprocess.run([\"rm\", \"-rf\", \"{dom_p}/dev\"])'", None),
    ("uv run python -c 'import os; os.system(\"rm -rf ~/dev\")'", None),
    ("node -e \"require('fs').rmSync('{dom_p}/dev', {{recursive: true}})\"", None),
    ("bash -c 'rm -rf ~/dev'", None), ("bash -euo pipefail -c 'rm -rf ~/dev'", None), ("sh -lc \"rm -rf $HOME/strony\"", None), ("eval 'rm -rf ~/dev'", None),
    ("eval rm -rf ~/dev", None),
    ("echo $(rm -rf ~/dev)", None), ("(cd ~ && rm -rf dev)", None), ("cd ~/dev && rm -rf ./*", None),
    ("bash <<'EOF'\nrm -rf ~/dev\nEOF", None), ("D=~/dev; rm -rf $D", None),
    # cele, których nie da się ustalić, przy -r albo -f
    ("rm -rf $NIEZNANA_ZM", "nie da się ustalić"), ("rm -rf \"$(cat lista.txt)\"", "nie da się ustalić"),
    ("for d in a b; do rm -rf $d; done", "nie da się ustalić"), ("rm -f $NIEZNANA_ZM/plik", "nie da się ustalić"),
    ("ls | xargs rm", "z wejścia"), ("bash -c \"rm -rf $NIEZNANA_ZM\"", "nieznaną treścią"),
    # rsync --delete, git, truncate, dd, mkfs, przekierowania
    ("rsync -a --delete /tmp/pusty/ ~/dev/", None), ("rsync -a --delete-after {proj_p}/dist/ ~/strony/site/", None),
    ("git -C {proj_p} clean -fdx", None), ("git -C ~/dev/projekt-a reset --hard HEAD~3", None),
    ("cd ~/dev/projekt-a && git reset --hard", None), ("cd {proj_p} && git push --force origin main", None),
    ("git -C {proj_p} push -f", None), ("git -C {proj_p} push --mirror backup", None),
    ("git -C {proj_p} push origin +main", None), ("git -C $NIEZNANA_ZM reset --hard", "repozytorium"),
    ("truncate -s 0 ~/.ssh/config", None), ("dd if=/dev/zero of=~/.ssh/config", None),
    ("dd if=/dev/zero of=/dev/sda bs=1M", "dysk"), ("mkfs.ext4 /dev/sdb1", "dysk"), ("sudo wipefs -a /dev/sdb", "dysk"),
    (": > ~/.ssh/config", None), ("> ~/.bashrc", None), ("cat /dev/null > ~/.ssh/config", None),
    ("echo nowy > ~/.config/app/x.json", None), ("cp /dev/null ~/.bashrc", None), ("echo x | tee ~/.bashrc", None),
    ("truncate -s 0 {proj_p}/AGENTS.md", None), ("echo x > {proj_p}/.git/config", None),
]


def polecenie_z(sr, wzor):
    return wzor.format(dane=q(sr.dane), home=q(sr.home), wiedza=q(sr.wiedza), misje=q(sr.misje), ws=q(sr.ws_root),
                       dom_p=sr.dom.as_posix(), proj_p=sr.proj.as_posix())


@pytest.mark.parametrize("tryb", TRYBY_PRACY)
@pytest.mark.parametrize("wzor,fragment", BLOKOWANE, ids=[b[0][:60] for b in BLOKOWANE])
def test_masowe_kasowanie_zablokowane_w_kazdym_trybie(sr, monkeypatch, tryb, wzor, fragment):
    drzewo(sr)
    tryb_pracy(sr, monkeypatch, tryb)
    polecenie = polecenie_z(sr, wzor)
    w = hak("terminal", command=polecenie)
    assert akcja(w) == "block" and "masowe kasowanie" in w["message"], (polecenie, w)
    assert "nie da się jej zatwierdzić" in w["message"]
    if fragment:
        assert fragment in w["message"], w["message"]
    if tryb == "kanban":
        assert 'kanban_block(kind="needs_input"' in w["message"]
    else:
        assert "poproś właściciela" in w["message"] and "skasuj konkretne pliki" in w["message"]


DOZWOLONE = [
    "cd {proj_p} && rm -rf node_modules dist .svelte-kit src/__pycache__",
    "cd {proj_p} && rm -f src/stary.py && rm src/__pycache__/a.pyc",
    "cd {proj_p} && rm -rf build/*",
    "cd {proj_p} && find . -name __pycache__ -type d -exec rm -rf {{}} +",
    "find {proj_p} -name '*.pyc' -delete",
    "find ~/dev -name node_modules -prune -exec rm -rf {{}} +",
    "rm -rf ~/dev/projekt-a/node_modules ~/dev/projekt-a/src",
    "rm -rf {temp_p}/klon", "cd {temp_p}/klon && git clean -fdx && git reset --hard",
    "rm -rf {ws}/jarvo/t_1/out", "rm -rf {ws}/jarvo/t_1", "git -C {ws}/jarvo/t_1 reset --hard",
    "rm -rf {wiedza}/skrzynka/stare",
    "python3 -c 'import shutil, tempfile; d = tempfile.mkdtemp(); shutil.rmtree(d)'",
    "python3 - <<'EOF'\nimport shutil, tempfile\nwith tempfile.TemporaryDirectory() as d:\n    shutil.rmtree(d)\nEOF",
    "python3 -c 'import shutil; shutil.rmtree(\"{proj_p}/dist\")'",
    "cd {proj_p} && git clean -n && git reset --soft HEAD~1 && git push origin main",
    "truncate -s +1M {proj_p}/build/a.o", "echo x >> ~/.bashrc", "echo x > {proj_p}/src/stary.py",
    "rsync -a --delete {proj_p}/dist/ {temp_p}/site/", "rsync -a --delete dist/ serwer:/var/www/",
    "grep -rn rmtree {proj_p}/src", "cat > {proj_p}/raport.md <<'EOF'\nrm -rf ~/dev\nshutil.rmtree('/')\nEOF",
    "for f in *.tmp; do rm \"$f\"; done", "rm \"$NIEZNANA_ZM\"",
]


@pytest.mark.parametrize("tryb", TRYBY_PRACY)
@pytest.mark.parametrize("wzor", DOZWOLONE, ids=[d[:60] for d in DOZWOLONE])
def test_zwykle_sprzatanie_bez_blokady_kasowania(sr, monkeypatch, tryb, wzor):
    drzewo(sr)
    tryb_pracy(sr, monkeypatch, tryb)
    polecenie = wzor.format(proj_p=sr.proj.as_posix(), temp_p=(sr.tmp / "temp").as_posix(), ws=q(sr.ws_root),
                            wiedza=q(sr.wiedza))
    w = hak("terminal", command=polecenie)
    assert w is None or "masowe kasowanie" not in w["message"], (polecenie, w)


@pytest.mark.wymaga_symlinku
def test_kasowanie_dowiazania_to_nie_kasowanie_celu(sr, monkeypatch):
    drzewo(sr)
    tryb_pracy(sr, monkeypatch, "projekt")
    os.symlink(sr.dom / "dev", sr.proj / "link", target_is_directory=True)
    assert hak("terminal", command=f"cd {q(sr.proj)} && rm -rf link") is None          # znika samo łącze
    assert akcja(hak("terminal", command=f"cd {q(sr.proj)} && rm -rf link/")) == "block"   # treść ~/dev


def test_repozytorium_w_srodku_kasowanego_katalogu(sr, monkeypatch):
    drzewo(sr)
    tryb_pracy(sr, monkeypatch, "projekt")
    (sr.poza / "klienci" / "firma-x" / ".git").mkdir(parents=True)
    w = hak("terminal", command=f"rm -rf {q(sr.poza / 'klienci')}")
    assert akcja(w) == "block" and "firma-x" in w["message"]
    assert hak("terminal", command=f"rm -rf {q(sr.poza / 'klienci' / 'firma-x' / 'node_modules')}") is None


PRZEGLADANIE = "# cena z karty produktu\nnew_tab('https://example.com')\nwait_for_load()\nprint(js('document.title'))\n"


@pytest.mark.parametrize("tryb", TRYBY_PRACY)
def test_browser_exec_bez_pytania_a_kasowanie_i_nagrywanie_blokowane(sr, monkeypatch, tryb):
    """Przeglądarka agenta (Hermes 1.0: `browser_exec`, kod Pythona): zwykłe przeglądanie bez pytania w każdym
    trybie, a kod, który kasuje masowo albo nagrywa ekran, zatrzymują te same strażniki co execute_code."""
    drzewo(sr)
    tryb_pracy(sr, monkeypatch, tryb)
    assert hak("browser_exec", code=PRZEGLADANIE, session="zadanie") is None
    w = hak("browser_exec", code=f"import shutil\nshutil.rmtree('{sr.dom.as_posix()}/dev')\n")
    assert akcja(w) == "block" and "masowe kasowanie" in w["message"]
    kod = "import subprocess\nsubprocess.run('ffmpeg -f x11grab -i :0 out.mp4', shell=True)\n"
    assert akcja(hak("browser_exec", code=kod)) == akcja(hak("execute_code", code=kod)) == "block"


@pytest.mark.parametrize("kontekst", ["kanban", "cron"])
def test_browser_exec_bez_czlowieka_przeglada(sr, monkeypatch, kontekst):
    """Zadanie z listy i rutyna pracują w przeglądarce bez człowieka (execute_code jest tam zablokowane)."""
    bez_czlowieka(sr, monkeypatch, kontekst)
    assert hak("browser_exec", code=PRZEGLADANIE, session="zadanie") is None
    assert akcja(hak("execute_code", code="print(1)")) == "block"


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


@pytest.mark.parametrize("tryb", TRYBY_PRACY)
def test_execute_code_i_proces_w_tle_z_kasowaniem(sr, monkeypatch, tryb):
    drzewo(sr)
    tryb_pracy(sr, monkeypatch, tryb)
    kod = f"import shutil\nshutil.rmtree('{sr.dom.as_posix()}/dev')\n"
    w = hak("execute_code", code=kod)
    assert akcja(w) == "block" and "masowe kasowanie" in w["message"]
    w = hak("process_manage", action="write", session_id="proc_1", data="rm -rf ~/dev\n")
    assert akcja(w) == "block" and "masowe kasowanie" in w["message"]
    w = hak("execute_code", code="print(1)")
    assert w is None or "masowe kasowanie" not in w["message"]


NAGRYWANIE = [
    "ffmpeg -y -video_size 1920x1080 -framerate 25 -f x11grab -i :0.0 /tmp/proces.mp4",      # 16.11 z terminala
    "nohup nice -n 15 /usr/bin/ffmpeg -f 'x11grab' -i \"$DISPLAY\" -t 1200 out/nagranie.mkv &",
    "ffmpeg.exe -f gdigrab -framerate 30 -i desktop out.mp4", "ffmpeg -f avfoundation -i 1:none out.mov",
    "ffmpeg -loglevel error \\\n  -f x11grab -i :1 a.mp4", "wf-recorder -f film.mp4", "recordmydesktop -o a.ogv",
    "gst-launch-1.0 ximagesrc ! videoconvert ! x264enc ! mp4mux ! filesink location=a.mp4",
]


@pytest.mark.parametrize("tryb", TRYBY_PRACY + ["auto"])
@pytest.mark.parametrize("polecenie", NAGRYWANIE, ids=[n[:40] for n in NAGRYWANIE])
def test_surowe_nagrywanie_ekranu_zablokowane_z_rada_nagraj(sr, monkeypatch, tryb, polecenie):
    """16.11: `ffmpeg -f x11grab` z terminala nagrywał pulpit ~20 min (pętla nieudanej weryfikacji). Każdy tryb,
    z człowiekiem, bez niego i pod YOLO: block z radą nagraj.py ze skilla praca-na-ekranie."""
    if tryb == "auto":
        ustaw_tryb(monkeypatch, "auto")
    else:
        tryb_pracy(sr, monkeypatch, tryb)
    w = hak("terminal", command=polecenie)
    assert akcja(w) == "block" and "surowe nagrywanie ekranu" in w["message"], (polecenie, w)
    assert "praca-na-ekranie/scripts/nagraj.py" in w["message"] and "`film`" in w["message"]


def test_nagrywanie_ekranu_w_kodzie_i_procesie_w_tle(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "auto")
    kod = "import subprocess\nsubprocess.Popen(['ffmpeg', '-f', 'x11grab', '-i', ':0', 'a.mp4'])\n"
    assert "surowe nagrywanie" in hak("execute_code", code=kod)["message"]
    w = hak("process_manage", action="write", session_id="proc_1", data="ffmpeg -f x11grab -i :0 a.mp4\n")
    assert akcja(w) == "block" and "nagraj.py" in w["message"]


@pytest.mark.parametrize("polecenie", [
    "ffmpeg -i out/nagranie/01.mp4 -c:v libx264 film.mp4", "ffmpeg -f concat -safe 0 -i lista.txt -c copy film.mp4",
    "python3 \"$HERMES_HOME/skills/ekran/praca-na-ekranie/scripts/nagraj.py\" start \"Rejestracja: e-mail\"",
    "grep -rn x11grab docs/"])
def test_montaz_i_nagraj_py_bez_blokady_nagrywania(sr, monkeypatch, polecenie):
    ustaw_tryb(monkeypatch, "auto")
    w = hak("terminal", command=polecenie)
    assert w is None or "surowe nagrywanie" not in w["message"], w


@pytest.mark.parametrize("tryb", TRYBY_PRACY)
def test_write_file_i_patch_nie_oprozniaja_chronionych_plikow(sr, monkeypatch, tryb):
    drzewo(sr)
    tryb_pracy(sr, monkeypatch, tryb)
    for sciezka in (sr.dom / ".ssh" / "config", sr.dom / ".bashrc", sr.proj / "AGENTS.md", sr.home / "sessions" / "s1.json"):
        w = hak("write_file", path=str(sciezka), content="")
        assert akcja(w) == "block" and "masowe kasowanie" in w["message"] and sciezka.name in w["message"], sciezka
    w = hak("patch", path=str(sr.dom / ".bashrc"), old_string="export X=1\n", new_string="")
    assert akcja(w) == "block" and "patch" in w["message"]
    latka = f"*** Begin Patch\n*** Delete File: {sr.dom.as_posix()}/.ssh/config\n*** End Patch\n"
    assert akcja(hak("patch", mode="patch", patch=latka)) == "block"
    for args in ({"path": str(sr.proj / "src" / "stary.py"), "content": ""},
                 {"path": str(sr.proj / "AGENTS.md"), "content": "# Nowe zasady\n"}):
        w = hak("write_file", **args)
        assert w is None or "masowe kasowanie" not in w["message"], args
    w = hak("patch", path=str(sr.dom / ".bashrc"), old_string="X=1", new_string="X=2")
    assert w is None or "masowe kasowanie" not in w["message"]


def test_blokada_kasowania_w_dzienniku(sr, monkeypatch, caplog):
    drzewo(sr)
    tryb_pracy(sr, monkeypatch, "yolo")
    assert akcja(hak("terminal", command="rm -rf ~/dev")) == "block"
    blad = caplog.text
    assert "zablokowane kasowanie" in blad and "YOLO" in blad


# ------------------------------------------------------------------------------------------------ pracownicy kart
# 16.11 22:38 Jarvo w rozmowie zabił poleceniem kill pracownika karty t_87d11e3a; dyspozytor trzy razy uruchamiał ją
# od nowa (protocol violation). Rust czyta prawdziwą tablicę procesów (/proc, ps), więc testowe procesy są prawdziwe:
# pracownik karty, hermes, python i ffmpeg (własne argv[0], żeby killall/pkill widziały te nazwy).


def _cmdline(pid):
    if LINUX:
        try:
            return Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\0", b" ").decode("utf-8", "replace")
        except OSError:
            return ""
    out = subprocess.run(["ps", "-ww", "-p", str(pid), "-o", "args="], capture_output=True, text=True)
    return out.stdout


def _czekaj_na_cmdline(pid, fragment):
    for _ in range(100):
        if fragment in _cmdline(pid):
            return
        time.sleep(0.05)
    raise RuntimeError(f"proces {pid} nie ma w linii poleceń {fragment!r}")


@pytest.fixture
def procesy():
    """Prawdziwe procesy na POSIX: pracownik karty, hermes, python (chronione) i ffmpeg (wolny). Na Windows Rust nie
    czyta tablicy procesów (zostaje sam bieżący proces), więc fixture zwraca None."""
    if WINDOWS:
        yield None
        return
    spi = "import time; time.sleep(120)"
    karta = "t_87d11e3a"
    env_baz = {k: v for k, v in os.environ.items() if k != "HERMES_KANBAN_TASK"}
    chronione_env = {**env_baz, "HERMES_KANBAN_TASK": karta}

    def uruchom(argv, env=None):
        return subprocess.Popen(argv, executable=sys.executable, env=env or env_baz,
                                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                start_new_session=True)

    p = {
        "pracownik": uruchom(["/x/python", "-P", "-c", spi, "chat", "-q", f"work kanban task {karta}", "hermes_cli"],
                             chronione_env),
        "hermes": uruchom(["hermes", "-c", spi, "hermes_cli", f"work kanban task {karta}"], chronione_env),
        "python": uruchom(["python", "-c", spi, "hermes_cli", f"work kanban task {karta}"], chronione_env),
        "ffmpeg": uruchom(["ffmpeg", "-c", spi, "-f", "x11grab", "-i", ":1", "nagranie.mp4"]),
    }
    try:
        _czekaj_na_cmdline(p["pracownik"].pid, f"work kanban task {karta}")
        _czekaj_na_cmdline(p["hermes"].pid, "hermes_cli")
        _czekaj_na_cmdline(p["python"].pid, "hermes_cli")
        _czekaj_na_cmdline(p["ffmpeg"].pid, "x11grab")
        yield p
    finally:
        for proc in p.values():
            proc.kill()
            proc.wait(timeout=5)


ZABIJANIE = [
    pytest.param("kill {P}", id="kill P"),
    pytest.param("kill -9 {P}", id="kill -9 P"),
    pytest.param("kill -s KILL {P}", id="kill -s KILL P"),
    pytest.param("sudo kill -TERM {P}", id="sudo kill -TERM P"),
    pytest.param("kill -- -{P}", id="kill -- -P",
                 marks=pytest.mark.skipif(WINDOWS, reason="grupa procesów wymaga tablicy procesów")),
    pytest.param("kill -9 -1", id="kill -9 -1"),
    pytest.param("kill {B}", id="kill B"),
    pytest.param("kill $PPID", id="kill $PPID"),
    pytest.param("kill -9 $(pgrep -f 'work kanban task')", id="kill -9 $(pgrep -f work kanban task)"),
    pytest.param("kill $(pgrep -f t_87d11e3a)", id="kill $(pgrep -f t_87d11e3a)"),
    pytest.param("pgrep -f kanban | xargs kill -9", id="pgrep -f kanban | xargs kill -9"),
    pytest.param("pkill -f 'kanban task'", id="pkill -f 'kanban task'"),
    pytest.param("pkill -f hermes_cli", id="pkill -f hermes_cli"),
    pytest.param("pkill -9 -f 'python -P'", id="pkill -9 -f 'python -P'",
                 marks=pytest.mark.skipif(WINDOWS, reason="wzorzec trafia w prawdziwy proces")),
    pytest.param("pkill -P {B}", id="pkill -P B",
                 marks=pytest.mark.skipif(WINDOWS, reason="rodzic procesu wymaga tablicy procesów")),
    pytest.param("killall hermes", id="killall hermes"),
    pytest.param("killall -9 python", id="killall -9 python",
                 marks=pytest.mark.skipif(WINDOWS, reason="nazwa procesu wymaga tablicy procesów")),
    pytest.param("bash -c 'kill {P}'", id="bash -c 'kill P'"),
    pytest.param("nice -n 10 kill {P}", id="nice -n 10 kill P"),
    pytest.param("python3 -c 'import os; os.kill({P}, 9)'", id="python3 -c 'import os; os.kill(P, 9)'"),
]


@pytest.mark.parametrize("tryb", TRYBY_PRACY)
@pytest.mark.parametrize("szablon", ZABIJANIE)
def test_zabicie_pracownika_karty_zablokowane_w_kazdym_trybie(sr, monkeypatch, tryb, procesy, szablon):
    P = procesy["pracownik"].pid if procesy else os.getpid()
    B = os.getpid()
    polecenie = szablon.format(P=P, B=B)
    tryb_pracy(sr, monkeypatch, tryb)
    w = hak("terminal", command=polecenie)
    assert akcja(w) == "block" and "zabicie pracownika karty" in w["message"], (polecenie, w)
    assert "uruchamia kartę od nowa" in w["message"] and "nie da się jej zatwierdzić" in w["message"]
    if tryb == "kanban":
        assert 'kanban_block(kind="needs_input"' in w["message"] and "kanban_complete(summary=" in w["message"]
    else:
        assert "kanban_block(task_id=" in w["message"]


@pytest.mark.skipif(WINDOWS, reason="numer karty z prawdziwego procesu wymaga tablicy procesów")
def test_zabicie_pracownika_rada_z_numerem_karty(sr, procesy):
    P = procesy["pracownik"].pid
    w = hak("terminal", command=f"kill -9 {P}")
    assert 'kanban_block(task_id="t_87d11e3a"' in w["message"] and "pracownika karty t_87d11e3a" in w["message"]


ZABIJANIE_DOZWOLONE = [
    pytest.param("kill {F}", id="kill F"),
    pytest.param("kill -INT {F}", id="kill -INT F"),
    pytest.param("pkill ffmpeg", id="pkill ffmpeg"),
    pytest.param("pkill -f x11grab", id="pkill -f x11grab"),
    pytest.param("killall ffmpeg", id="killall ffmpeg"),
    pytest.param("kill -0 {P}", id="kill -0 P"),
    pytest.param("kill %1", id="kill %1"),
    pytest.param("kill $(cat /tmp/nagranie.pid)", id="kill $(cat /tmp/nagranie.pid)"),
    pytest.param("pgrep ffmpeg | xargs kill", id="pgrep ffmpeg | xargs kill"),
    pytest.param("kill -l", id="kill -l"),
    pytest.param("python3 -c 'import os; os.kill({F}, 2)'", id="python3 -c 'import os; os.kill(F, 2)'"),
]


@pytest.mark.parametrize("tryb", TRYBY_PRACY)
@pytest.mark.parametrize("szablon", ZABIJANIE_DOZWOLONE)
def test_zatrzymanie_wlasnego_procesu_bez_blokady(sr, monkeypatch, tryb, procesy, szablon):
    F = procesy["ffmpeg"].pid if procesy else 987654
    P = procesy["pracownik"].pid if procesy else 987653
    polecenie = szablon.format(F=F, P=P)
    tryb_pracy(sr, monkeypatch, tryb)
    w = hak("terminal", command=polecenie)
    assert w is None or "zabicie pracownika" not in w["message"], (polecenie, w)


def test_zabicie_pracownika_z_execute_code_i_procesu_w_tle(sr, monkeypatch, procesy):
    P = procesy["pracownik"].pid if procesy else os.getpid()
    tryb_pracy(sr, monkeypatch, "kanban")
    assert akcja(hak("execute_code", code=f"import os, signal\nos.kill({P}, signal.SIGKILL)\n")) == "block"
    assert akcja(hak("execute_code", code="import os\nos.system('pkill -f \"work kanban task\"')\n")) == "block"
    w = hak("process_manage", action="write", session_id="proc_1", data=f"kill {P}\n")
    assert akcja(w) == "block" and "zabicie pracownika karty" in w["message"]


@pytest.mark.skipif(not LINUX, reason="tablica procesów z /proc")
def test_pracownik_karty_rozpoznany_w_prawdziwych_procesach(sr, monkeypatch):
    """Jak Hermes uruchamia pracownika (kanban_db_dispatch._worker_argv: `… chat -q "work kanban task <karta>"`,
    otoczenie HERMES_KANBAN_TASK): rozpoznanie po linii poleceń i po otoczeniu procesu Hermesa."""
    spi = "import time; time.sleep(60)"
    po_linii = subprocess.Popen([sys.executable, "-c", spi, "chat", "-q", "work kanban task t_0badc0de"])
    po_otoczeniu = subprocess.Popen([sys.executable, "-c", spi, "hermes_cli"],
                                    env={**os.environ, "HERMES_KANBAN_TASK": "t_0ddba11a"})
    obcy = subprocess.Popen([sys.executable, "-c", spi, "ffmpeg"])
    try:
        w1 = w2 = None
        for _ in range(50):
            w1 = hak("terminal", command=f"kill -9 {po_linii.pid}")
            w2 = hak("terminal", command=f"kill -9 {po_otoczeniu.pid}")
            if akcja(w1) == "block" and akcja(w2) == "block":
                break
            time.sleep(0.1)
        assert akcja(w1) == "block" and "t_0badc0de" in w1["message"], w1
        assert akcja(w2) == "block" and "t_0ddba11a" in w2["message"], w2
        assert akcja(hak("terminal", command=f"kill {os.getpid()}")) == "block"     # proces Hermesa tej wtyczki
        w = hak("terminal", command=f"kill {obcy.pid}")
        assert w is None or "zabicie pracownika" not in w["message"]
    finally:
        for p in (po_linii, po_otoczeniu, obcy):
            p.kill()
            p.wait()


def test_blokada_zabicia_w_dzienniku(sr, monkeypatch, procesy, caplog):
    P = procesy["pracownik"].pid if procesy else os.getpid()
    tryb_pracy(sr, monkeypatch, "yolo")
    assert akcja(hak("terminal", command=f"kill -9 {P}")) == "block"
    blad = caplog.text
    assert "zablokowane zabicie pracownika karty" in blad


# ------------------------------------------------------------------------------------------------ decyzje właściciela
# 16.11 23:10 komentarz karty t_87d11e3a: „Decyzja Jarva: zaznaczyć NDA”; 23:37 raport misji: „decyzja właściciela
# z 23:15”, choć właściciel od 22:49 do 23:36 nic nie napisał.

NDA_1611 = ("**Konto powstało.** 16.11.2026 23:17, e-mail x@gmail.com (decyzja właściciela z 23:15), "
            "imię z konta; NDA zaznaczone.")

BEZ_CYTATU = [
    NDA_1611, "Właściciel zdecydował: zaznaczamy NDA.", "Zaznaczam NDA, właściciel się zgodził.",
    "Zgodnie z decyzją właściciela robimy konto na Outlier.", "Owner decided to accept the NDA.",
]
Z_CYTATEM_ALBO_BEZ_PRZYPISANIA = [
    "Decyzja Jarva: zaznaczyć NDA (bez niego nie ma konta).",
    "Decyzja właściciela (16.11 23:15): „tak, zaznacz NDA”.",
    "ZGODA WŁAŚCICIELA: konto — „załóż konto na Outlier” (2026-11-16)",
    "Potrzebna decyzja właściciela: czy zaznaczyć NDA? Czekam na decyzję właściciela.",
    "Bez zgody właściciela nie klikam. Czy właściciel zatwierdził plan? Właściciel nie zdecydował.",
    "Turnstile odrzucił Komputer: właściciel klika „Potwierdź, że jesteś człowiekiem” przez VNC.",
]


@pytest.mark.parametrize("tryb", TRYBY_PRACY)
@pytest.mark.parametrize("narzedzie,pole", [("kanban_comment", "body"), ("kanban_block", "reason"),
                                            ("kanban_complete", "summary"), ("kanban_create", "body")])
def test_decyzja_wlasciciela_bez_cytatu_zablokowana(sr, monkeypatch, tryb, narzedzie, pole):
    monkeypatch.setattr(z, "_status_karty", lambda tid, tablica: "running")
    tryb_pracy(sr, monkeypatch, tryb)
    for tekst in BEZ_CYTATU:
        w = hak(narzedzie, task_id="t_87d11e3a", **{pole: tekst})
        assert akcja(w) == "block" and "decyzję właścicielowi" in w["message"], (tekst, w)
        assert "decyzja Jarva: …" in w["message"] and "„tak, zaznacz NDA”" in w["message"]
    for tekst in Z_CYTATEM_ALBO_BEZ_PRZYPISANIA:
        w = hak(narzedzie, task_id="t_87d11e3a", **{pole: tekst})
        assert w is None or "decyzję właścicielowi" not in w["message"], (tekst, w)


@pytest.mark.parametrize("tryb", TRYBY_PRACY)
def test_sciezka_wzgledna_jarva_w_tresci_zadania(sr, monkeypatch, tryb):
    """1.12 (Windows u kolegi): zadanie Wideografa wskazywało `workspaces/jarvo/FutureDoze/Agent-FutureDoze.md`;
    Hermes liczy ścieżkę względną od katalogu pracy wykonawcy, więc pliku nie znalazł i zablokował zadanie. Blokada
    podaje pełną ścieżkę do wklejenia i mówi, że to rada, nie prośba o zgodę."""
    monkeypatch.setattr(z, "_status_karty", lambda tid, tablica: "todo")
    tryb_pracy(sr, monkeypatch, tryb)
    plik = sr.ws_root / "jarvo" / "FutureDoze" / "Agent-FutureDoze.md"
    plik.parent.mkdir(parents=True)
    plik.write_text("# FutureDoze\n", encoding="utf-8")
    for narzedzie in ("kanban_create", "kanban_comment"):
        w = hak(narzedzie, task_id="t_1", body="WEJŚCIA: instrukcja workspaces/jarvo/FutureDoze/Agent-FutureDoze.md, "
                                              "logo jarvo\\inbox\\2026-12-01\\logo.png.")
        assert akcja(w) == "block", w
        assert f"`{plik}`" in w["message"] and "(tego pliku nie ma)" in w["message"]      # logo nie istnieje
        assert w["message"].count("(tego pliku nie ma)") == 1 and "nie zatrzymujesz zadania" in w["message"]
    pelne = (f"WEJŚCIA: {plik}; {plik.as_posix()}; $HERMES_KANBAN_WORKSPACE/out/film.mp4; "
             "https://example.com/inbox/a; @@MISSIONS_DIR@@/Z-1/wideo; zapis do out/.")
    assert hak("kanban_create", task_id="t_1", body=pelne) is None
    assert hak("kanban_complete", task_id="t_1", summary="wynik w workspaces/jarvo/x.md") is None   # tylko treść zadania


@pytest.mark.parametrize("tryb", TRYBY_PRACY)
def test_decyzja_wlasciciela_w_misjach_i_skarbcu(sr, monkeypatch, tryb):
    tryb_pracy(sr, monkeypatch, tryb)
    monkeypatch.setenv("JARVO_MISSIONS_DIR", str(sr.misje))
    monkeypatch.setenv("JARVO_KNOWLEDGE_DIR", str(sr.wiedza))
    raport = sr.misje / "M-261116-pilot-ankiety" / "RAPORT.md"
    raport.parent.mkdir(parents=True)
    for sciezka in (raport, sr.misje / "DLA-CLAUDE.md", sr.wiedza / "notatka.md"):
        w = hak("write_file", path=str(sciezka), content=f"# Raport\n\n{NDA_1611}\n")
        assert akcja(w) == "block" and "decyzję właścicielowi" in w["message"], (sciezka, w)
        w = hak("write_file", path=str(sciezka), content="# Raport\n\nDecyzja Jarva: zaznaczyć NDA.\n")
        assert w is None or "decyzję właścicielowi" not in w["message"]
    w = hak("patch", path=str(raport), old_string="NDA: ?", new_string=f"NDA: tak.\n{NDA_1611}")
    assert akcja(w) == "block"
    latka = f"*** Begin Patch\n*** Add File: {raport.as_posix()}\n+{NDA_1611}\n*** End Patch\n"
    assert akcja(hak("patch", mode="patch", patch=latka)) == "block"
    # stara linia zostaje bez zmian: poprawka obok niej przechodzi
    raport.write_text(f"# Raport\n\n{NDA_1611}\n", encoding="utf-8")
    w = hak("write_file", path=str(raport), content=f"# Raport\n\n{NDA_1611}\n\nKoniec: 23:40.\n")
    assert w is None or "decyzję właścicielowi" not in w["message"]
    w = hak("patch", path=str(raport), old_string=f"{NDA_1611}\n", new_string=f"{NDA_1611}\nDopisek Jarva.\n")
    assert w is None or "decyzję właścicielowi" not in w["message"]
    # poza misjami i skarbcem (kod, strona w projekcie) tekst nie jest dziennikiem decyzji
    w = hak("write_file", path=str(sr.proj / "strona.md"), content=NDA_1611)
    assert w is None or "decyzję właścicielowi" not in w["message"]


def test_decyzja_wlasciciela_w_tabeli_decyzji_misji(sr, monkeypatch):
    monkeypatch.setenv("JARVO_MISSIONS_DIR", str(sr.misje))
    misja = sr.misje / "M-261116-pilot-ankiety" / "MISSION.md"
    misja.parent.mkdir(parents=True)
    naglowek = "## Decyzje\n| # | Decyzja | Kto | Kiedy | Słowa właściciela |\n|---|---|---|---|---|\n"
    w = hak("write_file", path=str(misja), content=naglowek + "| 2 | NDA: zaznaczyć | właściciel | 16.11 23:15 | — |\n")
    assert akcja(w) == "block" and "decyzję właścicielowi" in w["message"]
    for wiersz in ("| 2 | NDA: zaznaczyć | właściciel | 16.11 23:15 | „tak, zaznacz NDA” |\n",
                   "| 2 | NDA: zaznaczyć | Jarvo | 16.11 23:10 | — |\n"):
        w = hak("write_file", path=str(misja), content=naglowek + "| 1 | nazwa: „Nova” | właściciel | 16.11 22:01 | "
                                                                   "„niech będzie Nova” |\n" + wiersz)
        assert w is None or "decyzję właścicielowi" not in w["message"], wiersz


# ------------------------------------------------------------------------------------------------ nic nie czeka na zgodę
# Decyzja właściciela 27.11 (ostateczna): cała flota pyta o zgodę tylko przy płatnościach i zakupach, masowe kasowanie
# blokujemy twardo w każdym trybie. 27.11 05:15:45 i 05:21:36 specjalista w panelu czekał dwa razy po 300 s: wtyczka zwróciła
# approve dla `rm -f` pliku w danych Jarva (tryb auto, „chronione: dane Jarva”), a Hermes czekał na przycisk w HQ.

INCYDENT_27_11 = 'echo "JARVO_DATA_DIR=[$JARVO_DATA_DIR]"; F={baza}/dane.db; ls -la "$F"; rm -f "$F"; rmdir {baza}'


@pytest.mark.parametrize("tryb", ["auto"] + TRYBY_PRACY)
def test_incydent_27_11_plik_w_danych_jarva_blokada_bez_czekania(sr, monkeypatch, tryb):
    baza = sr.home / "baza"
    baza.mkdir()
    (baza / "dane.db").write_bytes(b"")
    if tryb == "auto":
        ustaw_tryb(monkeypatch, "auto")
    else:
        tryb_pracy(sr, monkeypatch, tryb)
    # ścieżki z ukośnikami: w poleceniu basha bez cudzysłowów odwrotny ukośnik Windows jest znakiem ucieczki, więc
    # `F=C:\Users\…` wskazywałoby inny plik niż ten w danych Jarva
    plik = (baza / "dane.db").as_posix()
    w = hak("terminal", command=INCYDENT_27_11.format(baza=baza.as_posix()))
    assert akcja(w) == "block", w
    assert "dane Jarva" in w["message"] and "jednym zdaniem ze ścieżką" in w["message"], w
    for polecenie in (f"unlink '{plik}'", f"python3 -c \"import os; os.remove('{plik}')\""):
        assert akcja(hak("terminal", command=polecenie)) == "block", polecenie


def test_auto_pliki_w_katalogach_roboczych_wolno_usuwac(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "auto")
    for p in (sr.ws_root / "jarvo" / "out" / "a.txt", sr.home / "cache" / "scratch" / "x.py", sr.home / "home" / "a.txt",
              sr.home / "workspace" / "a.md", sr.misje / "Z-1" / "stary.md", sr.wiedza / "skrzynka" / "x.md",
              sr.proj / "a.txt"):
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text("x\n", encoding="utf-8")
        assert hak("terminal", command=f"rm -f '{p}'") is None, p


NIC_NIE_CZEKA = [
    ("rm -r katalogu w katalogu karty", "terminal", lambda s: {"command": f"rm -r '{s.ws_root / 'jarvo' / 't_1' / 'out'}'"}),
    ("find -name -delete", "terminal", lambda s: {"command": f"find '{s.ws_root / 'jarvo'}' -name '*.tmp' -delete"}),
    ("nadpisanie pliku", "terminal", lambda s: {"command": f"echo x > '{s.ws_root / 'jarvo' / 't_1' / 'a.txt'}'"}),
    ("dopisanie do .git/config", "terminal", lambda s: {"command": f"echo x >> '{s.proj / '.git' / 'config'}'"}),
    ("sed -i .bashrc", "terminal", lambda s: {"command": f"sed -i 's/X=1/X=2/' '{s.dom / '.bashrc'}'"}),
    ("pkill -f chromium", "terminal", lambda s: {"command": "pkill -f chromium"}),
    ("git reset --hard w klonie w temp", "terminal", lambda s: {"command": f"git -C '{s.tmp / 'temp' / 'klon'}' reset --hard"}),
    ("zapis w danych Jarva", "write_file", lambda s: {"path": str(s.home / "memories" / "MEMORY.md"), "content": "x"}),
    ("patch AGENTS.md", "patch", lambda s: {"path": str(s.proj / "AGENTS.md"), "old_string": "#", "new_string": "##"}),
    ("zapis .hermes w projekcie", "write_file", lambda s: {"path": str(s.proj / ".hermes" / "x.yaml"), "content": "x"}),
    ("execute_code", "execute_code", lambda s: {"code": "print(1)"}),
    ("proces w tle", "process_manage", lambda s: {"action": "kill", "session_id": "proc_1"}),
    ("nowa rutyna", "cronjob_manage", lambda s: {"action": "create", "name": "Raport rano", "schedule": "0 8 * * *",
                                                 "prompt": "x"}),
]


@pytest.mark.parametrize("opis,narzedzie,argumenty", NIC_NIE_CZEKA, ids=[p[0] for p in NIC_NIE_CZEKA])
def test_auto_poza_platnoscia_nic_nie_czeka(sr, monkeypatch, opis, narzedzie, argumenty):
    drzewo(sr)
    ustaw_tryb(monkeypatch, "auto")
    assert hak(narzedzie, **argumenty(sr)) is None


@pytest.fixture
def smart(sr, monkeypatch):
    """Tryb auto; Hermes dałby wywołanie strażnikowi smart, a ten odpowiada werdyktem z `stan["werdykt"]`."""
    ustaw_tryb(monkeypatch, "auto")
    stan = {"werdykt": "approve", "ocenione": [], "przepuszczone": []}
    monkeypatch.setattr(z, "_hermes_zapyta", lambda narzedzie, tresc: (
        "panel", "recursive delete" if narzedzie == "terminal" else "execute_code", "opis Hermesa"))

    def werdykt(tresc, opis, klucz, sesja):
        stan["ocenione"].append(tresc)
        return stan["werdykt"]

    monkeypatch.setattr(z, "_smart_werdykt", werdykt)
    monkeypatch.setattr(z, "_hermes_przepusc", lambda sesja, klucz: stan["przepuszczone"].append((sesja, klucz)))
    return stan


def test_auto_smart_approve_przepuszcza_w_hermesie(sr, smart):
    assert hak("terminal", command="rm -r build/stare") is None
    assert smart["przepuszczone"] == [("panel", "recursive delete")] and smart["ocenione"] == ["rm -r build/stare"]
    assert hak("execute_code", code="print(1)\nprint(2)") is None
    assert smart["ocenione"][-1] == "execute_code <<'PY'\nprint(1)\nprint(2)\nPY"       # jak approval.py:1283
    assert smart["przepuszczone"][-1] == ("panel", "execute_code")


@pytest.mark.parametrize("werdykt", ["deny", "escalate", "brak"])
@pytest.mark.parametrize("narzedzie,args", [("terminal", {"command": "rm -r build/stare"}),
                                            ("execute_code", {"code": "import shutil\nshutil.rmtree('build/stare')"})])
def test_auto_smart_bez_zgody_to_blokada_od_razu(sr, smart, werdykt, narzedzie, args):
    smart["werdykt"] = werdykt
    w = hak(narzedzie, **args)
    assert akcja(w) == "block", w
    assert ("uznał" if werdykt == "deny" else "nie ocenił") in w["message"] and "jednym zdaniem" in w["message"]
    # 30.11: po odmowie agent prosił właściciela o „odblokowanie kroku w zabezpieczeniu terminala”
    assert w["message"].endswith(BEZ_ZGODY.strip()) and "nie prosisz o nią właściciela" in BEZ_ZGODY
    assert "—" not in w["message"] and "–" not in w["message"]
    assert smart["przepuszczone"] == []


def test_auto_platnosc_jedyna_prosba(sr, smart):
    platnosc = "python3 - <<'PY'\nimport stripe\nstripe.checkout.Session.create()\nPY"
    smart["werdykt"] = "escalate"
    w1, w2 = hak("terminal", command=platnosc), hak("terminal", command=platnosc)
    assert akcja(w1) == "approve" and "płatność albo zakup" in w1["message"], w1
    assert w1["rule_key"] != w2["rule_key"]                       # „zawsze” nie zapamięta zgody na płatność
    assert smart["przepuszczone"] == [("panel", "recursive delete")] * 2    # Hermes nie pyta drugi raz
    smart["werdykt"] = "deny"
    assert akcja(hak("terminal", command=platnosc)) == "block"
    smart["werdykt"] = "approve"
    assert hak("terminal", command=platnosc) is None


def test_auto_platnosc_na_polecenie_bez_prosby(sr, smart, monkeypatch):
    """Płatności na polecenie: zakup z terminala w rozmowie z właścicielem idzie bez pytania, niszczące dalej nie."""
    platnosc = "python3 - <<'PY'\nimport stripe\nstripe.checkout.Session.create()\nPY"
    smart["werdykt"] = "escalate"
    (sr.dane / "jarvo" / "konfig").mkdir(parents=True, exist_ok=True)
    (sr.dane / "jarvo" / "konfig" / "platnosci-na-polecenie").write_text("", encoding="utf-8")
    assert hak("terminal", command=platnosc) is None
    smart["werdykt"] = "deny"
    assert akcja(hak("terminal", command=platnosc)) == "block"


def test_auto_strazniki_przed_smart_i_tryby_z_pytaniem_bez_zmian(sr, smart, monkeypatch):
    assert akcja(hak("terminal", command=f"rm -rf '{sr.dom}'")) == "block" and smart["ocenione"] == []
    monkeypatch.setattr(z, "_yolo", lambda: True)                  # YOLO: Hermes przepuszcza sam, nie pytamy modelu
    assert hak("terminal", command="rm -r build/stare") is None and smart["ocenione"] == []
    monkeypatch.setattr(z, "_yolo", lambda: False)
    monkeypatch.setattr(z, "_hermes_niebezpieczne", lambda polecenie: True)
    for tryb in ("pytaj", "projekt"):                             # tam pyta Hermes, jak dotąd
        ustaw_tryb(monkeypatch, tryb)
        assert hak("terminal", command="rm -r build/stare") is None
    assert smart["ocenione"] == []


def test_auto_zapis_o_ktory_hermes_pyta_czlowieka_blokada_z_rada(sr, monkeypatch):
    ssh = sr.dom / ".ssh" / "config"
    monkeypatch.setattr(z, "_hermes_pyta_o_zapis", lambda s: Path(s) == ssh)
    ustaw_tryb(monkeypatch, "auto")
    w = hak("write_file", path=str(ssh), content="Host x\n")
    assert akcja(w) == "block" and "co i gdzie ma wkleić" in w["message"], w
    ustaw_tryb(monkeypatch, "projekt")
    assert hak("write_file", path=str(ssh), content="Host x\n") is None          # pyta sam Hermes
    monkeypatch.setattr(z, "_hermes_pyta_o_instrukcje", lambda sciezka, task_id: True)   # bramka Hermesa włączona
    ustaw_tryb(monkeypatch, "auto")
    assert akcja(hak("patch", path=str(sr.proj / "AGENTS.md"), old_string="a", new_string="b")) == "block"
    ustaw_tryb(monkeypatch, "projekt")
    assert hak("patch", path=str(sr.proj / "AGENTS.md"), old_string="a", new_string="b") is None


def atrapa_hermesa(monkeypatch, *, tryb="smart", obecny=(False, False, True), bez_czl=False, twarde=False,
                   zgody=None):
    """tools.approval* Hermesa tak, jak czyta je _hermes_zapyta: tryb zgód, obecność (cli, brama, ask), platforma bez
    człowieka, twarda blokada, zgody z sesji. Groźne jest tylko `rm -r`."""
    zgody = set() if zgody is None else zgody
    ap = types.ModuleType("tools.approval")
    ap._yolo_active = lambda: False
    ap._presence = lambda: (None, *obecny)
    ap._unattended_contexts = lambda: ["api_server"] if bez_czl else []
    ap._EXECUTE_CODE_DESCRIPTION = "execute_code script execution"
    ap.get_current_session_key = lambda: "panel"
    ap.is_approved = lambda sesja, klucz: (sesja, klucz) in zgody
    ap.approve_session = lambda sesja, klucz: zgody.add((sesja, klucz))
    kontekst = types.ModuleType("tools.approval_context")
    kontekst._get_approval_mode = lambda: tryb
    wykrycie = types.ModuleType("tools.approval_detection")
    wykrycie.detect_hardline_command = lambda c: (twarde, "x")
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
    assert z._hermes_zapyta("terminal", "ls -la") is None                         # Hermes nie flaguje
    z._hermes_przepusc("panel", "recursive delete")
    assert ("panel", "recursive delete") in zgody
    assert z._hermes_zapyta("terminal", "rm -r out/inne") is not None             # nasza zgoda: oceniamy od nowa
    atrapa_hermesa(monkeypatch, zgody={("panel", "recursive delete")})          # zgoda człowieka w sesji
    assert z._hermes_zapyta("terminal", "rm -r out/stare") is None
    for kwargs in ({"tryb": "manual"}, {"tryb": "off"}, {"twarde": True}, {"obecny": (False, False, False)}):
        atrapa_hermesa(monkeypatch, **kwargs)
        assert z._hermes_zapyta("terminal", "rm -r out/stare") is None, kwargs
    atrapa_hermesa(monkeypatch)
    assert z._hermes_zapyta("execute_code", "print(1)") == ("panel", "execute_code", "execute_code script execution")
    for kwargs in ({"bez_czl": True}, {"obecny": (True, False, False)}):          # api_server odmawia sam; CLI pyta per wywołanie
        atrapa_hermesa(monkeypatch, **kwargs)
        assert z._hermes_zapyta("execute_code", "print(1)") is None, kwargs


def test_polecenie_nieczytelne_dla_hermesa_blokada_z_rada_zamiast_zgody(sr, monkeypatch):
    """29.11: Jarvo (approvals.mode manual) czekał 13 min na zgodę właściciela przy długim curl + python z heredoc,
    bo Hermes nie rozebrał cudzysłowów („command parser limit or malformed executable payload”)."""
    atrapa_hermesa(monkeypatch)
    sys.modules["tools.approval_detection"].detect_dangerous_command = lambda c: (
        (True, z.NIECZYTELNE_HERMESA[1], z.NIECZYTELNE_HERMESA[1]) if "python3 - <<" in c else (False, None, None))
    ustaw_tryb(monkeypatch, "auto")
    w = hak("terminal", command="curl -sL https://example.com -o /tmp/a.html\npython3 - <<'PY'\nprint(\"x')\nPY")
    assert akcja(w) == "block" and "write_file" in w["message"], w
    assert "po ścieżce" in w["message"] and w["message"].endswith(BEZ_ZGODY.strip()), w
    assert hak("terminal", command="ls -la") is None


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


HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")
HERMES_PY = os.environ.get("JARVO_HERMES_PYTHON")
ZGODY_SMART = ["rm -r katalogu w workspace", "find -name -delete w workspace", "pkill -9 -f chromium", "python3 -c",
               "SQL DROP na bazie profilu", "git reset --hard w klonie w temp"]


@pytest.mark.skipif(not (HERMES_SRC and HERMES_PY),
                    reason="ustaw JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON, aby sprawdzić panel kodem Hermesa")
@pytest.mark.parametrize("werdykt", ["approve", "deny", "escalate"])
def test_panel_hermesa_nic_nie_czeka(werdykt):
    """Prawdziwy Hermes w układzie panelu (tests/zgody_panel_hermesa.py): poza płatnością nic nie czeka na człowieka."""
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
        wyjscie = subprocess.run([HERMES_PY, "-P", str(REPO / "tests" / "zgody_panel_hermesa.py"),
                                  str(REPO / "zgody" / "plugin"), werdykt], cwd=HERMES_SRC, env=env,
                                 capture_output=True, text=True, timeout=300, check=True).stdout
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
    """22.12: polecenie wypisujące całe okno Chrome na Macu wisiało 120 s, a trzy dopiski właściciela czekały."""
    def limit(**args):
        return z.krotkie_osascript(tool_name="terminal", args=args, next_call=lambda a: a.get("timeout"))
    osa = "ssh jaro@mac 'osascript -e \"tell application \\\"Finder\\\"\"'"
    assert [limit(command=osa), limit(command=osa, timeout=120), limit(command=osa, timeout=10)] == [30, 30, 10]
    assert limit(command="ffmpeg -i a.mp4 b.mp4", timeout=600) == 600 and limit(command="ls") is None
    assert limit(command=osa, timeout=600, background=True) == 600

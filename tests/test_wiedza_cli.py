"""`jarvo wiedza`, `jarvo rutyny` i sprawdzenia K08 (jarvo/wiedza_cli.py) na atrapie instalacji natywnej: kompilacja
i klucze notatek Pythonem „Hermesa” (atrapa agent.auxiliary_client) bez basha, lint, indeks pod blokadą, stan, doctor
(skarbiec poza chmurą, FTS5, git, długie ścieżki, wiek kompilacji, lint, brama, rutyny), przełącznik rutyn i wpięcie
w parser jarvo. Korzeń instalacji ze spacją i polskimi znakami (docs/NATYWNIE.md T21)."""
import argparse
import io
import json
import os
import subprocess
import sys
import time
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO))
from jarvo import instalator, sciezki, srodowisko  # noqa: E402
from jarvo import wiedza_cli as wc  # noqa: E402

sys.path.insert(0, str(REPO / "wiedza"))
import wiedza as w  # noqa: E402

FLEET = {"orchestrator": "jarvo", "agents": [
    {"name": "jarvo", "short": "Jarvo", "title": "Main Judge", "emoji": "🛰️", "kind": "orchestrator", "description": "Main Judge.",
     "room": "bridge", "label": "Mostek", "telegram_topic": "general", "autonomy_max": "A1", "skills": [], "scripts": ["patrol.py"]}]}
ATRAPA_HERMESA = """import contextlib, json, os
_hak = []
@contextlib.contextmanager
def aux_progress_hook(hook):
    _hak.append(hook)
    try:
        yield
    finally:
        _hak.pop()
def call_llm(task, messages, max_tokens, temperature):
    assert task == "jarvo_wiedza", task
    assert _hak and callable(_hak[-1]), "bez haka postępu limit czasu ucina odpowiedź, która się pisze"
    assert os.path.basename(os.environ["HERMES_HOME"]) == "jarvo", os.environ["HERMES_HOME"]
    if messages[-1]["content"].startswith("Tytuł: "):              # klucze notatki (wiedza.py klucze)
        tytul = messages[-1]["content"].split("\\n", 1)[0][7:]
        return {"choices": [{"message": {"content": json.dumps({"pytania": ["gdzie jest " + tytul.lower()], "slowa": ["atrapa"]},
            ensure_ascii=False)}}]}
    tytul = next(l for l in messages[-1]["content"].splitlines() if l.startswith("- tytuł: "))[9:]
    return {"choices": [{"message": {"content": json.dumps({"wyniki": [{"decyzja": "nowa", "sciezka": "pojecia/" + tytul.lower(),
        "typ": "fakt", "tytul": tytul, "streszczenie": "Streszczenie: " + tytul, "tresc": "Treść notatki o tym. " * 6,
        "tagi": [], "linki": ["pojecia/_hub-pojecia"], "wazne_do": None, "powod": "atrapa"}]}, ensure_ascii=False)}}]}
"""
RUTYNY = ["jarvo-patrol", "jarvo-daily-brief", "jarvo-weekly-review", "jarvo-knowledge-freshness", "jarvo-new-versions"]


class Nadzorca:
    """Atrapa modułu nadzorcy: kanał działa (status z bramą i, gdy ustawiona, usługą wektorów) albo nie (wyjątek),
    restarty zapisane."""

    def __init__(self, brama: str | None = "dziala", wektory: str | None = None):
        self.brama, self.wektory, self.restarty = brama, wektory, []

    def polacz(self, _u):
        if self.brama is None:
            raise RuntimeError("Nadzorca Jarva nie działa")
        return self

    def status(self):
        uslugi = {"brama": {"stan": self.brama, "pid": 4242, "gotowa": True, "powod": "kod 78" if self.brama == "postoj" else None}}
        if self.wektory:
            uslugi["wektory"] = {"stan": self.wektory, "pid": 4343, "gotowa": self.wektory == "dziala"}
        return {"nadzorca": {"pid": 1}, "uslugi": uslugi}

    def restart(self, nazwa):
        self.restarty.append(nazwa)
        return {"ok": True}


@pytest.fixture
def inst(tmp_path, monkeypatch):
    """Instalacja natywna w katalogu ze spacją i ogonkami: current.json (kod = repo, Hermes = atrapa), skarbiec po
    zasiewie, profil jarvo, Python „Hermesa” = bieżący interpreter."""
    monkeypatch.setenv("WIEDZA_DZIS", "2026-10-25")
    for z in ("JARVO_KNOWLEDGE_DIR", "JARVO_STATE_DIR", "HERMES_HOME", "JARVO_TELEGRAM_API", "OneDrive", "OneDriveConsumer",
              "OneDriveCommercial"):
        monkeypatch.delenv(z, raising=False)
    root = tmp_path / "Michał Żółć" / "Jarvo"
    root.mkdir(parents=True)                         # Windows: <program> w ścieżce ASCII przez krótką nazwę 8.3 (c1)
    try:
        u = sciezki.uklad({"JARVO_ROOT": str(root)})
    except sciezki.BladUkladu:                       # wolumin bez nazw 8.3: sama spacja w ścieżce
        root = tmp_path / "Jarvo test"
        root.mkdir()
        u = sciezki.uklad({"JARVO_ROOT": str(root)})
    for k in u.katalogi():
        k.mkdir(parents=True, exist_ok=True)
    checkout = tmp_path / "hermes"
    (checkout / "agent").mkdir(parents=True)
    (checkout / "agent" / "__init__.py").write_text("", encoding="utf-8")
    (checkout / "agent" / "auxiliary_client.py").write_text(ATRAPA_HERMESA, encoding="utf-8")
    (u.program / "current.json").write_text(json.dumps({"app": str(REPO), "hermes": str(checkout), "wersja": "test"}),
                                            encoding="utf-8")
    monkeypatch.setattr(srodowisko, "hermes_python", lambda _c: Path(sys.executable))
    fleet = tmp_path / "fleet.json"
    fleet.write_text(json.dumps(FLEET, ensure_ascii=False), encoding="utf-8")
    assert w.main(["--skarbiec", str(wc.skarbiec(u)), "--stan", str(wc.stan_skarbca(u)), "zasiej", "--fleet", str(fleet)]) == 0
    wc.profil(u).mkdir(parents=True)
    nadzorca = Nadzorca(brama=None)
    ot = instalator.Otoczenie(env={"PATH": os.environ.get("PATH", ""), "JARVO_ROOT": str(root)},
                              modul=lambda nazwa: nadzorca if nazwa == "nadzorca" else instalator.modul(nazwa))
    ot.nadzorca = nadzorca
    return u, ot


def _a(**kw):
    return argparse.Namespace(**kw)


def _szkic(u, tytul):
    sk = w.Skarbiec(wc.skarbiec(u), wc.stan_skarbca(u))
    return w.zapisz_szkic(sk, "fakt", tytul, f"Treść szkicu: {tytul}.", "próba", "jarvo")


def _jobs(u, *, wlaczone=False, deliver="local", brak=(), powod=None, biegla=False):
    jobs = [{"id": i, "name": i, "enabled": wlaczone, "state": "scheduled" if wlaczone else "paused",
             "paused_at": None if wlaczone else "2026-10-25T02:00:00", "paused_reason": None if wlaczone else powod,
             "last_run_at": "2026-10-24T07:50:00" if biegla else None, "deliver": deliver,
             "schedule": {"expr": "every 30m"}, "schedule_display": "every 30m"} for i in RUTYNY if i not in brak]
    p = wc.profil(u) / "cron" / "jobs.json"
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps({"jobs": jobs}), encoding="utf-8")


# ---------------------------------------------------------------- kompilacja i reszta poleceń

def test_polecenie_kompilacji_bez_basha_z_profilem(inst):
    u, ot = inst
    argv, env, cwd = wc.polecenie_kompilacji(u, {**ot.env, "OPENAI_API_KEY": "sk-tajne", "HERMES_YOLO_MODE": "1"}, ["--json"])
    assert argv[:4] == [sys.executable, "-I", "-X", "utf8"] and Path(argv[4]) == REPO / "wiedza" / "kompilacja.py"
    assert argv[argv.index("--skarbiec") + 1] == str(wc.skarbiec(u)) and argv[argv.index("--profil") + 1] == "jarvo"
    assert not [x for x in argv if x.endswith(".sh") or "bash" in x.lower()]
    assert env["HERMES_HOME"] == str(wc.profil(u)) and env["HERMES_SRC"] == str(cwd) and env["PYTHONUTF8"] == "1"
    assert "OPENAI_API_KEY" not in env and "HERMES_YOLO_MODE" not in env      # sekrety powłoki właściciela nie przechodzą
    assert env["JARVO_KNOWLEDGE_DIR"] == str(wc.skarbiec(u))


def test_kompiluj_na_atrapie_hermesa(inst, capsys):
    """`jarvo wiedza kompiluj`: osobny proces Pythonem „Hermesa” (atrapa zadania jarvo_wiedza), notatki z polskimi
    znakami, LOG, lint po przebiegu, kod 0; zajęty skarbiec = kod 1 bez startu procesu."""
    u, ot = inst
    _szkic(u, "Żółty kłos")
    _szkic(u, "Łódź nad jeziorem")

    def uruchom(argv, env, cwd):
        return subprocess.run(argv, env=env, cwd=str(cwd) if cwd else None, timeout=180).returncode
    assert wc.polecenie_wiedza_kompiluj(u, _a(na_sucho=False, limit=0, json=False), [], ot, uruchom=uruchom) == 0
    assert "Skrzynka: 2 szkiców" in capsys.readouterr().out
    k = wc.skarbiec(u)
    assert (k / "pojecia" / "żółty kłos.md").is_file() and (k / "pojecia" / "łódź nad jeziorem.md").is_file()
    assert not list((k / "skrzynka").glob("*.md"))
    assert json.loads((wc.stan_skarbca(u) / "wiedza-lint.json").read_text(encoding="utf-8"))["bledy"] == 0
    dzis = time.strftime("%Y-%m-%d")      # osobny proces nie dostaje WIEDZA_DZIS (środowisko bez zmiennych powłoki)
    assert f"## [{dzis}] kompilacja | szkice: 2 · nowe: 2" in (k / "LOG.md").read_text(encoding="utf-8")
    _szkic(u, "Trzeci")
    blok = w.Blokada(wc.stan_skarbca(u))
    assert blok.wez()
    try:
        wolane = []
        assert wc.polecenie_wiedza_kompiluj(u, _a(na_sucho=False, limit=0, json=False), [], ot,
                                            uruchom=lambda *x: wolane.append(x) or 0) == 1
        assert not wolane and "zajęty" in capsys.readouterr().err
    finally:
        blok.zwolnij()


def test_kompiluj_bez_profilu_tylko_na_sucho(inst, capsys):
    u, ot = inst
    wc.profil(u).rmdir()
    assert wc.polecenie_wiedza_kompiluj(u, _a(na_sucho=False, limit=0, json=False), [], ot, uruchom=lambda *x: 0) == 1
    assert "Profil jarvo nie jest zainstalowany" in capsys.readouterr().err
    argv = []
    assert wc.polecenie_wiedza_kompiluj(u, _a(na_sucho=True, limit=5, json=True), [], ot,
                                        uruchom=lambda a, e, c: argv.extend(a) or 0) == 0
    assert "--na-sucho" in argv and argv[argv.index("--limit") + 1] == "5" and "--json" in argv


def test_kompiluj_odmawia_obcego_skarbca(inst, tmp_path, capsys):
    """Przekazanie z kompilacja.py podaje `--skarbiec`: inny skarbiec niż Jarva = kod 2 bez procesu (15.11 przebieg
    na skarbcu testu kompilował skarbiec Jarva); ten sam skarbiec (także inna pisownia ścieżki) idzie normalnie."""
    u, ot = inst
    wolane = []
    assert wc.polecenie_wiedza_kompiluj(u, _a(na_sucho=False, limit=0, json=False, skarbiec=str(tmp_path / "inny")), [], ot,
                                        uruchom=lambda *x: wolane.append(x) or 0) == 2
    assert not wolane and "kompiluje tylko skarbiec Jarva" in capsys.readouterr().err
    assert wc.polecenie_wiedza_kompiluj(u, _a(na_sucho=False, limit=0, json=False, skarbiec=str(wc.skarbiec(u) / ".")), [], ot,
                                        uruchom=lambda *x: wolane.append(x) or 0) == 0 and len(wolane) == 1


def test_klucze_na_atrapie_hermesa(inst, capfd):
    """`jarvo wiedza klucze`: `wiedza.py klucze` osobnym procesem Pythonem „Hermesa” (atrapa zadania jarvo_wiedza,
    HERMES_HOME profilu jarvo) zapisuje klucze każdej notatki wyszukiwalnej, która ich nie ma; drugi przebieg nie ma nic
    do zrobienia, a `jarvo wiedza status` liczy notatki z kluczami."""
    u, ot = inst
    sk = w.Skarbiec(wc.skarbiec(u), wc.stan_skarbca(u))
    sk.zapisz_plik("pojecia/serwer muzyki", w.sklej({"typ": "pojecie", "utworzono": "2026-10-25", "zmieniono": "2026-10-25",
                                                     "status": "aktualna", "zrodlo": "test"}, "# Serwer muzyki\n\n**Navidrome gra FLAC.**\n"))

    def uruchom(argv, env, cwd):
        return subprocess.run(argv, env=env, cwd=str(cwd) if cwd else None, timeout=180).returncode
    assert wc.polecenie_wiedza_klucze(u, _a(limit=0, watki=2), [], ot, uruchom=uruchom) == 0
    klucze = w.czytaj_klucze(sk)
    assert klucze["pojecia/serwer muzyki"] == {"pytania": ["gdzie jest serwer muzyki"], "slowa": ["atrapa"]}
    assert set(klucze) == {r for r in sk.pliki() if w.notatka_do_kluczy(r)}
    plik = wc.skarbiec(u) / w.PLIK_KLUCZY
    przed = plik.stat().st_mtime_ns
    capfd.readouterr()
    assert wc.polecenie_wiedza_klucze(u, _a(limit=0, watki=0), [], ot, uruchom=uruchom) == 0
    assert "klucze: 0 notatek do zrobienia" in capfd.readouterr().out and plik.stat().st_mtime_ns == przed
    assert wc.polecenie_wiedza_status(u, _a(json=True), [], ot) == 0
    st = json.loads(capfd.readouterr().out)["klucze"]
    assert st["z_kluczami"] == st["notatek"] == len(klucze)


def test_lint_indeksuj_status(inst, capsys):
    u, ot = inst
    assert wc.polecenie_wiedza_lint(u, _a(json=False, strict=True), [], ot) == 0
    assert "Lint skarbca:" in capsys.readouterr().out
    sk = w.Skarbiec(wc.skarbiec(u), wc.stan_skarbca(u))
    sk.zapisz_plik("pojecia/zła", "---\ntyp: fakt\n---\n# Zła\n\n[[nie/ma]]\n")
    assert wc.polecenie_wiedza_lint(u, _a(json=True, strict=True), [], ot) == 1
    r = json.loads(capsys.readouterr().out)
    assert any("martwy link" in b for b in r["bledy"])
    assert wc.polecenie_wiedza_indeksuj(u, _a(pelny=True), [], ot) == 0 and "Indeks:" in capsys.readouterr().out
    assert not (wc.stan_skarbca(u) / "wiedza.lock").exists()                 # blokada zwolniona
    assert wc.polecenie_wiedza_status(u, _a(json=True), [], ot) == 0
    st = json.loads(capsys.readouterr().out)
    assert st["lint"]["bledy"] >= 1 and st["blokada"] is None and st["kompilacja"]["ostatnia"] == 0


# ---------------------------------------------------------------- sprawdzenia K08

def test_synchronizowany():
    env = {"OneDrive": r"C:\Users\Michał\OneDrive"}
    assert wc.synchronizowany(Path(r"C:\Users\Michał\OneDrive\Jarvo\dane"), env) == "OneDrive"
    assert wc.synchronizowany(Path(r"C:\Users\Michał\OneDrive - Firma\x"), {}) == "OneDrive"
    assert wc.synchronizowany(Path("/Users/m/Library/Mobile Documents/com~apple~CloudDocs/Jarvo"), {}) == "iCloud"
    assert wc.synchronizowany(Path("/Users/m/Library/CloudStorage/Dropbox/x"), {}) in ("Dropbox", "folder chmury (CloudStorage)")
    assert wc.synchronizowany(Path(r"D:\JarvoTest\dane"), env) is None and wc.synchronizowany(Path("/home/m/.local/share/jarvo"), {}) is None


def test_sprawdzenia_niczego_nie_zapisuja(inst):
    u, ot = inst
    _szkic(u, "Czeka")
    _jobs(u)

    def spis():
        return sorted((str(p), p.stat().st_size, p.stat().st_mtime_ns) for p in u.root.rglob("*") if p.is_file())
    przed = spis()
    wyniki = wc.sprawdzenia(u, ot)
    assert spis() == przed
    nazwy = [x["nazwa"] for x in wyniki]
    for n in ("skarbiec", "FTS5 w Pythonie Hermesa", "git skarbca", "kompilacja skarbca", "lint skarbca", "brama", "rutyny",
              "Telegram"):
        assert n in nazwy, n
    assert ("długie ścieżki" in nazwy) == (os.name == "nt")
    assert all(x["stan"] in ("ok", "uwaga", "blad") and x["opis"] for x in wyniki)


def test_skarbiec_w_onedrive_to_blad(inst):
    u, ot = inst
    r = wc.sprawdz_skarbiec(u, {"OneDrive": str(u.root.parent)})
    assert r["stan"] == "blad" and "OneDrive" in r["opis"] and "JARVO_ROOT" in r["rada"]
    assert wc.sprawdz_skarbiec(u, {})["stan"] == "ok"


def test_fts5_hermesa(inst):
    u, _ot = inst

    class R:
        def __init__(self, out):
            self.stdout = out
    assert wc.sprawdz_fts5_hermesa(u, lambda argv: R("ok\n"))["stan"] == "ok"
    zle = wc.sprawdz_fts5_hermesa(u, lambda argv: R("zle\n"))
    assert zle["stan"] == "blad" and "polskich znaków" in zle["rada"]
    assert wc.sprawdz_fts5_hermesa(u)["stan"] == "ok"                       # prawdziwy SQLite tego Pythona


def test_dlugie_sciezki(inst):
    u, _ot = inst
    assert wc.sprawdz_dlugie_sciezki(u, rejestr=lambda: 1)["stan"] == "ok"
    r = wc.sprawdz_dlugie_sciezki(u, rejestr=lambda: 0)
    assert r["stan"] == ("uwaga" if len(str(u.root)) > wc.SCIEZKA_KORZENIA_MAKS else "ok") and "LongPathsEnabled = 0" in r["opis"]
    if os.name != "nt":
        assert wc.sprawdz_dlugie_sciezki(u) is None


def test_wiek_kompilacji_i_lint(inst):
    u, _ot = inst
    assert wc.sprawdz_kompilacje(u)["stan"] == "ok"                        # skrzynka pusta
    assert wc.sprawdz_lint(u)["opis"] == "jeszcze nie biegł"                # po samym zasiewie
    _szkic(u, "Czeka od dawna")
    stary = time.time() - 3 * 86400
    (wc.stan_skarbca(u) / "wiedza-kompilacja.json").write_text(json.dumps({"ostatnia": stary, "raport": {}}), encoding="utf-8")
    r = wc.sprawdz_kompilacje(u)
    assert r["stan"] == "uwaga" and "1 szkiców czeka" in r["opis"] and "jarvo wiedza kompiluj" in r["rada"]
    blok = w.Blokada(wc.stan_skarbca(u))
    assert blok.wez()
    try:
        assert "trwa teraz" in wc.sprawdz_kompilacje(u)["opis"]
    finally:
        blok.zwolnij()
    (wc.stan_skarbca(u) / "wiedza-kompilacja.json").write_text(json.dumps({"ostatnia": time.time(), "raport": {"bledy": 2}}),
                                                              encoding="utf-8")
    assert "z błędami: 2" in wc.sprawdz_kompilacje(u)["opis"]
    ix = w.Indeks(w.Skarbiec(wc.skarbiec(u), wc.stan_skarbca(u)))
    try:
        w.lint(w.Skarbiec(wc.skarbiec(u), wc.stan_skarbca(u)), ix)
    finally:
        ix.zamknij()
    assert wc.sprawdz_lint(u)["stan"] == "ok"


def test_wektory_w_diagnozie(inst, capsys):
    """Doctor: model e5-small i venv narzędzi z narzedzia.json, usługa `wektory` w stanie nadzorcy i na /zdrowie,
    liczba wektorów w indeksie (tylko odczyt). Bez czegokolwiek z tego uwaga, bo przypomnienia idą słowami;
    `jarvo wiedza indeksuj` osadza brakujące, `status` mówi o usłudze."""
    from atrapa_wektorow import MODEL, usluga_atrapy
    u, ot = inst
    r = wc.sprawdz_wektory(u, ot)
    assert r["stan"] == "uwaga" and "model e5-small nie jest zainstalowany" in r["opis"]
    model = u.jarvo_dane / "models" / "e5-small"
    model.mkdir(parents=True)
    spis = {"model-e5-small": {"katalog": str(model)}}
    (u.stan / "narzedzia.json").write_text(json.dumps(spis), encoding="utf-8")
    assert "brak venvu narzędzi" in wc.sprawdz_wektory(u, ot)["opis"]
    spis["venv-narzedzia"] = {"python": sys.executable}
    (u.stan / "narzedzia.json").write_text(json.dumps(spis), encoding="utf-8")
    assert "serwis nie działa" in wc.sprawdz_wektory(u, ot)["opis"]                  # nadzorca nie działa
    ot.nadzorca.brama = "dziala"
    assert "nie prowadzi usługi wektorów" in wc.sprawdz_wektory(u, ot)["opis"]
    ot.nadzorca.wektory = "ponowienie"
    r = wc.sprawdz_wektory(u, ot)
    assert r["stan"] == "uwaga" and "usługa ponowienie" in r["opis"] and "jarvo logs wektory" in r["rada"]
    ot.nadzorca.wektory = "dziala"
    with usluga_atrapy(wc.stan_skarbca(u)):
        r = wc.sprawdz_wektory(u, ot)
        assert r["stan"] == "uwaga" and f"{MODEL}, usługa działa" in r["opis"] and "wektory: 0/" in r["opis"]
        assert wc.polecenie_wiedza_indeksuj(u, _a(pelny=False), [], ot) == 0
        assert "✓ wektory:" in capsys.readouterr().out
        r = wc.sprawdz_wektory(u, ot)
        assert r["stan"] == "ok" and "wektory: 0/" not in r["opis"], r
        assert wc.polecenie_wiedza_status(u, _a(json=False), [], ot) == 0
        assert f"usługa: działa ({MODEL})" in capsys.readouterr().out
        ix = w.Indeks(w.Skarbiec(wc.skarbiec(u), wc.stan_skarbca(u)))
        try:
            with ix.db:
                ix.db.execute("UPDATE wektory SET mtime=mtime-1")
            assert wc.sprawdz_wektory(u, ot)["stan"] == "uwaga"
            with ix.db:
                ix.db.execute("DROP TABLE wektory")
            wynik = wc.sprawdz_wektory(u, ot)
            assert wynik["stan"] == "uwaga" and "nie można odczytać" in wynik["opis"]
        finally:
            ix.zamknij()
    assert wc.polecenie_wiedza_indeksuj(u, _a(pelny=False), [], ot) == 0               # bez usługi: bez błędu
    assert "usługa wektorów nie działa" in capsys.readouterr().out


def test_brama_ze_stanu_nadzorcy(inst):
    u, ot = inst
    assert wc.sprawdz_brame(u, ot)["stan"] == "uwaga"                      # nadzorca nie działa
    ot.nadzorca.brama = "dziala"
    assert wc.sprawdz_brame(u, ot)["stan"] == "ok"
    ot.nadzorca.brama = "postoj"
    assert wc.sprawdz_brame(u, ot)["stan"] == "blad"


def test_rutyny_w_diagnozie(inst):
    u, ot = inst
    assert wc.sprawdz_rutyny(u, ot, linux=False)[0]["opis"].startswith("brak rutyn")
    _jobs(u)
    r = wc.sprawdz_rutyny(u, ot, linux=False)[0]
    assert (r["stan"], r["opis"]) == ("uwaga", "czekają na mózg") and "Włączą się same" in r["rada"]
    assert "jarvo telegram" not in r["rada"]
    _jobs(u, wlaczone=True)
    assert wc.sprawdz_rutyny(u, ot, linux=False)[0]["stan"] == "ok"
    (u.dane / ".env").write_text("TELEGRAM_BOT_TOKEN=123456:" + "a" * 35 + "\n", encoding="utf-8")
    assert "piszą lokalnie" in wc.sprawdz_rutyny(u, ot, linux=False)[0]["opis"]
    _jobs(u, wlaczone=True, deliver="telegram:123456789")
    assert wc.sprawdz_rutyny(u, ot, linux=False)[0]["opis"].endswith("dostarczanie: Telegram")
    _jobs(u, brak=("jarvo-patrol",))
    assert "brak jarvo-patrol" in wc.sprawdz_rutyny(u, ot, linux=False)[0]["opis"]
    _jobs(u)
    (wc.stan_skarbca(u) / "rutyny.json").write_text(json.dumps({"wlaczone": False, "reczne": True}), encoding="utf-8")
    assert wc.sprawdz_rutyny(u, ot, linux=False)[0] == {"nazwa": "rutyny", "stan": "ok",
                                                        "opis": "wyłączone przez Ciebie (jarvo rutyny off)", "rada": ""}
    (u.dane / "config.yaml").write_text("cron:\n  catch_up_missed: false\n", encoding="utf-8")
    assert "rutyny po uśpieniu" in [x["nazwa"] for x in wc.sprawdz_rutyny(u, ot, linux=False)]

    class R:
        stdout = "Linger=no\n"
    z_lingerem = wc.sprawdz_rutyny(u, ot, linux=True, uruchom=lambda argv: R())
    if instalator.systemowy("loginctl"):                                  # Linux z systemd: informacja, bez alarmu
        assert z_lingerem[-1]["stan"] == "ok" and "linger wyłączony" in z_lingerem[-1]["opis"]


def test_diagnoza_z_panelem_jako_kanalem(inst, capsys):
    """30.11: Telegram poza obiegiem (`platforms.telegram.enabled: false` z buildu). Cel `local` jest poprawny (raporty
    czyta panel), rada nie odsyła do Telegrama, a wiersza „Telegram” w diagnozie nie ma, także z tokenem w .env."""
    u, ot = inst
    (u.dane / ".env").write_text("TELEGRAM_BOT_TOKEN=123456:" + "a" * 35 + "\n", encoding="utf-8")
    (u.dane / "config.yaml").write_text("platforms:\n  api_server:\n    enabled: true\n  telegram:\n"
                                        "    drop_pending_on_cold_boot: false\n    enabled: false\n", encoding="utf-8")
    assert wc.telegram_wlaczony(u) is False
    _jobs(u)
    r = wc.sprawdz_rutyny(u, ot, linux=False)[0]
    assert r["stan"] == "uwaga" and r["opis"] == "czekają na mózg" and r["rada"].endswith("Od razu: jarvo rutyny on.")
    _jobs(u, wlaczone=True)
    r = wc.sprawdz_rutyny(u, ot, linux=False)[0]
    assert (r["stan"], r["rada"]) == ("ok", "") and r["opis"].endswith("raporty: panel")
    _jobs(u, wlaczone=True, deliver="telegram:123456789")                 # stary cel sprzed wyłączenia: do wdrożenia
    r = wc.sprawdz_rutyny(u, ot, linux=False)[0]
    assert r["stan"] == "uwaga" and "jarvo instaluj" in r["rada"] and "jarvo telegram" not in r["rada"]
    _jobs(u, wlaczone=True)
    assert wc.sprawdz_telegram(u, ot) == []
    wyniki = wc.sprawdzenia(u, ot)
    assert not [w for w in wyniki if "telegram" in (w["nazwa"] + w["opis"] + w["rada"]).lower()]
    assert all("dostarczanie: panel" in linia for linia in wc.opis_rutyn(u))

    class R:
        stdout = "Linger=yes\n"
    assert not [w for w in wc.sprawdz_rutyny(u, ot, linux=True, uruchom=lambda argv: R()) if "Telegram" in w["opis"]]
    (u.dane / "config.yaml").write_text("platforms:\n  telegram:\n    enabled: true\n", encoding="utf-8")
    assert wc.telegram_wlaczony(u) is True and wc.sprawdz_telegram(u, ot)


# ---------------------------------------------------------------- przełącznik rutyn

def test_rutyny_on_off_przez_crona_hermesa(inst, capsys):
    """`jarvo rutyny on|off`: `hermes -p jarvo cron resume|pause <id>` dla każdej rutyny (równolegle), zapis decyzji
    właściciela w state/rutyny.json; status czyta jobs.json bez Hermesa."""
    u, ot = inst
    _jobs(u)
    wolane = []

    def hermes(argv, env, cwd):
        wolane.append([str(x) for x in argv])
        assert env["HERMES_HOME"] == str(u.dane) and "HERMES_YOLO_MODE" not in env
        return subprocess.CompletedProcess(argv, 0, "ok", "")
    assert wc.polecenie_rutyny(u, _a(akcja="on", json=False), [], ot, uruchom=hermes) == 0
    assert sorted(a[a.index("cron") + 2] for a in wolane) == sorted(RUTYNY)
    assert all(a[a.index("-p") + 1] == "jarvo" and a[a.index("cron") + 1] == "resume" for a in wolane)
    zapis = json.loads((wc.stan_skarbca(u) / "rutyny.json").read_text(encoding="utf-8"))
    assert zapis["wlaczone"] is True and zapis["reczne"] is True and set(zapis["wyniki"].values()) == {"ok"}
    assert "Telegram nie jest ustawiony" in capsys.readouterr().out
    wolane.clear()
    assert wc.polecenie_rutyny(u, _a(akcja="off", json=False), [], ot, uruchom=hermes) == 0
    assert {a[a.index("cron") + 1] for a in wolane} == {"pause"}

    def zly(argv, env, cwd):
        return subprocess.CompletedProcess(argv, 1, "", f"Failed to resume job: token 123456:{'b' * 35}")
    assert wc.polecenie_rutyny(u, _a(akcja="on", json=False), [], ot, uruchom=zly) == 1
    wyjscie = capsys.readouterr().out
    assert "błąd (kod 1)" in wyjscie and "b" * 35 not in wyjscie              # token z komunikatu zamaskowany
    assert wc.polecenie_rutyny(u, _a(akcja="status", json=False), [], ot) == 0
    assert "(jarvo-patrol): wstrzymana" in capsys.readouterr().out
    assert wc.polecenie_rutyny(u, _a(akcja="status", json=True), [], ot) == 0
    st = json.loads(capsys.readouterr().out)
    assert [r["id"] for r in st["lista"]] == RUTYNY and st["zapis"]["reczne"] is True


def _hermes_ok(wolane):
    def hermes(argv, env, cwd):
        wolane.append([str(x) for x in argv])
        return subprocess.CompletedProcess(argv, 0, "ok", "")
    return hermes


def _zapis_rutyn(u):
    return wc._json(wc.stan_skarbca(u) / "rutyny.json")


def test_rutyny_czekaja_bez_mozgu_i_wlaczaja_sie_raz_po_podlaczeniu(inst, capsys):
    """Świeża instalacja: rutyny czekają na mózg i bez niego nikt ich nie rusza. Mózg podłączony: `hermes cron resume`
    dla każdej rutyny i zapis automatu w rutyny.json. Drugie wywołanie (kolejny start serwisu) nic nie robi, także gdy
    właściciel wstrzymał potem rutyny inną drogą."""
    u, ot = inst
    wolane = []
    assert wc.rutyny_czekaja(u) is False and wc.wlacz_po_mozgu(u, ot.env, mozg=True, uruchom=_hermes_ok(wolane)) is None
    _jobs(u)
    assert wc.rutyny_czekaja(u) is True and wc.rutyny_dzialaja(u) is False
    assert wc.wlacz_po_mozgu(u, ot.env, mozg=False, uruchom=_hermes_ok(wolane)) is None
    assert wolane == [] and _zapis_rutyn(u) == {} and wc.rutyny_czekaja(u) is True
    assert wc.polecenie_rutyny(u, _a(akcja="status", json=False), [], ot) == 0
    assert "Rutyny czekają na mózg" in capsys.readouterr().out

    stan = wc.wlacz_po_mozgu(u, ot.env, mozg=True, uruchom=_hermes_ok(wolane))
    assert sorted(a[a.index("cron") + 2] for a in wolane) == sorted(RUTYNY)
    assert {a[a.index("cron") + 1] for a in wolane} == {"resume"}
    assert stan == _zapis_rutyn(u) and set(stan["wyniki"].values()) == {"ok"}
    assert (stan["wlaczone"], stan["reczne"], stan["powod"]) == (True, False, "mózg podłączony")

    wolane.clear()
    for wlaczone in (True, False):                   # rutyny działają; potem wstrzymane poza `jarvo rutyny off`
        _jobs(u, wlaczone=wlaczone)
        assert wc.rutyny_czekaja(u) is False
        assert wc.wlacz_po_mozgu(u, ot.env, mozg=True, uruchom=_hermes_ok(wolane)) is None
    assert wolane == [] and _zapis_rutyn(u) == stan
    assert wc.sprawdz_rutyny(u, ot, linux=False)[0]["opis"] == "wstrzymane"
    assert wc.polecenie_rutyny(u, _a(akcja="status", json=False), [], ot) == 0
    assert "czekają na mózg" not in capsys.readouterr().out


def test_reczne_wylaczenie_rutyn_zostaje_po_starcie_i_aktualizacji(inst):
    """`jarvo rutyny off` jest trwałe: automat nie włącza rutyn ani przy kolejnym starcie, ani po aktualizacji, która
    dokłada nową rutynę (Hermes instaluje ją wstrzymaną)."""
    u, ot = inst
    _jobs(u, brak=("jarvo-new-versions",))
    wolane = []
    assert wc.polecenie_rutyny(u, _a(akcja="off", json=False), [], ot, uruchom=_hermes_ok(wolane)) == 0
    reczne = _zapis_rutyn(u)
    assert (reczne["wlaczone"], reczne["reczne"]) == (False, True)
    wolane.clear()
    assert wc.rutyny_czekaja(u) is False
    assert wc.wlacz_po_mozgu(u, ot.env, mozg=True, uruchom=_hermes_ok(wolane)) is None      # kolejny start serwisu
    _jobs(u)                                                                                # po `jarvo update`
    assert wc.wlacz_po_mozgu(u, ot.env, mozg=True, uruchom=_hermes_ok(wolane)) is None
    assert wolane == [] and _zapis_rutyn(u) == reczne
    assert wc.sprawdz_rutyny(u, ot, linux=False)[0]["opis"] == "wyłączone przez Ciebie (jarvo rutyny off)"


def test_stan_istniejacej_instalacji_zostaje_po_aktualizacji(inst):
    """Istniejąca instalacja zachowuje swój stan: rutyny działają (z zapisem albo bez), właściciel wstrzymał je sam
    po tym, jak biegły, wstrzymała je migracja, włączyła je kiedyś próbna wiadomość. Wstrzymane od instalacji przy
    podłączonym mózgu włączają się przy pierwszym starcie po aktualizacji."""
    from jarvo import migracja
    u, ot = inst
    wolane = []
    assert migracja.POWOD_RUTYN.startswith(wc.POWOD_MIGRACJI)

    def nic(**jobs):
        _jobs(u, **jobs)
        przed = _zapis_rutyn(u)
        assert wc.rutyny_czekaja(u) is False
        assert wc.wlacz_po_mozgu(u, ot.env, mozg=True, uruchom=_hermes_ok(wolane)) is None
        assert wolane == [] and _zapis_rutyn(u) == przed
    nic(wlaczone=True)                                                    # działają, bez zapisu (hermes cron resume)
    nic(biegla=True)                                                      # biegły, potem wstrzymane w Hermesie
    nic(powod=migracja.POWOD_RUTYN)                                       # czekają na jarvo migruj --wznow-rutyny
    (wc.stan_skarbca(u) / "rutyny.json").write_text(json.dumps(
        {"wlaczone": True, "reczne": False, "powod": "próbna wiadomość Telegram"}), encoding="utf-8")
    nic()                                                                 # włączone kiedyś próbną wiadomością
    nic(wlaczone=True)
    (wc.stan_skarbca(u) / "rutyny.json").unlink()

    _jobs(u, powod="Installed from a profile distribution; review it, then resume.")
    assert wc.rutyny_czekaja(u) is True
    stan = wc.wlacz_po_mozgu(u, ot.env, mozg=True, uruchom=_hermes_ok(wolane))
    assert len(wolane) == len(RUTYNY) and stan["powod"] == wc.POWOD_MOZGU and _zapis_rutyn(u) == stan


def test_nieudane_wlaczenie_po_mozgu_ponawia_sie(inst):
    """Żadna rutyna się nie włączyła (Hermes zawiódł): automat nie zostawia zapisu, więc następna próba rusza znowu."""
    u, ot = inst
    _jobs(u)

    def zly(argv, env, cwd):
        return subprocess.CompletedProcess(argv, 1, "", "Failed to resume job")
    stan = wc.wlacz_po_mozgu(u, ot.env, mozg=True, uruchom=zly)
    assert all(w.startswith("błąd (kod 1)") for w in stan["wyniki"].values())
    assert _zapis_rutyn(u) == {} and wc.rutyny_czekaja(u) is True
    wolane = []
    assert wc.wlacz_po_mozgu(u, ot.env, mozg=True, uruchom=_hermes_ok(wolane))["wlaczone"] is True
    assert len(wolane) == len(RUTYNY) and _zapis_rutyn(u)["powod"] == wc.POWOD_MOZGU


def test_mozg_podlaczony_ta_sama_miara_co_panel(inst):
    """Stan modelu liczy hq/plugin/aplikacja.py (stan_modelu) w Pythonie Hermesa: bez dostawcy „nie”, dostawca własny
    z adresem „tak”; od tej odpowiedzi zależy włączenie rutyn, gdy wołający sam mózgu nie sprawdził."""
    pytest.importorskip("yaml")
    u, ot = inst
    _jobs(u)
    wolane = []

    def uruchom(argv, env, cwd):
        if "cron" in argv:
            return _hermes_ok(wolane)(argv, env, cwd)
        assert argv[:4] == [sys.executable, "-I", "-X", "utf8"] and Path(argv[-1]) == wc.profil(u)
        assert Path(argv[-2]) == REPO / "hq" / "plugin" / "aplikacja.py" and "HERMES_YOLO_MODE" not in env
        return wc._uruchom_hermesa(argv, env, cwd)
    assert wc.mozg_podlaczony(u, ot.env, uruchom) is False
    assert wc.wlacz_po_mozgu(u, ot.env, uruchom=uruchom) is None and wolane == []
    (wc.profil(u) / "config.yaml").write_text("model:\n  provider: custom\n  base_url: http://127.0.0.1:9/v1\n",
                                              encoding="utf-8")
    assert wc.mozg_podlaczony(u, ot.env, uruchom) is True
    assert wc.wlacz_po_mozgu(u, ot.env, uruchom=uruchom)["powod"] == wc.POWOD_MOZGU and len(wolane) == len(RUTYNY)
    assert wc.mozg_podlaczony(u, ot.env, lambda argv, env, cwd: subprocess.CompletedProcess(argv, 1, "", "")) is False


def test_rutyny_ids_z_jobs_yaml():
    assert wc.rutyny_ids(REPO) == RUTYNY
    assert wc.rutyny_ids(Path("/nie/ma")) == list(wc.RUTYNY)


# ---------------------------------------------------------------- wpięcie w CLI

def test_parser_i_polecenia_wolne_w_cli():
    """dodaj_polecenia: `wiedza`, `rutyny` i `telegram` z funkcjami (u, a, reszta, ot); nazwy nie kolidują z jarvo/cli.py."""
    from jarvo import cli
    p = argparse.ArgumentParser()
    sub = p.add_subparsers(dest="polecenie")
    wc.dodaj_polecenia(sub)
    a = p.parse_args(["wiedza", "kompiluj", "--na-sucho", "--limit", "3"])
    assert a.funkcja is wc.polecenie_wiedza_kompiluj and a.na_sucho and a.limit == 3
    assert p.parse_args(["rutyny"]).akcja == "status" and p.parse_args(["rutyny", "off"]).funkcja is wc.polecenie_rutyny
    a = p.parse_args(["telegram", "ustaw", "--wlasciciel", "123456789", "--token-ze-stdin"])
    assert a.funkcja is wc.polecenie_telegram_ustaw and a.wlasciciel == "123456789" and a.token_ze_stdin
    assert p.parse_args(["telegram", "test", "--bez-rutyn"]).bez_rutyn
    istniejace = next(x.choices for x in cli._parser()._actions if isinstance(x, argparse._SubParsersAction))
    assert not {"wiedza", "rutyny", "telegram"} & set(istniejace) or {"wiedza", "rutyny", "telegram"} <= set(istniejace)


def test_modul_jako_skrypt(inst):
    """`python -I -X utf8 jarvo/wiedza_cli.py …` (bez pakietu w sys.path): doctor w JSON, polskie znaki w UTF-8."""
    u, _ot = inst
    env = {k: v for k, v in os.environ.items() if k not in ("PYTHONUTF8", "PYTHONIOENCODING", "HERMES_HOME")}
    env.update(JARVO_ROOT=str(u.root))
    r = subprocess.run([sys.executable, "-I", "-X", "utf8", str(REPO / "jarvo" / "wiedza_cli.py"), "wiedza", "doctor", "--json"],
                       capture_output=True, env=env, timeout=120)
    assert r.returncode in (0, 1), r.stderr.decode("utf-8", "replace")
    d = json.loads(r.stdout.decode("utf-8"))
    assert d["root"] == str(u.root) and any(x["nazwa"] == "skarbiec" for x in d["wyniki"])


def test_porzadki_przez_jarvo_wiedza(inst, capsys):
    """`jarvo wiedza przenies|archiwizuj|streszczenie|pamiec` to wiedza.py tej wersji na skarbcu i profilu instalacji."""
    u, ot = inst
    sk = w.Skarbiec(wc.skarbiec(u), wc.stan_skarbca(u))
    sk.zapisz_plik("agenci/jarvo/fakt o firmie", w.sklej({"typ": "fakt", "utworzono": "2026-10-25", "zmieniono": "2026-10-25",
                                                          "status": "aktualna", "zrodlo": "test"}, "# Fakt o firmie\n\n**Firma.**\n"))
    assert wc.polecenie_wiedza_porzadki(u, _a(wiedza_polecenie="przenies", sciezka="agenci/jarvo/fakt o firmie",
                                              folder="podmioty"), [], ot) == 0
    assert sk.istnieje("podmioty/fakt o firmie")
    assert wc.polecenie_wiedza_porzadki(u, _a(wiedza_polecenie="archiwizuj", sciezki=["podmioty/fakt o firmie"], powod="stary",
                                              zastapiona_przez=""), [], ot) == 0
    assert sk.wczytaj("archiwum/podmioty/fakt o firmie").fm["status"] == "wycofana"
    assert wc.polecenie_wiedza_porzadki(u, _a(wiedza_polecenie="streszczenie", hub="user", plik=None, tekst="Najważniejsze."),
                                        [], ot) == 0
    assert sk.wczytaj("user/_hub-ty").fm["streszczono"] == "2026-10-25"
    (wc.profil(u) / "memories").mkdir(parents=True, exist_ok=True)
    (wc.profil(u) / "memories" / "USER.md").write_text("JARO pisze krótko", encoding="utf-8")
    assert wc.polecenie_wiedza_porzadki(u, _a(wiedza_polecenie="pamiec"), [], ot) == 0
    assert "JARO pisze krótko" in sk.wczytaj("user/pamięć jarva o tobie").tresc
    assert "pamięć jarvo: zmienione" in capsys.readouterr().out

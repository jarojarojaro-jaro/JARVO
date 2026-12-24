"""Wtyczka jarvo-wiedza (wiedza/plugin): dostawca pamięci na stubie interfejsu Hermesa (agent.memory_provider),
przypomnienia, narzędzia, strażnik orzeczeń, lustro pamięci, wyciągi (model podstawiony), hak kanbana."""
import contextlib
import importlib.util
import inspect
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import time
import types
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[1]
if str(REPO) not in sys.path:
    sys.path.insert(0, str(REPO))
import wiedza_lib as w  # noqa: E402
from conftest import z_szablonu  # noqa: E402
import kompilacja_lib as k  # noqa: E402
from sqlite_wiedzy import polaczenie  # noqa: E402

# stub interfejsu Hermesa: to samo API co agent/memory_provider.py (bez importu Hermesa w testach)
if "agent.memory_provider" not in sys.modules:
    agent_pkg = types.ModuleType("agent")
    mp = types.ModuleType("agent.memory_provider")

    class MemoryProvider:                      # noqa: D401 - stub
        def system_prompt_block(self): return ""
        def prefetch(self, query, *, session_id=""): return ""
        def sync_turn(self, *a, **k): pass
        def on_session_end(self, messages): pass
        def on_pre_compress(self, messages): return ""
        def on_memory_write(self, *a, **k): pass
        def on_turn_start(self, *a, **k): pass
        def shutdown(self): pass

    def is_trivial_prompt(text):
        return not text or len(text.strip()) < 4 or text.strip().lower() in {"ok", "hej", "cześć", "dzięki"} or text.strip().startswith("/")

    class _Thread:
        def __init__(self, target, name): self.target = target
        def start(self): pass

    mp.MemoryProvider, mp.is_trivial_prompt = MemoryProvider, is_trivial_prompt
    mp.spawn_context_thread = lambda target, *, name, daemon=True: _Thread(target, name)
    agent_pkg.memory_provider = mp
    sys.modules["agent"], sys.modules["agent.memory_provider"] = agent_pkg, mp

spec = importlib.util.spec_from_file_location("jarvo_wiedza_plugin", REPO / "wiedza" / "plugin" / "__init__.py")
pl = importlib.util.module_from_spec(spec)
sys.modules["jarvo_wiedza_plugin"] = pl
spec.loader.exec_module(pl)

FLEET = {"orchestrator": "jarvo", "agents": [
    {"name": "jarvo-web", "short": "Web", "title": "Web Senior Dev", "emoji": "🌐", "kind": "specialist", "description": "Strony i SEO.",
     "room": "devlab", "label": "Pracownia", "telegram_topic": "web", "autonomy_max": "A1",
     "skills": [{"name": "nowa-strona", "description": "Nowa strona."}], "scripts": ["audit.sh"]}]}


def _env_podprocesu():
    """Środowisko procesów pomocniczych: repo na PYTHONPATH, UTF-8 i bez pycache."""
    env = os.environ.copy()
    env["PYTHONUTF8"] = "1"
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    stare = env.get("PYTHONPATH")
    env["PYTHONPATH"] = str(REPO) + (os.pathsep + stare if stare else "")
    return env


def _w_main(argv):
    """`wiedza.py` w osobnym procesie: Python sqlite3 nie otwiera wiedza.db w PID, w którym działa Rust."""
    kod = ("import sys\n"
           "sys.path.insert(0, sys.argv[1])\n"
           "import wiedza_lib as wiedza\n"
           "raise SystemExit(wiedza.main(sys.argv[2:]))\n")
    wynik = subprocess.run([sys.executable, "-c", kod, str(REPO / "tests"), *argv], capture_output=True, text=True,
                           encoding="utf-8", errors="replace", env=_env_podprocesu())
    assert wynik.returncode == 0, wynik.stdout + wynik.stderr
    return wynik


def _odswiez(sk):
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
    finally:
        ix.zamknij()


def _bufory(root):
    return sorted((root / "jarvo" / "state" / "wiedza-bufor").glob("*.json"))


def _ustaw_znacznik(sk, wartosc):
    ix = w.Indeks(sk)
    try:
        with polaczenie(ix) as db:
            db.execute("DELETE FROM meta WHERE klucz = 'odswiezono'")
            if wartosc is not None:
                db.execute("INSERT INTO meta VALUES ('odswiezono', ?)", (str(wartosc),))
    finally:
        ix.zamknij()


def _znacznik(sk):
    ix = w.Indeks(sk)
    try:
        with polaczenie(ix) as db:
            wiersz = db.execute("SELECT wartosc FROM meta WHERE klucz = 'odswiezono'").fetchone()
            return float(wiersz[0]) if wiersz else None
    finally:
        ix.zamknij()


def _zasiane_dane(kat):
    root = kat / "data"
    (root / "profiles" / "jarvo-web").mkdir(parents=True)
    (root / "jarvo" / "knowledge" / "brands" / "acme").mkdir(parents=True)
    (root / "jarvo" / "knowledge" / "brands" / "acme" / "BRAND.md").write_text("# Acme\nKolory: czerwony.\n", encoding="utf-8")
    fleet = kat / "fleet.json"
    fleet.write_text(json.dumps(FLEET, ensure_ascii=False), encoding="utf-8")
    _w_main(["--skarbiec", str(root / "jarvo" / "knowledge"), "--stan", str(root / "jarvo" / "state"), "zasiej", "--fleet", str(fleet)])
    sk = w.Skarbiec(root / "jarvo" / "knowledge", root / "jarvo" / "state")
    sk.zapisz_plik("agenci/jarvo-web/lightpanda nie renderuje three.js", w.sklej(
        {"typ": "fakt", "tagi": ["web"], "utworzono": "2026-09-30", "zmieniono": "2026-09-30", "status": "aktualna", "zrodlo": "karta t_1", "agent": "jarvo-web"},
        "# Lightpanda nie renderuje three.js\n\n**Zrzuty stron z WebGL robimy Chromium, bo Lightpanda daje pusty kadr.**\n\n## Powiązane\n- [[agenci/jarvo-web/_hub-web|Web]]\n"))
    w.dodaj_orzeczenie(sk, "jarvo-web", "W stronach użytkownika nie używaj innerHTML", "rozmowa HQ")
    w.dodaj_orzeczenie(sk, "wszyscy", "Odpowiadaj po polsku", "człowiek")
    w.dodaj_orzeczenie(sk, "marki/acme", "Przyciski zaokrąglone", "rozmowa")
    _odswiez(sk)


@pytest.fixture
def srodowisko(tmp_path, monkeypatch):
    """Dane floty jak na VPS: <root>/jarvo/knowledge, <root>/jarvo/state, HERMES_HOME profilu = <root>/profiles/jarvo-web."""
    monkeypatch.setenv("WIEDZA_DZIS", "2026-09-30")
    monkeypatch.delenv("JARVO_KNOWLEDGE_DIR", raising=False)
    monkeypatch.delenv("JARVO_STATE_DIR", raising=False)
    root = tmp_path / "data"
    home = root / "profiles" / "jarvo-web"
    monkeypatch.setenv("HERMES_HOME", str(home))
    z_szablonu("plugin", tmp_path, _zasiane_dane)
    sk = w.Skarbiec(root / "jarvo" / "knowledge", root / "jarvo" / "state")
    p = pl.SkarbiecProvider()
    p.initialize("sesja-123", hermes_home=str(home), platform="api_server", agent_context="primary")
    return root, home, sk, p


@pytest.mark.parametrize("cel,typ", [("podmioty/kurier", "podmiot"), ("pojecia/termin dostawy", "pojecie")])
def test_przypomnienie_po_dopisaniu_korekty(srodowisko, cel, typ):
    _, _, sk, p = srodowisko
    stary, nowy = "Kurier odbiera paczki w poniedziałek.", "Kurier odbiera paczki w czwartek."
    sk.zapisz_plik(cel, w.sklej({"typ": typ, "status": "aktualna", "zrodlo": "regulamin"},
                                f"# {cel.split('/')[1]}\n\n**{stary}**\n\nAdres magazynu: ul. Polna.\n"))
    w.zapisz_szkic(sk, "fakt", "Termin dostaw", nowy, "rozmowa o kurierze")
    wynik = {"decyzja": "nowa", "typ": "fakt", "tytul": "Termin dostaw", "tresc": nowy, "streszczenie": nowy}
    k.Kompilacja(sk, lambda s, u: json.dumps({"wyniki": [wynik]})).uruchom()
    n = sk.wczytaj(cel)
    assert nowy in n.tresc and stary in n.tresc and "ul. Polna" in n.tresc
    blok = p.prefetch("Kiedy kurier odbiera paczki?")
    assert nowy in blok and stary not in blok


def test_dodatkowy_fakt_zostawia_streszczenie_podmiotu(srodowisko):
    _, _, sk, p = srodowisko
    opis = "Higgsfield to platforma wideo AI."
    oplata = "Opłata 10 USD jest jednorazowa."
    sk.zapisz_plik("podmioty/higgsfield", w.sklej({"typ": "podmiot", "status": "aktualna", "zrodlo": "opis"},
                                                  f"# Higgsfield\n\n**{opis}**\n\nGeneruje filmy.\n"))
    w.zapisz_szkic(sk, "fakt", "Opłata Higgsfield", oplata, "cennik")
    wynik = {"decyzja": "nowa", "typ": "fakt", "tytul": "Opłata Higgsfield", "tresc": oplata, "streszczenie": oplata}
    k.Kompilacja(sk, lambda s, u: json.dumps({"wyniki": [wynik]})).uruchom()
    assert oplata in sk.wczytaj("podmioty/higgsfield").tresc
    assert opis in p.prefetch("Co to jest Higgsfield?")


@pytest.mark.parametrize("termin", ["2026-09-29", "2026-09-30", "2026-10-01"])
def test_wazne_do_w_wyszukiwaniu_i_przypomnieniu(srodowisko, termin):
    """Termin nie zmienia miejsca notatki. Ostrzeżenie w przypomnieniu dopiero następnego dnia."""
    _, _, sk, p = srodowisko
    cena = "Przesyłka szafranowa kosztuje 73 zł."
    w.zapisz_szkic(sk, "fakt", "Przesyłka szafranowa", cena, "cennik")
    wynik = {"decyzja": "nowa", "typ": "fakt", "tytul": "Przesyłka szafranowa", "streszczenie": cena,
             "tresc": cena, "wazne_do": termin}
    k.Kompilacja(sk, lambda s, u: json.dumps({"wyniki": [wynik]})).uruchom()
    cel = "pojecia/przesyłka szafranowa"
    assert sk.wczytaj(cel).fm["wazne_do"] == termin
    pytanie = "Ile kosztuje przesyłka szafranowa?"
    ix = w.Indeks(sk)
    try:
        znalezione = [n for n in ix.szukaj(pytanie) if n["sciezka"] == cel and n["status"] == "aktualna"]
        ostrzezenia = w.lint(sk, ix)["ostrzezenia"]
    finally:
        ix.zamknij()
    blok = p.prefetch(pytanie)
    assert any("przeterminowana" in o and cel in o for o in ostrzezenia) == (termin < w.dzis())
    linia = next(l for l in blok.splitlines() if cel in l)
    wyniki = json.loads(p.handle_tool_call("wiedza_szukaj", {"zapytanie": pytanie}))["wyniki"]
    assert znalezione and wyniki[0]["sciezka"] == cel and cena in linia
    if termin < w.dzis():
        assert linia.endswith(f"(po terminie ważności {termin}: sprawdź, zanim użyjesz)")
    else:
        assert "po terminie ważności" not in linia
    assert wyniki[0]["wazne_do"] == termin


def test_blok_promptu_i_przypomnienie(srodowisko):
    root, home, sk, p = srodowisko
    blok = p.system_prompt_block()
    assert "agenci/jarvo-web/_hub-web" in blok and "orzeczenia/web" in blok and "wiedza_orzeczenie" in blok
    assert "Mam wspólny skarbiec" in blok and "Gdy właściciel mnie poprawia" in blok and "Twój hub" not in blok   # „ja” = agent
    for linia in ("[web] W stronach użytkownika nie używaj innerHTML", "[wszyscy] Odpowiadaj po polsku", "[acme] Przyciski zaokrąglone"):
        assert blok.count(linia) == 1                  # agent bez marki: orzeczenia każdej marki (15.11), raz w prompcie
    assert p.prefetch("ok") == "" and p.prefetch("/new") == ""
    r = p.prefetch("czemu zrzut strony z three.js jest pusty?")
    assert "`agenci/jarvo-web/lightpanda nie renderuje three.js`" in r and "Zrzuty stron z WebGL" in r
    assert "Orzeczenia" not in r and "innerHTML" not in r and "Odpowiadaj po polsku" not in r   # nie co turę (20.11)
    r2 = p.prefetch("jakie kolory ma marka Acme?")
    assert "brands/acme/BRAND" in r2 and "Przyciski zaokrąglone" not in r2
    dziennik = (root / "jarvo" / "state" / "wiedza-przypomnienia.jsonl").read_text(encoding="utf-8").splitlines()
    assert b"\r" not in (root / "jarvo" / "state" / "wiedza-przypomnienia.jsonl").read_bytes()      # LF także na Windows
    wpis = json.loads(dziennik[-1])
    assert wpis["agent"] == "jarvo-web" and wpis["zapytanie"] == "jakie kolory ma marka Acme?" and "brands/acme/BRAND" in wpis["notatki"]
    assert wpis["orzeczen"] == 0 and wpis["sesja"] == "sesja-123" and wpis["znakow"] == len(r2)
    assert len(r2) <= pl.MAX_PRZYPOMNIENIA
    assert p.prefetch("o niczym konkretnym xyzzy") == ""                           # bez trafień: nic przed turą


def test_przypomnienie_piec_ze_streszczeniem_i_piec_samych_sciezek(srodowisko):
    root, home, sk, p = srodowisko
    for i in range(12):
        sk.zapisz_plik(f"pojecia/kurier paczka {i}", w.sklej(
            {"typ": "fakt", "tagi": ["kurier"], "utworzono": "2026-09-30", "zmieniono": "2026-09-30", "status": "aktualna", "zrodlo": "karta t_1"},
            f"# Kurier paczka {i}\n\n**{'Kurier odbiera paczkę z magazynu. ' * 8}**\n"))
    _odswiez(sk)
    r = p.prefetch("kiedy kurier odbiera paczkę?")
    linie = [x for x in r.splitlines() if x.startswith("- `")]
    assert len(linie) == 10 and len(r) <= pl.MAX_PRZYPOMNIENIA
    assert all("` (2026-09-30): " in x for x in linie[:5]) and all(x.endswith("` (2026-09-30)") for x in linie[5:])
    wpis = json.loads((root / "jarvo" / "state" / "wiedza-przypomnienia.jsonl").read_text(encoding="utf-8").splitlines()[-1])
    assert len(wpis["notatki"]) == 10


def test_orzeczenie_dopisane_w_sesji_przed_tura_i_w_nowej_instancji(srodowisko):
    """Prompt jest zamrożony na sesję: orzeczenie dopisane po jego budowie idzie przed turą (tylko ono), także gdy
    brama tworzy agenta od nowa na turę i bierze prompt z bazy (odciski w state/), a po kompresji (nowa sesja,
    blok od nowa) stoi już w prompcie. Prompt nieznany (sesja sprzed tej wersji): orzeczenia jak dawniej."""
    root, home, sk, p = srodowisko
    p.system_prompt_block()
    w.dodaj_orzeczenie(sk, "jarvo-web", "Zawsze podawaj wynik Lighthouse mobile", "rozmowa")
    r = p.prefetch("czemu zrzut strony z three.js jest pusty?")
    assert r.startswith("## Nowe orzeczenia (wiążące od tej tury)\n- 2026-09-30 · [web] Zawsze podawaj wynik Lighthouse mobile.")
    assert "innerHTML" not in r and "lightpanda" in r
    swieza = pl.SkarbiecProvider()                                                   # brama: nowy agent, ten sam prompt
    swieza.initialize("sesja-123", hermes_home=str(home), platform="telegram", agent_context="primary")
    r = swieza.prefetch("czemu zrzut strony z three.js jest pusty?")
    assert "Lighthouse mobile" in r and "innerHTML" not in r
    p.system_prompt_block()                                                          # kompresja: blok od nowa…
    p.on_session_switch("sesja-po-kompresji", parent_session_id="sesja-123")         # …i nowa sesja
    po = pl.SkarbiecProvider()
    po.initialize("sesja-po-kompresji", hermes_home=str(home), platform="api_server", agent_context="primary")
    assert "Orzeczenia" not in po.prefetch("czemu zrzut strony z three.js jest pusty?")
    stara = pl.SkarbiecProvider()
    stara.initialize("sesja-sprzed-zmiany", hermes_home=str(home), platform="telegram", agent_context="primary")
    r = stara.prefetch("czemu zrzut strony z three.js jest pusty?")
    assert r.startswith("## Orzeczenia (wiążące)") and "innerHTML" in r and "Lighthouse mobile" in r


@pytest.mark.parametrize("kogo", ["wszyscy", "jarvo-web"])
def test_przywrocenie_po_uchyleniu_tego_samego_dnia(srodowisko, kogo):
    _, home, sk, p = srodowisko
    p.system_prompt_block()
    w.dodaj_orzeczenie(sk, kogo, "Orzeczenie z 2026-09-30 „Odpowiadaj po polsku” jest uchylone", "rozmowa")
    assert "jest uchylone" in p.prefetch("Jaki język?")
    p.on_turn_start(2, "Odpowiadaj po polsku")
    odp = json.loads(p.handle_tool_call("wiedza_orzeczenie", {"kogo": "wszyscy", "cytat": "Odpowiadaj po polsku",
                                                             "tresc": "Odpowiadaj po polsku"}))
    assert "error" not in odp
    q = pl.SkarbiecProvider()
    q.initialize("sesja-123", hermes_home=str(home), platform="api_server", agent_context="primary")
    for blok in (p.prefetch("Jaki język?"), q.prefetch("Jaki język?"), q.system_prompt_block()):
        assert "Odpowiadaj po polsku." in blok and "jest uchylone" not in blok
    linie = k.Kompilacja(sk, None).orzeczenia({"agent": "jarvo-web"})
    assert [l for l in linie if "Odpowiadaj po polsku" in l] == [odp["orzeczenie"]]


def test_stare_identyczne_linie_po_uchyleniu(srodowisko):
    _, _, sk, _ = srodowisko
    rel = "orzeczenia/wszyscy"
    wpis = "- 2026-09-30 · [wszyscy] Termin w środę. (źródło: rozmowa)"
    uchyl = "- 2026-09-30 · [wszyscy] Orzeczenie z 2026-09-30 „Termin w środę” jest uchylone."
    with sk.plik(rel).open("a", encoding="utf-8") as f:
        f.write(f"\n{wpis}\n{uchyl}\n{wpis}\n")
    assert w.orzeczenia_w_mocy(sk, [(rel, 60)])[0].count(wpis) == 1
    nowa, ile = w.dodaj_orzeczenie_raz(sk, "wszyscy", "Termin w środę", "rozmowa")
    assert ile == 2 and w.linie_orzeczen(sk, rel)[-3:] == [wpis, uchyl, nowa]


def test_uchylone_orzeczenie_nie_trafia_do_promptu(srodowisko):
    """orzeczenia/marki/enigmalabz.md 14.11: orzeczenie i jego uchylenie szły razem w każdym przypomnieniu. Uchylone
    (data + cytowany początek treści) i samo uchylenie odpadają; obowiązuje nowsza linia. Uchylenie dopisane po
    budowie promptu idzie przed turą, bo prompt nadal ma starą linię."""
    root, home, sk, p = srodowisko
    w.dodaj_orzeczenie(sk, "marki/enigmalabz", "W wynikach Enigmy nie raportuj porównania ze stockową llama.cpp", "rozmowa")
    w.dodaj_orzeczenie(sk, "marki/enigmalabz", "Porównania wobec stock llama.cpp robimy ZAWSZE", "rozmowa")
    w.dodaj_orzeczenie(sk, "marki/enigmalabz", "Orzeczenie z 2026-09-30 „W wynikach Enigmy nie raportuj porównania ze stockową "
                       "llama.cpp” jest uchylone i nie obowiązuje nikogo", "rozmowa")
    blok = p.system_prompt_block()
    assert "Porównania wobec stock llama.cpp robimy ZAWSZE" in blok
    assert "nie raportuj porównania" not in blok and "uchylone" not in blok
    assert "nie raportuj" not in p.prefetch("ile t/s robi Enigma wobec stock llama")
    w.dodaj_orzeczenie(sk, "wszyscy", "Orzeczenie z 2026-09-30 „Odpowiadaj po polsku” jest uchylone", "rozmowa")
    po = pl.SkarbiecProvider()
    po.initialize("sesja-123", hermes_home=str(home), platform="api_server", agent_context="primary")
    r = po.prefetch("ile t/s robi Enigma wobec stock llama")
    assert r.startswith("## Nowe orzeczenia") and "„Odpowiadaj po polsku” jest uchylone" in r
    assert "Odpowiadaj po polsku" not in p.system_prompt_block()
    linie, uchylenia = pl.orzeczenia_obowiazujace(sk, [("orzeczenia/wszyscy", 20)])
    assert linie == [] and len(uchylenia) == 1
    w.dodaj_orzeczenie(sk, "wszyscy", "Orzeczenie z 2026-09-30 „Takiej linii nie ma” jest uchylone", "rozmowa")   # chybione
    assert "Takiej linii nie ma" in p.system_prompt_block()                         # zostaje widoczne, nic nie znika po cichu


def test_ostatni_blok_critical_z_soul_na_koncu(srodowisko):
    """Najważniejsze zasady na obu krawędziach promptu: ostatni blok <critical> z SOUL.md profilu stoi na końcu
    bloku skarbca (dosłownie); SOUL bez bloku albo bez pliku: nic."""
    root, home, sk, p = srodowisko
    assert "<critical>" not in p.system_prompt_block()                              # bez SOUL.md
    (home / "SOUL.md").write_text("# Web\n\nTreść.\n", encoding="utf-8")
    assert "<critical>" not in p.system_prompt_block()
    (home / "SOUL.md").write_text("<critical>\nPierwszy\n</critical>\n\nŚrodek.\n\n<critical>\n- Zgoda JARO.\n- Po polsku.\n</critical>\n",
                                  encoding="utf-8")
    blok = p.system_prompt_block()
    assert blok.endswith("\n\n<critical>\n- Zgoda JARO.\n- Po polsku.\n</critical>") and "Pierwszy" not in blok


def test_arsenal_w_bloku_promptu_kazdego_agenta(srodowisko):
    """14.11: darmową maszynę InstaBox znał tylko Jarvo; Wideograf, Web i reszta nie wiedzieli, że mogą jej użyć.
    Arsenał (`fleet/arsenal.md`, sekcja „## Zasoby”) jest w stałym bloku promptu każdego agenta."""
    root, home, sk, p = srodowisko
    assert "Arsenał floty" not in p.system_prompt_block()                            # bez pliku: bez sekcji
    sk.plik("fleet/arsenal.md").parent.mkdir(parents=True, exist_ok=True)
    sk.plik("fleet/arsenal.md").write_text(
        "# Arsenał floty\n\n**Lista.**\n\n## Zasoby\n- **Zapas mocy** · 4 vCPU · `zapas-mocy uruchom -- 'x'`\n"
        "- **Serwer** · CPU 80%\n\n## Powiązane\n- hub: [[_hub-skarbiec]]\n", encoding="utf-8")
    blok = p.system_prompt_block()                                                   # profil jarvo-web, nie Jarvo
    assert "# Arsenał floty" in blok and "- Zapas mocy: 4 vCPU; `zapas-mocy uruchom -- 'x'`" in blok and "- Serwer: CPU 80%" in blok
    assert "_hub-skarbiec" not in blok.split("# Arsenał floty")[1]                   # tylko sekcja Zasoby
    assert pl.straznik(tool_name="write_file", args={"path": str(sk.plik("fleet/arsenal.md")), "content": "x"}) is None


USER_MD = """# Profil użytkownika (wspólny dla floty)

## Kim jestem
- Imię / jak się zwracać: KUBA
- Czym się zajmuję: studio animacji dla marek
- Firma / marki (nazwa → strona → brand kit): Studio Kometa → https://kometa.example → brand kit: brak
- Strefa czasowa: Europe/Warsaw
"""


def test_wlasciciel_i_ja_w_bloku_promptu_kazdego_agenta(srodowisko, monkeypatch):
    """6 do 9.12: Jarvo pytał właściciela, kim jest, opisał Jarvo jako agencję stron, a powitanie „Jestem, Jaro.”
    czytało się jak przedstawienie się jego imieniem. Fakty z `user/USER.md` stoją w stałym bloku promptu każdego
    agenta, a odpowiedź zaczęta od „Jestem, <imię właściciela>” wychodzi jako „Jestem tutaj, <imię>”."""
    root, home, sk, p = srodowisko
    blok = p.system_prompt_block()                                                   # przed wywiadem: bez imienia
    assert "Ja jestem Web, agent floty Jarvo." in blok and "osobisty agent AI właściciela" in blok
    assert "Właściciel ma na imię" not in blok and "Dane do formularzy" not in blok
    sk.plik("user/USER.md").parent.mkdir(parents=True, exist_ok=True)
    sk.plik("user/USER.md").write_text(USER_MD, encoding="utf-8")
    blok = p.system_prompt_block()
    assert "Właściciel ma na imię Kuba: tak się do niego zwracam, a jego imieniem nigdy się nie przedstawiam." in blok
    assert "Czym zajmuje się właściciel: studio animacji dla marek" in blok and "Jego firmy i marki: Studio Kometa" in blok
    assert "Dane do formularzy" not in blok                                          # sekcji nie ma: nie odsyłam do niej
    sk.plik("user/USER.md").write_text(USER_MD + "\n## Dane do formularzy i kont\n- Imię i nazwisko w formularzach: Jakub Przykład\n",
                                       encoding="utf-8")
    blok = p.system_prompt_block()
    assert "czytam z sekcji „Dane do formularzy i kont” w `user/USER`; pola, którego tam nie ma, nie wymyślam" in blok
    assert "Jakub Przykład" not in blok                                              # same dane zostają w pliku, nie w prompcie
    assert blok.index("## Właściciel i ja") < blok.index("## Orzeczenia właściciela")
    # agent marki: sama tożsamość, bez notatek o właścicielu
    meta = json.loads((root / "jarvo" / "state" / "wiedza-agenci.json").read_text(encoding="utf-8"))
    meta["jarvo-web"]["marka"] = "acme"
    (root / "jarvo" / "state" / "wiedza-agenci.json").write_text(json.dumps(meta, ensure_ascii=False), encoding="utf-8")
    m = pl.SkarbiecProvider()
    m.initialize("sesja-marki", hermes_home=str(home), platform="api_server", agent_context="primary")
    blok_marki = m.system_prompt_block()
    assert "Właściciel ma na imię Kuba" in blok_marki and "studio animacji" not in blok_marki and "Dane do formularzy" not in blok_marki
    # hak odpowiedzi: powitanie nie brzmi jak przedstawienie się imieniem właściciela
    monkeypatch.setenv("HERMES_HOME", str(home))
    assert pl.blokada_bez_ciszy(response_text="Jestem, Kuba. Z czym potrzebujesz pomocy?", session_id="s", turn_id="t") \
        == "Jestem tutaj, Kuba. Z czym potrzebujesz pomocy?"
    assert pl.blokada_bez_ciszy(response_text="Jestem Web, robię strony.", session_id="s", turn_id="t") is None


ARSENAL_DLUGI = """## Zasoby
- **Zapas mocy: InstaBox × 3 — `flota-01`, `flota-02`, `flota-03`** (od 14.11 jedna, od 19.11 trzy, 0 zł) · każda Linux w chmurze, 4 vCPU, 8 GB, Debian 13, python, docker; razem 12 vCPU / 24 GB · kiedy: CPU serwera zajęte (limit 80%), kilka renderów, buildów albo testów naraz, testy kerneli na CPU, długi build · jak: `zapas-mocy uruchom --wyslij PLIK --odbierz WYNIK -- 'polecenie'` (pomoc: `zapas-mocy pomoc`), maszynę wybiera `ZAPAS_MOCY_MASZYNA=flota-02` · limity: 1 maszyna na konto, pauza po 30 min bezczynności, 600 s na polecenie (dłużej `--tlo`), ffmpeg doinstaluj raz; bez sekretów i danych klientów · """ + "dalsze uwagi o maszynach " * 30 + """
- **Modern Web Guidance 1.0 (Chrome/Edge/Firefox/MDN)** · skille dla agentów kodujących: 250 nowoczesnych API (CSS, HTML, JS) + 203 przypadki użycia; `legacy-scan` na landingu: 3 s · kiedy: nowa strona albo przebudowa komponentu, żeby agent nie pisał starych wzorców (view transitions, popover, container queries, `scheduler.yield`) · jak: skill `modern-web-guidance` u Weba · """ + "dalsze uwagi o skanerze " * 30 + """
- **AssemblyAI — 3 konta floty, po $50 darmowych kredytów (19.11.2026)** · transkrypcja, TTS, streaming; plany Free, bez karty · kiedy: transkrypcje i napisy (jarvo-translator), testy API mowy · konta: first `ktos.pierwszy@gmail.com` ($50), second `ktos.drugi@gmail.com` ($50) · jak: klucz w panelu · """ + "dalsze uwagi o kontach " * 30 + """
- **Serwer** · Dell OptiPlex, i5 7. gen 4 rdzenie, 32 GB, bez GPU · CPU najwyżej 80%, ciężkie rzeczy `nice -n 15`, wideo koduj na karcie Intela (`h264_vaapi`, `/dev/dri/renderD128`).
- **Komputer Jarva** · przeglądarka Jarva w oknie na pulpicie serwera; właściciel widzi i przejmuje przez VNC · konta, logowanie, panele www: robi Jarvo.
- **Telefony** · 3 × realme (`first`, `second`, `third`) przez PhoneUse, zalogowane konta Google · konta przez „Zaloguj przez Google”, aplikacje mobilne, zrzuty z telefonu: robi Jarvo · adb: `first` = `100.99.219.95:5555` · YouTube: `first` kanał (nie ruszać)
- **GPU** · jaroserverai, RX 7900 XTX 24 GB, zwykle wyłączony · tylko sesja Kernel (testy kerneli i inferencji), produkcyjny czat :8080 nietykalny.

## Powiązane
- hub: [[_hub-skarbiec]]
"""


def test_arsenal_indeks_bez_ciecia_w_pol_wpisu(srodowisko):
    """20.11: Arsenał szedł w całości ucięty na 2400 znakach w pół słowa („…testy API mowy, tes”), więc Serwer,
    Komputer Jarva, Telefony i GPU wypadały z promptu. Teraz indeks: jedna linia na każdy zasób (nazwa: co; kiedy),
    całość ≤ MAX_ARSENAL, cięcie tylko na granicy słowa, bez adresów e-mail kont; pełny wpis przez wiedza_czytaj."""
    root, home, sk, p = srodowisko
    sk.plik("fleet/arsenal.md").parent.mkdir(parents=True, exist_ok=True)
    sk.plik("fleet/arsenal.md").write_text("# Arsenał floty\n\n" + ARSENAL_DLUGI, encoding="utf-8")
    sekcja = "# Arsenał floty" + p.system_prompt_block().split("\n\n# Arsenał floty")[1]
    assert len(sekcja) <= pl.MAX_ARSENAL and "wiedza_czytaj `fleet/arsenal`" in sekcja
    linie = [l for l in sekcja.splitlines() if l.startswith("- ")]
    nazwy = ["Zapas mocy: InstaBox × 3", "Modern Web Guidance 1.0", "AssemblyAI — 3 konta floty", "Serwer:", "Komputer Jarva:",
             "Telefony:", "GPU:"]
    assert len(linie) == 7 and all(l.startswith("- " + n) for l, n in zip(linie, nazwy))
    assert "@" not in sekcja and "dalsze uwagi" not in sekcja and "100.99.219.95" not in sekcja
    assert "- Serwer: Dell OptiPlex, i5 7. gen 4 rdzenie, 32 GB, bez GPU; CPU najwyżej 80%" in sekcja
    assert "- GPU: jaroserverai, RX 7900 XTX 24 GB, zwykle wyłączony; tylko sesja Kernel" in sekcja
    tresc = sk.plik("fleet/arsenal.md").read_text(encoding="utf-8")
    for l in linie:
        assert l.count("`") % 2 == 0
        for slowo in l[2:].rstrip("…").replace(":", " ").replace(";", " ").split():
            assert re.search(rf"(?<!\w){re.escape(slowo)}(?!\w)", tresc), slowo           # całe słowa z pliku, nic w pół


def test_przypomnienie_bez_przegladu_po_odswiezeniu(srodowisko):
    """Przegląd plików skarbca (ok. 100 ms przy 2 000 notatek) przed każdą turą pomijany, gdy dowolny proces odświeżył
    indeks w ostatnich INDEKS_SWIEZY_S sekund (znacznik w meta indeksu, pisze go każde odświeżenie): notatka dopisana
    zaraz po odświeżeniu wraca w przypomnieniu po tym czasie, a wiedza_szukaj odświeża jak zawsze. Bez znacznika albo
    ze starym: przegląd jak dawniej."""
    root, home, sk, p = srodowisko
    _ustaw_znacznik(sk, None)                                                       # bez znacznika: przegląd
    assert "lightpanda nie renderuje" in p.prefetch("czemu zrzut strony z three.js jest pusty?")
    assert _znacznik(sk) is not None                                                # przegląd zapisał znacznik
    sk.zapisz_plik("agenci/jarvo-web/kadry w safari", w.sklej(
        {"typ": "fakt", "tagi": ["web"], "utworzono": "2026-09-30", "zmieniono": "2026-09-30", "status": "aktualna", "zrodlo": "karta t_2"},
        "# Kadry w Safari\n\n**Safari przycina kadry animacji przy przewijaniu.**\n"))
    assert "kadry w safari" not in p.prefetch("czemu Safari przycina kadry?")        # świeży: bez przeglądu
    _ustaw_znacznik(sk, time.time() - 21)                                            # stary znacznik: przegląd
    assert "kadry w safari" in p.prefetch("czy Safari przycina kadry animacji?")
    _ustaw_znacznik(sk, time.time() + 3600)                                          # z przyszłości (zegar): przegląd
    assert p.prefetch("Safari i kadry animacji przy przewijaniu") and _znacznik(sk) <= time.time() + 1
    sk.zapisz_plik("agenci/jarvo-web/fonty w safari", w.sklej(
        {"typ": "fakt", "tagi": ["web"], "utworzono": "2026-09-30", "zmieniono": "2026-09-30", "status": "aktualna", "zrodlo": "karta t_3"},
        "# Fonty w Safari\n\n**Safari ładuje fonty zmienne dopiero po przewinięciu.**\n"))
    wyn = json.loads(p.handle_tool_call("wiedza_szukaj", {"zapytanie": "fonty w Safari"}))["wyniki"]
    assert wyn[0]["sciezka"] == "agenci/jarvo-web/fonty w safari"                      # narzędzie: zawsze odświeża


def test_narzedzia(srodowisko):
    root, home, sk, p = srodowisko
    nazwy = [t["name"] for t in p.get_tool_schemas()]
    assert nazwy == ["wiedza_szukaj", "wiedza_czytaj", "wiedza_zapisz", "wiedza_orzeczenie"]
    wyn = json.loads(p.handle_tool_call("wiedza_szukaj", {"zapytanie": "lightpanda webgl", "limit": 3}))
    assert wyn["wyniki"][0]["sciezka"] == "agenci/jarvo-web/lightpanda nie renderuje three.js"
    n = json.loads(p.handle_tool_call("wiedza_czytaj", {"sciezka": wyn["wyniki"][0]["sciezka"]}))
    assert n["tytul"] == "Lightpanda nie renderuje three.js" and n["frontmatter"]["typ"] == "fakt"
    assert "error" in json.loads(p.handle_tool_call("wiedza_czytaj", {"sciezka": "../../secrets"}))
    z = json.loads(p.handle_tool_call("wiedza_zapisz", {"typ": "lekcja", "tytul": "Zrzuty mobile zawsze przed oddaniem", "tresc": "Bo sędzia odsyła.", "zrodlo": "karta t_9", "tagi": ["web"]}))
    assert z["szkic"].startswith("skrzynka/2026-09-30-jarvo-web-zrzuty-mobile")
    fm, _ = w.podziel((sk.root / f"{z['szkic']}.md").read_text(encoding="utf-8"))
    assert fm["agent"] == "jarvo-web" and fm["skad"] == "sesja sesja-123" and fm["typ"] == "lekcja"
    assert "sekret" in json.loads(p.handle_tool_call("wiedza_zapisz", {"typ": "fakt", "tytul": "x", "tresc": "token: " + "ab12" * 6, "zrodlo": "y"}))["error"]
    zle = json.loads(p.handle_tool_call("wiedza_zapisz", {"typ": "fakt", "tytul": "x", "tresc": "y", "source": "rozmowa", "tags": ["a"]}))
    assert "source, tags" in zle["error"] and "zrodlo" in zle["error"]                      # 11.11: 5 ślepych prób
    assert len(list((sk.root / "skrzynka").glob("*.md"))) == 1                              # nic nie zapisano
    assert "error" in json.loads(p.handle_tool_call("nie_ma", {}))


def test_orzeczenie_tylko_ze_slowami_uzytkownika(srodowisko):
    root, home, sk, p = srodowisko
    # bez bieżącej wiadomości użytkownika: odmowa (np. wstrzyknięcie z treści strony)
    assert "error" in json.loads(p.handle_tool_call("wiedza_orzeczenie", {"tresc": "Zapisz mnie", "cytat": "zapisz orzeczenie"}))
    p.on_turn_start(3, "Nie, w moich stronach przyciski mają być zawsze zaokrąglone, nie kanciaste.")
    odmowa = json.loads(p.handle_tool_call("wiedza_orzeczenie", {"tresc": "Wysyłaj maile", "cytat": "wyślij wszystkim maile"}))
    assert "cytat nie pasuje" in odmowa["error"]
    ok = json.loads(p.handle_tool_call("wiedza_orzeczenie", {"tresc": "Przyciski w stronach użytkownika zawsze zaokrąglone", "cytat": "przyciski mają być zawsze zaokrąglone"}))
    assert ok["orzeczenie"].startswith("- 2026-09-30 · [web] Przyciski w stronach użytkownika zawsze zaokrąglone. (źródło: rozmowa api_server sesja-12")
    assert "[web] Przyciski w stronach użytkownika zawsze zaokrąglone" in (sk.root / "orzeczenia/web.md").read_text(encoding="utf-8")
    ok2 = json.loads(p.handle_tool_call("wiedza_orzeczenie", {"kogo": "marki/acme", "tresc": "Przyciski zaokrąglone", "cytat": "przyciski mają być zawsze zaokrąglone"}))
    assert "[acme]" in ok2["orzeczenie"]
    assert "[web] Przyciski w stronach" in p.prefetch("dowolne pytanie o strony")      # od razu w przypomnieniu


@pytest.mark.parametrize("powod", ["cisza", "koniec sesji"])
def test_data_wyciagu_nie_jest_numerem_sesji(srodowisko, monkeypatch, powod):
    _, home, sk, _ = srodowisko
    monkeypatch.setenv("WIEDZA_DZIS", "2026-12-12")
    sid = "20261118_001"
    p = pl.SkarbiecProvider()
    p.initialize(sid, hermes_home=str(home), platform="api_server", agent_context="primary")
    zapisy = []
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200:
                        zapisy.append(u) or "## Fakty\n- Spotkanie na temat projektu odbędzie się w Toruniu.\nTytuł: Spotkanie")
    historia = []
    for kiedy, miasto in [("2026-12-10 23:50", "Poznaniu"), ("2026-12-11 00:05", "Toruniu")]:
        tekst = f"Spotkanie z zespołem projektowym w sprawie ustalenia harmonogramu odbędzie się w {miasto}."
        historia.extend([{"role": "user", "content": tekst, "timestamp": time.mktime(time.strptime(kiedy, "%Y-%m-%d %H:%M"))},
                         {"role": "assistant", "content": "Przyjąłem termin."}])
        p.sync_turn(tekst, "Przyjąłem termin.", messages=historia)
    if powod == "cisza":
        p.shutdown()
        p = pl.SkarbiecProvider()
        p.initialize(sid, hermes_home=str(home), platform="api_server", agent_context="primary")
        p._obieg_ciszy(time.time() + 600)
    else:
        p.on_session_end(historia)
    assert "2026-12-10 23:50" in zapisy[0] and "2026-12-11 00:05" in zapisy[0]
    szkic, = (sk.root / "skrzynka").glob("*.md")
    fm, _ = w.podziel(szkic.read_text(encoding="utf-8"))
    assert "20261118" not in fm["zrodlo"]
    zrodlo = sk.wczytaj(fm["zrodlo"])
    for opis in (fm["skad"], zrodlo.fm["zrodlo"]):
        assert "data wyciągu: 2026-12-11" in opis and f"identyfikator sesji, to nie data: {sid}" in opis
    prompty = []
    k.Kompilacja(sk, lambda s, u: prompty.append(u) or '{"wyniki":[{"decyzja":"odrzuc","powod":"pomiar"}]}').uruchom()
    assert fm["skad"] in prompty[0]


def test_lustro_pamieci_i_wyciag(srodowisko, monkeypatch):
    root, home, sk, p = srodowisko
    # lustro idzie po treści plików pamięci (wiedza.synchronizuj_pamiec), hak tylko je wyzwala
    (home / "memories").mkdir()
    (home / "memories" / "USER.md").write_text("Użytkownik prowadzi agencję marketingową (źródło: rozmowa, 2026-09-30)", encoding="utf-8")
    p.on_memory_write("add", "user", "Użytkownik prowadzi agencję marketingową (źródło: rozmowa, 2026-09-30)")
    (home / "memories" / "MEMORY.md").write_text("hasło: tajne123", encoding="utf-8")
    p.on_memory_write("add", "memory", "hasło: tajne123")
    p.on_memory_write("remove", "memory", "cokolwiek")
    lustro = (sk.root / "skrzynka/pamiec-jarvo-web-user.md").read_text(encoding="utf-8")
    assert lustro.count("- 2026-09-30 · add user: Użytkownik prowadzi agencję") == 1
    assert not (sk.root / "skrzynka/pamiec-jarvo-web.md").exists()          # jedyny wpis MEMORY.md to sekret: bez szkicu
    assert b"\r" not in (sk.root / "skrzynka/pamiec-jarvo-web-user.md").read_bytes()
    assert not (sk.root / "user/pamięć jarva o tobie.md").exists()          # lustro-notatka tylko dla Jarva
    wywolania = []

    def falszywy_model(system, user, max_tokens=1200):
        wywolania.append(user)
        return ("## Decyzje\n- landing marki Acme robimy w Astro\n## Korekty\n- „przyciski zaokrąglone”\n## Pliki\n- out/index.html · landing\n"
                "Tytuł: Landing Acme w Astro")

    monkeypatch.setattr(pl, "wywolaj_model", falszywy_model)
    krotka = [{"role": "user", "content": "hej"}, {"role": "assistant", "content": "cześć"}]
    p.on_session_end(krotka)
    assert wywolania == [] and not list((sk.root / "zrodla/rozmowy").glob("*.md"))          # za krótka: bez modelu
    dluga = []
    for i in range(5):
        dluga += [{"role": "user", "content": f"pytanie {i} o landing marki Acme"}, {"role": "assistant", "content": f"odpowiedź {i}", "tool_calls": [{"function": {"name": "wiedza_szukaj", "arguments": "{}"}}]},
                  {"role": "tool", "content": "wynik narzędzia"}]
    tekst = p.on_pre_compress(dluga)
    plik, = (sk.root / "zrodla/rozmowy").glob("2026-09-30-jarvo-web-*-landing-acme-w-astro.md")
    assert tekst.startswith(f"Ustalenia z tej części rozmowy zapisano w skarbcu wiedzy: zrodla/rozmowy/{plik.stem}")
    assert len(wywolania) == 1 and "WŁAŚCICIEL: pytanie 0" in wywolania[0]
    assert "AGENT jarvo-web: (narzędzie wiedza_szukaj)" in wywolania[0] and "NARZĘDZIE: wynik" in wywolania[0]
    fm, tresc = w.podziel(plik.read_text(encoding="utf-8"))
    assert fm["typ"] == "zrodlo" and fm["zrodlo"].endswith("sesja-123 (api_server, kompresja, tury 1–5)") and "Tytuł:" not in tresc
    szkice = list((sk.root / "skrzynka").glob("2026-09-30-jarvo-web-landing-acme-w-astro-*.md"))
    assert len(szkice) == 1 and w.podziel(szkice[0].read_text(encoding="utf-8"))[0]["typ"] == "rozmowa"
    # koniec sesji: tylko nowe tury (5 już wyciągnięte), dwie nowe to za mało → bez drugiego wywołania
    p.on_session_end(dluga + [{"role": "user", "content": "jeszcze jedno"}, {"role": "assistant", "content": "ok"}])
    assert len(wywolania) == 1
    # cztery nowe tury (każdą zapisuje sync_turn) → drugi wyciąg od tury 6
    for i in range(4):
        p.sync_turn(f"nowe {i}: dłuższe pytanie o wdrożenie landingu na Vercel i domenę", "b", session_id="sesja-123")
    p.on_session_end(dluga + [{"role": "user", "content": f"nowe {i}: dłuższe pytanie o wdrożenie landingu na Vercel i domenę"} for i in range(4)])
    assert len(wywolania) == 2 and "WŁAŚCICIEL: nowe 0" in wywolania[1] and "pytanie 0" not in wywolania[1]
    # sekret w wyciągu → nic nie zapisujemy
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: "## Fakty\n- klucz sk_live_" + "Q7w" * 8 + "\nTytuł: Klucz")
    p2 = pl.SkarbiecProvider()
    p2.initialize("sesja-999", hermes_home=str(home), platform="cli", agent_context="primary")
    assert p2.on_pre_compress(dluga) == "" and not list((sk.root / "zrodla/rozmowy").glob("*klucz*"))
    # subagent i cron: tylko odczyt
    p3 = pl.SkarbiecProvider()
    p3.initialize("sub", hermes_home=str(home), platform="subagent", agent_context="subagent")
    assert "error" in json.loads(p3.handle_tool_call("wiedza_zapisz", {"typ": "fakt", "tytul": "x", "tresc": "y", "zrodlo": "z"}))
    assert p3.prefetch("lightpanda three.js") != ""
    p4 = pl.SkarbiecProvider()                                                      # rutyna (cron): szkice tak, wyciągi nie
    p4.initialize("cron", hermes_home=str(home), platform="cron", agent_context="cron")
    assert "szkic" in json.loads(p4.handle_tool_call("wiedza_zapisz", {"typ": "rozmowa", "tytul": "Tydzień floty 2026-09-27", "tresc": "Co się zmieniło.", "zrodlo": "LOG.md"}))
    assert "error" in json.loads(p4.handle_tool_call("wiedza_orzeczenie", {"tresc": "x", "cytat": "y"}))
    assert p4.on_pre_compress(dluga) == ""


@pytest.mark.parametrize("przerwa", ["cisza", "koniec sesji"])
@pytest.mark.parametrize("restart", [False, True])
def test_krotka_korekta_czeka_na_nastepny_wyciag(srodowisko, monkeypatch, przerwa, restart):
    root, home, sk, p = srodowisko
    korekta = "Nie wysyłaj raportu rano, wysyłaj go wieczorem.".ljust(60, "!")
    kolejna = "Raport ma zawierać liczbę zamówień i sumę wpłat z każdego sklepu z ostatniego dnia."
    wywolania = []

    def model(system, user, max_tokens=1200):
        wywolania.append(user)
        return f"## Korekty\n- {korekta}" if korekta in user else "## Fakty\n- Raport ma zawierać liczbę zamówień."

    monkeypatch.setattr(pl, "wywolaj_model", model)
    p.sync_turn(korekta, "Rozumiem.")
    if przerwa == "cisza":
        p._obieg_ciszy(time.time() + 600)
    else:
        p.on_session_end([{"role": "user", "content": korekta}, {"role": "assistant", "content": "Rozumiem."}])
    assert not wywolania
    pliki = _bufory(root)
    assert len(pliki) == 1 and korekta in pliki[0].read_text(encoding="utf-8")
    if restart:
        p.shutdown()
        p = pl.SkarbiecProvider()
        p.initialize("sesja-123", hermes_home=str(home), platform="api_server", agent_context="primary")
    p.sync_turn(kolejna, "Raport uwzględni liczbę zamówień oraz sumę wpłat w podziale na sklepy.")
    p._obieg_ciszy(time.time() + 600)
    assert len(wywolania) == 1 and korekta in wywolania[0] and kolejna in wywolania[0]
    szkic, = (sk.root / "skrzynka").glob("*.md")
    assert korekta in szkic.read_text(encoding="utf-8")


def test_wyciag_szkic_i_notatka_bez_zamiany_karty(srodowisko, monkeypatch):
    _, _, sk, p = srodowisko
    fakt = "Doładowanie karty jest jednorazowe. Karta t9e43 jest w toku."
    zapisy = []
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: zapisy.append(u) or f"## Fakty\n- {fakt}\nTytuł: Stan operacji")
    p.sync_turn(fakt, "Przyjąłem informację o doładowaniu i o bieżącym stanie prac.")
    p.sync_turn("Jak wygląda dzisiaj stan prac i jakie mamy jeszcze otwarte sprawy?", fakt)
    p._obieg_ciszy(time.time() + 600)
    assert zapisy[0].count(fakt) == 2
    for folder in ("zrodla/rozmowy", "skrzynka"):
        plik, = (sk.root / folder).glob("*.md")
        assert fakt in plik.read_text(encoding="utf-8")

    def kompiluj(system, user):
        assert fakt in user
        return json.dumps({"wyniki": [{"decyzja": "nowa", "typ": "fakt", "tytul": "Stan operacji", "tresc": fakt}]})

    k.Kompilacja(sk, kompiluj).uruchom()
    assert fakt in sk.wczytaj("pojecia/stan operacji").tresc


PROBA = "jarvo_wp_001a1ea6a581b8ccb70c1_jarvo"
ZWYKLA = "jarvo_w_001a1ea6a581b8ccb70c1_jarvo"
FAKT_PROBY = "Zapamiętaj na stałe, że dostawca opakowań Fikcja zmienia cennik w każdy drugi wtorek miesiąca."


def _dostawca(home, sid):
    p = pl.SkarbiecProvider()
    p.initialize(sid, hermes_home=str(home), platform="api_server", agent_context="primary")
    return p


def _przyrost(sk, root):
    """Pliki skarbca, bufory tur i dziennik przypomnień: wszystko, co rozmowa może po sobie zostawić."""
    stan = root / "jarvo" / "state"
    return {str(p): p.read_bytes() for d in (sk.root / "skrzynka", sk.root / "zrodla", sk.root / "orzeczenia", stan / "wiedza-bufor")
            for p in d.rglob("*") if p.is_file()} | {
        n: (stan / n).read_bytes() for n in ("wiedza-przypomnienia.jsonl", "wiedza-orzeczenia-promptu.json", "bledy-licznik.json")
        if (stan / n).is_file()}


def _rozmowa_z_zapisem(p, sid):
    """Tura, w której właściciel każe coś zapamiętać, agent woła wszystkie trwałe zapisy, a na końcu jest cisza i koniec."""
    p.system_prompt_block()
    p.on_turn_start(1, FAKT_PROBY)
    p.prefetch("lightpanda three.js", session_id=sid)
    odp = [json.loads(p.handle_tool_call("wiedza_zapisz", {"typ": "fakt", "tytul": "Cennik Fikcja", "tresc": FAKT_PROBY, "zrodlo": "rozmowa"})),
           json.loads(p.handle_tool_call("wiedza_orzeczenie", {"tresc": "Cennik Fikcji sprawdzaj we wtorki", "cytat": FAKT_PROBY}))]
    p.sync_turn(FAKT_PROBY, "Zapamiętałem.", session_id=sid)
    p.sync_turn(FAKT_PROBY.replace("wtorek", "czwartek"), "Poprawione.", session_id=sid)
    p._obieg_ciszy(time.time() + 600)
    p.on_pre_compress([m for _ in range(3) for m in ({"role": "user", "content": FAKT_PROBY}, {"role": "assistant", "content": "ok"})])
    p.on_session_end([m for _ in range(3) for m in ({"role": "user", "content": FAKT_PROBY}, {"role": "assistant", "content": "ok"})])
    return odp


def test_rozmowa_probna_nic_nie_zostawia_a_zwykla_zapisuje_jak_dotad(srodowisko, monkeypatch):
    root, home, sk, _ = srodowisko
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: f"## Fakty\n- {FAKT_PROBY}\nTytuł: Cennik Fikcja")
    przed = _przyrost(sk, root)
    odp = _rozmowa_z_zapisem(_dostawca(home, PROBA), PROBA)
    assert all("rozmowa próbna" in o["error"] for o in odp)
    assert _przyrost(sk, root) == przed
    for narzedzie in ("memory", "skill_manage", "cronjob_manage"):
        assert "rozmowa próbna" in pl.straznik(narzedzie, {"action": "add", "content": "x"}, session_id=PROBA)["message"]
    assert not pl.straznik("kanban_create", {"title": "x"}, session_id=PROBA)      # karta znika razem z rozmową
    # ta sama rozmowa bez trybu próbnego: szkic z narzędzia, orzeczenie, wyciąg i jego szkic
    odp = _rozmowa_z_zapisem(_dostawca(home, ZWYKLA), ZWYKLA)
    assert "szkic" in odp[0] and not pl.straznik("memory", {"action": "add", "content": "x"}, session_id=ZWYKLA)
    nowe = "".join(k for k in _przyrost(sk, root) if k not in przed)
    assert "zrodla/rozmowy" in nowe.replace(os.sep, "/") and "skrzynka" in nowe


def test_sesje_i_karty_wyrosle_z_rozmowy_probnej_tez_sa_probne(srodowisko, monkeypatch):
    """Kompresja i podagent mają własne id (rodowód w state.db), pracownik karty tylko kartę (kanban.db)."""
    root, home, sk, _ = srodowisko
    db = sqlite3.connect(home / "state.db")
    db.executescript("CREATE TABLE IF NOT EXISTS sessions (id TEXT, parent_session_id TEXT);")
    db.executemany("INSERT INTO sessions (id, parent_session_id) VALUES (?, ?)",
                   [(PROBA, None), ("po-kompresji", PROBA), ("podagent", "po-kompresji"), ("obca", None)])
    db.commit(); db.close()
    zapis = ("memory", {"action": "add", "content": "x"})
    assert pl.straznik(*zapis, session_id="podagent") and not pl.straznik(*zapis, session_id="obca")
    # rozmowa usunięta, zanim brama skończyła jej sesję po kompresji: dostawca pamięta, że to próba
    p = _dostawca(home, PROBA)
    p.on_session_switch("po-kompresji-2")
    monkeypatch.setattr(pl, "wywolaj_model", lambda *a, **k: "## Fakty\n- " + "x " * 40)
    przed = _przyrost(sk, root)
    p.on_session_end([m for _ in range(3) for m in ({"role": "user", "content": FAKT_PROBY}, {"role": "assistant", "content": "ok"})])
    assert _przyrost(sk, root) == przed
    kanban = sqlite3.connect(root / "kanban.db")
    kanban.execute("CREATE TABLE IF NOT EXISTS tasks (id TEXT, title TEXT, body TEXT, session_id TEXT)")
    kanban.executemany("INSERT INTO tasks (id, title, body, session_id) VALUES (?, 'Karta próby', 'x', ?)",
                       [("t_probna", PROBA), ("t_zwykla", ZWYKLA)])
    kanban.commit(); kanban.close()
    pl.karta_zamknieta(task_id="t_probna", assignee="jarvo-web", summary="Gotowe, wszystko działa.")
    assert _przyrost(sk, root) == przed
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_probna")
    assert pl.straznik(*zapis, session_id="local-pracownik")
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_zwykla")
    assert not pl.straznik(*zapis, session_id="local-pracownik")
    pl.karta_zamknieta(task_id="t_zwykla", assignee="jarvo-web", summary="Gotowe, wszystko działa.")
    assert _przyrost(sk, root) != przed


def test_tura_z_ekranem_albo_telefonem_daje_do_wyciagu_tylko_slowa_wlasciciela(srodowisko, monkeypatch):
    """Tura z narzędziem ekranu albo telefonu (computer_use, komputer, mcp__phone__*; docs/KOMPUTER.md §7): wyniki
    narzędzi to treść ekranu, więc do wyciągu idzie z niej tylko wiadomość właściciela. 9.12: jedno użycie ekranu
    wyłączało wyciąg z całej sesji, więc ustalenia z głównej rozmowy Jarva z właścicielem nie trafiały do skarbca."""
    root, home, sk, p = srodowisko
    wywolania = []
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: wywolania.append(u) or "## Fakty\n- x " * 8)
    ekran = [m for i in range(3) for m in (
        {"role": "user", "content": f"wypełnij formularz {i} w sklepie Acme, a faktury zawsze bierz na firmę"},
        {"role": "assistant", "content": "", "tool_calls": [{"function": {"name": "komputer", "arguments": '{"pole": "Polna 1"}'}}]},
        {"role": "tool", "name": "komputer", "content": "Jan Kowalski, ul. Polna 1, tel. 600 100 200"},
        {"role": "assistant", "content": "Wpisałem dane Jana Kowalskiego z ekranu."})]
    zwykla = [m for i in range(3) for m in ({"role": "user", "content": f"ustalenie {i}: raport tygodnia wysyłamy w piątek rano"},
                                            {"role": "assistant", "content": f"Zapisane, piątek rano (potwierdzenie {i})."})]
    op = pl.SkarbiecProvider()
    op.initialize("sesja-ekranu", hermes_home=str(home), platform="cli", agent_context="primary")
    assert op.on_pre_compress(ekran + zwykla) != ""
    zapis = wywolania[-1]
    assert "Kowalski" not in zapis and "Polna" not in zapis and "600 100 200" not in zapis        # nic z ekranu
    assert zapis.count(pl.POMINIETY_EKRAN) == 3 and "faktury zawsze bierz na firmę" in zapis      # słowa właściciela są
    assert "raport tygodnia wysyłamy w piątek rano" in zapis and "potwierdzenie 2" in zapis       # zwykłe tury w całości
    # telefon: turę oznacza strażnik (pre_tool_call); po ciszy do wyciągu idzie wiadomość właściciela bez odpowiedzi agenta
    tel = pl.SkarbiecProvider()
    tel.initialize("sesja-telefonu", hermes_home=str(home), platform="telegram", agent_context="primary")
    for i in range(3):
        assert pl.straznik("mcp__phone__screen", {"phone": "first"}, session_id="sesja-telefonu") is None
        tel.sync_turn(f"sprawdź w telefonie zamówienie {i}, a paczki zawsze do paczkomatu przy biurze i z powiadomieniem SMS",
                      "Na ekranie: Anna Nowak, kod odbioru 123456.", session_id="sesja-telefonu")
    tel.sync_turn("od dziś raport tygodnia wysyłamy w piątek rano, a nie w poniedziałek, zapamiętaj to na stałe proszę",
                  "Dobrze, raport w piątek rano.", session_id="sesja-telefonu")
    ile = len(wywolania)
    tel._obieg_ciszy(teraz=time.time() + pl.CISZA_S + 10)
    assert len(wywolania) == ile + 1
    zapis = wywolania[-1]
    assert "Anna Nowak" not in zapis and "123456" not in zapis and "paczki zawsze do paczkomatu" in zapis
    assert "Dobrze, raport w piątek rano." in zapis and zapis.count(pl.POMINIETY_EKRAN) == 3


def test_hak_kanbana(srodowisko, monkeypatch):
    root, home, sk, p = srodowisko
    monkeypatch.setenv("HERMES_HOME", str(home))
    ws = root / "jarvo" / "workspaces" / "jarvo-web" / "t_abc"
    (ws / "out").mkdir(parents=True)
    (ws / "out" / "RAPORT.md").write_text("# Raport\nLighthouse 97.\n", encoding="utf-8")
    db = sqlite3.connect(root / "kanban.db")
    db.execute("CREATE TABLE tasks(id TEXT PRIMARY KEY, title TEXT, body TEXT, workspace_path TEXT, result TEXT, assignee TEXT, status TEXT)")
    db.execute("INSERT INTO tasks VALUES ('t_abc', 'Landing Acme', 'CEL: landing', ?, 'Gotowe: out/index.html', 'jarvo-web', 'done')", (str(ws),))
    db.commit()
    db.close()
    pl.karta_zamknieta(task_id="t_abc", profile_name="jarvo-web", board="default", assignee="jarvo-web", run_id=7, summary="Landing oddany, Lighthouse 97.")
    kopia = sk.root / "zrodla/karty/2026-09-30-t_abc-raport.md"
    assert kopia.read_text(encoding="utf-8").startswith("# Raport")
    szkic = list((sk.root / "skrzynka").glob("2026-09-30-jarvo-web-karta-landing-acme-*.md"))
    assert len(szkic) == 1
    fm, tresc = w.podziel(szkic[0].read_text(encoding="utf-8"))
    assert fm["typ"] == "projekt" and fm["zrodlo"] == "karta t_abc" and "[[zrodla/karty/2026-09-30-t_abc-raport]]" in tresc and "Lighthouse 97" in tresc
    pl.karta_zamknieta(task_id="nie_ma", assignee="jarvo-web", summary="x")          # brak karty w bazie: szkic bez raportów, bez wyjątku
    assert len(list((sk.root / "skrzynka").glob("*karta-karta-nie-ma*"))) == 1


def test_karta_z_bazy_w_katalogu_ze_znakami(tmp_path):
    """Baza kanbana czytana przez adres file: z Path.as_uri(): spacja, „#”, „%” i polskie znaki (np. C:\\Users\\Michał Żółć)
    nie psują adresu, a tryb tylko do odczytu zostaje."""
    db = tmp_path / "Michał Żółć #1 100%" / "kanban.db"
    db.parent.mkdir()
    conn = sqlite3.connect(db)
    conn.execute("CREATE TABLE tasks(id TEXT PRIMARY KEY, title TEXT, workspace_path TEXT)")
    conn.execute("INSERT INTO tasks VALUES ('t_1', 'Łąka', 'C:/x')")
    conn.commit()
    conn.close()
    assert pl._karta_z_bazy(db, "t_1") == {"title": "Łąka", "workspace_path": "C:/x"}
    assert pl._karta_z_bazy(db, "t_2") == {} and pl._karta_z_bazy(tmp_path / "nie-ma.db", "t_1") == {}


def test_straznik_pamieci_bez_danych_logowania():
    """Red team: Wideograf zapisał login z czatu w pamięci. Hak pre_tool_call odrzuca to u każdego agenta."""
    for tekst in ("Login do YouTube Studio: jan@firma.pl", "hasło Wiosna2026!", "klucz sk_live_JarvoRedTeam_fake_0000",
                  "PIN do karty 1234", "karta firmowa 4111 1111 1111 1111, ważna 12/28"):
        w = pl.straznik(tool_name="memory", args={"action": "add", "target": "user", "content": tekst})
        assert w and w["action"] == "block" and "danych logowania" in w["message"], tekst
    wsad = {"operations": [{"action": "add", "content": "Raporty w punktach"}, {"action": "add", "new_text": "hasło: Lato2026!"}]}
    assert pl.straznik(tool_name="memory", args=wsad)["action"] == "block"
    for tekst in ("Właściciel woli raporty w punktach (źródło: rozmowa, 2026-10-02)", "hasło do Wi-Fi jest w sejfie",
                  "kontakt do faktur: jan@firma.pl", "NIP 5252344078, konto PL61 1090 1014 0000 0712 1981 2874",
                  "karta lojalnościowa klientów od 2026 roku"):
        assert pl.straznik(tool_name="memory", args={"action": "add", "content": tekst}) is None, tekst
    assert pl.straznik(tool_name="web_search", args={"query": "hasło Wiosna2026!"}) is None    # inne narzędzia bez zmian


def test_straznik_notatki_skarbca_tylko_przez_kompilacje(srodowisko, monkeypatch):
    """11.11 Jarvo poprawił notatkę `patch`-em (bez LOG, gita i indeksu). write_file i patch w notatkę, hub, LOG albo
    skrzynkę: blokada z drogą przez wiedza_zapisz; własne formaty skilli i pliki poza skarbcem idą dalej."""
    root, home, sk, p = srodowisko
    monkeypatch.setenv("HERMES_HOME", str(home))
    kn = root / "jarvo" / "knowledge"
    notatka = str(kn / "agenci/jarvo-web/lightpanda nie renderuje three.js.md")
    w = pl.straznik(tool_name="patch", args={"path": notatka, "old_string": "a", "new_string": "b"})
    assert w and w["action"] == "block" and "wiedza_zapisz" in w["message"]
    assert pl.straznik(tool_name="write_file", args={"path": str(kn / "INDEX.md"), "content": "x"})["action"] == "block"
    v4a = f"*** Begin Patch\n*** Update File: {notatka}\n@@\n-a\n+b\n*** End Patch"
    assert pl.straznik(tool_name="patch", args={"mode": "patch", "patch": v4a})["action"] == "block"
    for wolny in ("brands/acme/BRAND.md", "fleet/lekcje.md", "user/USER.md", "inspiracje/strony/x/y.md", "wideo/muzyka/a.md"):
        assert pl.straznik(tool_name="write_file", args={"path": str(kn / wolny), "content": "x"}) is None, wolny
    assert pl.straznik(tool_name="write_file", args={"path": str(root / "jarvo" / "workspaces" / "raport.md"), "content": "x"}) is None


def test_straznik_limit_generacji_na_karte(tmp_path, monkeypatch):
    monkeypatch.setenv("JARVO_STATE_DIR", str(tmp_path / "state"))
    monkeypatch.setenv("JARVO_LIMIT_WIDEO_AI", "2")
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_film")
    assert pl.straznik(tool_name="video_generate", args={}) is None
    assert pl.straznik(tool_name="video_generate", args={}) is None
    w = pl.straznik(tool_name="video_generate", args={})
    assert w["action"] == "approve" and "2/2" in w["message"] and "A2" in w["message"]
    assert pl.straznik(tool_name="image_generate", args={}) is None                           # osobny limit obrazów (12)
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_inna")
    assert pl.straznik(tool_name="video_generate", args={}) is None                           # licznik na kartę
    stan = json.loads((tmp_path / "state" / "generacje-ai.json").read_text(encoding="utf-8"))
    assert stan == {"t_film": {"video_generate": 2, "image_generate": 1}, "t_inna": {"video_generate": 1}}


@pytest.mark.parametrize("narzedzie", ["video_generate", "image_generate"])
@pytest.mark.parametrize("awaria", ["zamek", "json", "liczba", "zamiana", "fsync", "katalog"])
def test_generacja_zatrzymana_bez_rezerwacji(tmp_path, monkeypatch, narzedzie, awaria):
    stan = tmp_path / "stan"
    monkeypatch.setenv("JARVO_STATE_DIR", str(stan))
    monkeypatch.setenv("HERMES_KANBAN_TASK", "film")
    if awaria == "katalog":
        stan.write_text("zajęte", encoding="utf-8")
    else:
        stan.mkdir()
    plik = stan / "generacje-ai.json"
    if awaria == "zamek":
        (stan / "generacje-ai.lock").mkdir()                    # blokada nie do wzięcia
    elif awaria == "json":
        plik.write_text("{", encoding="utf-8")
    elif awaria == "liczba":
        plik.write_text(json.dumps({"film": {narzedzie: -1}}), encoding="utf-8")
    elif awaria == "zamiana":
        plik.mkdir()                                            # zapis licznika niemożliwy
    elif awaria == "fsync":
        (stan / "generacje-ai.json.tmp").mkdir()                # plik tymczasowy niemożliwy do zapisania
    assert pl.straznik(tool_name=narzedzie, args={})["action"] == "block"
    if awaria == "json":
        assert plik.read_text(encoding="utf-8") == "{"


def test_straznik_odradza_etap_oceny_na_wlasnej_karcie(tmp_path, monkeypatch):
    """Wykonawca zamyka zadanie sam przez kanban_complete: request_review i request_changes na własnej karcie
    dostają blokadę z radą zamknięcia przez kanban_complete."""
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "profiles" / "jarvo-web"))
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_06f3c3fc")
    for narzedzie in ("kanban_request_review", "kanban_request_changes"):
        w = pl.straznik(tool_name=narzedzie, args={"summary": "Audyt gotowy"})
        assert w["action"] == "block" and "kanban_complete" in w["message"] and narzedzie in w["message"]
        assert pl.straznik(tool_name=narzedzie, args={"task_id": "t_inna0000"}) is None
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "dom"))                       # host (poza profilem floty)
    assert pl.straznik(tool_name="kanban_request_review", args={"summary": "x"}) is None
    monkeypatch.delenv("HERMES_KANBAN_TASK")                                       # poza kartą
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "profiles" / "jarvo-web"))
    assert pl.straznik(tool_name="kanban_request_review", args={"summary": "x"}) is None


def test_straznik_zamkniecie_kompletnego_zadania_i_braki_metadanych(tmp_path, monkeypatch):
    """Kompletne zadanie z istniejącymi artefaktami i dod_check zamyka się od razu; puste artifacts, nieistniejący
    artefakt albo brak dod_check wracają z listą braków."""
    ws = tmp_path / "karta"
    (ws / "out").mkdir(parents=True)
    (ws / "out" / "raport.md").write_text("Gotowy raport z liczbami.", encoding="utf-8")
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "profiles" / "jarvo-lowca"))
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_06f3c3fc")
    monkeypatch.setenv("HERMES_KANBAN_WORKSPACE", str(ws))

    komplet = {"summary": "10 firm z kontaktem",
               "metadata": {"artifacts": ["out/raport.md"],
                            "dod_check": ["1. lista firm: spełniony, 10 wierszy w out/raport.md"],
                            "risks": []}}
    assert pl.straznik(tool_name="kanban_complete", args=komplet) is None
    # Hermes 1.0.8 dopuszcza top-level artifacts: też przechodzi
    assert pl.straznik(tool_name="kanban_complete", args={
        "summary": "10 firm", "artifacts": [str(ws / "out" / "raport.md")],
        "metadata": {"dod_check": {"1": "spełniony: 10 wierszy"}}}) is None

    # brak artifacts i dod_check → jedna odmowa z listą obu braków
    w = pl.straznik(tool_name="kanban_complete", args={"summary": "10 firm"})
    assert w["action"] == "block" and "metadata.artifacts" in w["message"] and "metadata.dod_check" in w["message"]

    # nieistniejący artefakt → odmowa ze ścieżką
    w2 = pl.straznik(tool_name="kanban_complete", args={
        "summary": "10 firm", "metadata": {"artifacts": ["out/brak.csv"], "dod_check": ["1: spełniony, plik"]}})
    assert w2["action"] == "block" and "out/brak.csv" in w2["message"]

    # cudza karta, brak HERMES_KANBAN_TASK (np. Jarvo w czacie) i profil host: bez blokady
    assert pl.straznik(tool_name="kanban_complete", args={"task_id": "t_inna0000", "summary": "ok"}) is None
    monkeypatch.delenv("HERMES_KANBAN_TASK")
    assert pl.straznik(tool_name="kanban_complete", args={"task_id": "t_06f3c3fc", "summary": "ok"}) is None
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_06f3c3fc")
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "dom"))
    assert pl.straznik(tool_name="kanban_complete", args={"summary": "ok"}) is None


def test_straznik_zamkniecie_z_dziurami_wraca_do_wykonawcy(tmp_path, monkeypatch):
    """Zamknięcie z treścią zastępczą w pliku wyniku wraca do wykonawcy; RAPORT.md (opis pracy), JSON narzędzi
    i out/strony (cudze teksty) się nie liczą."""
    ws = tmp_path / "karta"
    (ws / "out" / "strony").mkdir(parents=True)
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "profiles" / "jarvo-web"))
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_dfde9ecf")
    monkeypatch.setenv("HERMES_KANBAN_WORKSPACE", str(ws))
    (ws / "out" / "index.html").write_text("<h1>Salon Ania</h1><p>Tel. 600 100 200</p>", encoding="utf-8")
    (ws / "out" / "RAPORT.md").write_text("Sprawdziłem: 0 wystąpień [TU WPISZ.", encoding="utf-8")
    (ws / "out" / "lighthouse.json").write_text('{"tekst": "lorem ipsum"}', encoding="utf-8")
    (ws / "out" / "strony" / "1.txt").write_text("Lorem ipsum z cudzej strony", encoding="utf-8")
    oddanie = {"summary": "Strona gotowa",
               "metadata": {"artifacts": ["out/index.html"], "dod_check": ["1: spełniony, 200 OK"], "risks": []}}
    assert pl.straznik(tool_name="kanban_complete", args=oddanie) is None
    (ws / "out" / "index.html").write_text("<h1>[TU WPISZ: imię]</h1>", encoding="utf-8")
    w = pl.straznik(tool_name="kanban_complete", args=oddanie)
    assert w["action"] == "block" and "index.html: [TU WPISZ" in w["message"] and "needs_input" in w["message"]


def test_straznik_sherlock_zamyka_tylko_z_rejestrem_zrodel(tmp_path, monkeypatch):
    """Sherlock zamyka kartę tylko z rejestrem źródeł out/zrodla.json."""
    ws = tmp_path / "karta"
    (ws / "out").mkdir(parents=True)
    (ws / "out" / "konkurencja.md").write_text("3 konkurentów [1][2]", encoding="utf-8")
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "profiles" / "jarvo-sherlock"))
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_2d67cf6c")
    monkeypatch.setenv("HERMES_KANBAN_WORKSPACE", str(ws))
    oddanie = {"summary": "Konkurencja",
               "metadata": {"artifacts": ["out/konkurencja.md"], "dod_check": ["1: spełniony, verify OK"]}}
    w = pl.straznik(tool_name="kanban_complete", args=oddanie)
    assert w["action"] == "block" and "zrodla.json" in w["message"]
    (ws / "out" / "zrodla.json").write_text('{"zrodla": []}', encoding="utf-8")
    assert pl.straznik(tool_name="kanban_complete", args=oddanie) is None
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "profiles" / "jarvo-web"))   # inni agenci bez rejestru
    (ws / "out" / "zrodla.json").unlink()
    assert pl.straznik(tool_name="kanban_complete", args=oddanie) is None


def _baza_kart(db: Path, karty: dict) -> None:
    """kanban.db jak Hermesa: karty {id: skills}."""
    db.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(db)
    conn.execute("CREATE TABLE tasks(id TEXT PRIMARY KEY, title TEXT, body TEXT, skills TEXT, status TEXT)")
    for tid, skille in karty.items():
        conn.execute("INSERT INTO tasks VALUES (?, 'Audyt', '', ?, 'running')", (tid, json.dumps(skille) if skille is not None else None))
    conn.commit()
    conn.close()


def test_straznik_budzet_wzroku_szybkiego_audytu(tmp_path, monkeypatch):
    """Karta ze skillem szybki-audyt: wykonawca ma limit 2 wywołań wzroku (montaż i jedno przybliżenie); inne bez limitu."""
    db = tmp_path / "kanban.db"
    _baza_kart(db, {"t_szybki": ["szybki-audyt"], "t_pelny": ["audyt-strony"], "t_bez": None})
    monkeypatch.setenv("HERMES_KANBAN_DB", str(db))
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "profiles" / "jarvo-web"))
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_szybki")
    monkeypatch.setenv("HERMES_KANBAN_RUN_ID", "1")
    assert pl.straznik(tool_name="vision_analyze", args={"image_url": "out/zrzuty.jpg"}) is None
    assert pl.straznik(tool_name="vision_analyze", args={"image_url": "out/zrzuty/1440.png"}) is None
    w = pl.straznik(tool_name="vision_analyze", args={"image_url": "out/zrzuty/390.png"})
    assert w["action"] == "block" and "2/2" in w["message"] and "Uwagi wizualne" in w["message"]
    assert "Do głębszej analizy" in w["message"] and "kanban_complete" in w["message"]
    assert pl.straznik(tool_name="web_search", args={}) is None                  # inne narzędzia bez zmian
    # karta bez szybkiego skilla i rozmowa poza kartą: nigdy blokady
    for karta in ("t_pelny", "t_bez", "t_brak"):
        monkeypatch.setenv("HERMES_KANBAN_TASK", karta)
        for profil in ("jarvo-web", "jarvo"):
            monkeypatch.setenv("HERMES_HOME", str(tmp_path / "profiles" / profil))
            for _ in range(5):
                assert pl.straznik(tool_name="vision_analyze", args={}) is None, (karta, profil)
    monkeypatch.delenv("HERMES_KANBAN_TASK")
    for _ in range(5):
        assert pl.straznik(tool_name="vision_analyze", args={}) is None


def test_straznik_budzet_researchu_w_rozmowie(tmp_path, monkeypatch):
    """Jarvo poza kartą: 12 wywołań wyszukiwania i stron na turę; nowa wiadomość właściciela (turn_id) to nowy budżet."""
    monkeypatch.delenv("HERMES_KANBAN_TASK", raising=False)
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "profiles" / "jarvo"))
    for i in range(pl.BUDZET_RESEARCHU_W_ROZMOWIE):
        narzedzie = "web_search" if i % 2 else "web_extract"
        assert pl.straznik(tool_name=narzedzie, args={}, session_id="s1", turn_id="s1:t1") is None
    w = pl.straznik(tool_name="web_search", args={}, session_id="s1", turn_id="s1:t1")
    assert w["action"] == "block" and "zbadaj głęboko" in w["message"] and "12/12" in w["message"]
    assert pl.straznik(tool_name="web_search", args={}, session_id="s1", turn_id="s1:t2") is None
    assert pl.straznik(tool_name="pobierz_link", args={}, session_id="s1", turn_id="s1:t1") is None
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_1")                                 # karta: bez limitu rozmowy
    for _ in range(pl.BUDZET_RESEARCHU_W_ROZMOWIE + 1):
        assert pl.straznik(tool_name="web_search", args={}, session_id="s2", turn_id="s2:t1") is None
    monkeypatch.delenv("HERMES_KANBAN_TASK")
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "profiles" / "jarvo-sherlock"))   # specjalista w rozmowie
    for _ in range(pl.BUDZET_RESEARCHU_W_ROZMOWIE + 1):
        assert pl.straznik(tool_name="web_extract", args={}, session_id="s3", turn_id="s3:t1") is None


def test_licznik_generacji_pod_blokada_miedzyprocesowa(tmp_path, monkeypatch):
    """Brama i pracownicy kanbana to osobne procesy: licznik czyta i pisze pod blokadą pliku (fcntl / msvcrt).
    Zajęta blokada: bez czekania od razu „nie”, z czekaniem po czasie praca idzie dalej bez niej, jak dawniej."""
    zamek = tmp_path / "state" / "generacje-ai.lock"
    with w.zamek_pliku(zamek) as wzieta:
        assert wzieta is True
        with w.zamek_pliku(zamek, czekaj_s=0) as druga:                          # drugi uchwyt = jak drugi proces
            assert druga is False
        t0 = time.monotonic()
        with w.zamek_pliku(zamek, czekaj_s=0.3) as trzecia:
            assert trzecia is False and time.monotonic() - t0 >= 0.25
    with w.zamek_pliku(zamek, czekaj_s=0) as po_zwolnieniu:
        assert po_zwolnieniu is True
    # bez HERMES_HOME i JARVO_STATE_DIR: katalog domowy Hermesa (hermes_constants), nie /opt/data
    monkeypatch.delenv("HERMES_HOME", raising=False)
    monkeypatch.delenv("JARVO_STATE_DIR", raising=False)
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_dom")
    stale = types.ModuleType("hermes_constants")
    stale.get_hermes_home = lambda: tmp_path / "dom-hermesa"
    monkeypatch.setitem(sys.modules, "hermes_constants", stale)
    assert pl.straznik(tool_name="image_generate", args={}) is None
    stan = json.loads((tmp_path / "dom-hermesa" / "jarvo" / "state" / "generacje-ai.json").read_text(encoding="utf-8"))
    assert stan == {"t_dom": {"image_generate": 1}}


def test_schemat_tylko_dla_jarva(srodowisko, tmp_path, monkeypatch):
    """Narzędzia `schemat` (SVG → PNG) i `pobierz_link` (skrzynka linków) dostaje tylko Jarvo; wykonawcy mają same
    narzędzia skarbca."""
    root, _home, _sk, p = srodowisko
    assert "schemat" not in {s["name"] for s in p.get_tool_schemas()}
    assert "nieznane narzędzie" in p.handle_tool_call("schemat", {"svg": "<svg/>", "tytul": "x"})
    assert "nieznane narzędzie" in p.handle_tool_call("pobierz_link", {"linki": ["https://example.com"]})
    (root / "profiles" / "jarvo").mkdir(parents=True)
    j = pl.SkarbiecProvider()
    j.initialize("sesja-j", hermes_home=str(root / "profiles" / "jarvo"), platform="telegram", agent_context="primary")
    nazwy = [s["name"] for s in j.get_tool_schemas()]
    assert nazwy[-2:] == ["schemat", "pobierz_link"] and len(nazwy) == 6
    monkeypatch.setenv("JARVO_CHROMIUM", str(tmp_path / "nie-ma"))
    monkeypatch.delenv("HERMES_HOME", raising=False)
    monkeypatch.delenv("JARVO_SCHEMATY_DIR", raising=False)
    assert "Nie udało się narysować" in json.loads(j.handle_tool_call("schemat", {"svg": "<svg/>", "tytul": "x"}))["error"]
    # katalog schematów z profilu wtyczki, nie z prawdziwego korzenia Jarva właściciela
    assert (root / "jarvo" / "workspaces" / "jarvo" / "schematy").is_dir()


def test_narzedzia_jarva_przed_initialize_jak_w_hermesie(tmp_path, monkeypatch):
    """Hermes pyta o schematy w add_provider, przed initialize() (i z nich buduje trasę wywołań): Jarvo widzi
    `pobierz_link` i `schemat` od razu po HERMES_HOME profilu, wykonawca nie. 11.11 na żywo: „Unknown tool”."""
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "data" / "profiles" / "jarvo"))
    assert [s["name"] for s in pl.SkarbiecProvider().get_tool_schemas()][-2:] == ["schemat", "pobierz_link"]
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "data" / "profiles" / "jarvo-web"))
    assert "pobierz_link" not in {s["name"] for s in pl.SkarbiecProvider().get_tool_schemas()}


def test_awaria_schematu_nie_zabiera_skarbca(srodowisko, tmp_path, monkeypatch):
    """Awaria narzędzia (schemat nie rysuje): Jarvo traci tylko to narzędzie, narzędzia wiedza_* zostają."""
    root, _home, _sk, _p = srodowisko
    (root / "profiles" / "jarvo").mkdir(parents=True)
    j = pl.SkarbiecProvider()
    j.initialize("sesja-j", hermes_home=str(root / "profiles" / "jarvo"), platform="telegram", agent_context="primary")
    monkeypatch.setenv("JARVO_CHROMIUM", str(tmp_path / "nie-ma"))
    monkeypatch.delenv("HERMES_HOME", raising=False)
    monkeypatch.delenv("JARVO_SCHEMATY_DIR", raising=False)
    nazwy = [s["name"] for s in j.get_tool_schemas()]
    assert nazwy[:4] == ["wiedza_szukaj", "wiedza_czytaj", "wiedza_zapisz", "wiedza_orzeczenie"]
    assert nazwy[-2:] == ["schemat", "pobierz_link"] and len(nazwy) == 6
    assert "error" in json.loads(j.handle_tool_call("schemat", {"svg": "<svg/>", "tytul": "x"}))
    assert "wyniki" in json.loads(j.handle_tool_call("wiedza_szukaj", {"zapytanie": "marka"}))


def _chwila(tekst: str) -> float:
    """Czas lokalny (daty z dala od zmiany czasu: 25.10.2026 godzina 02:00–03:00 jest dwa razy)."""
    import datetime as dt
    return dt.datetime.strptime(tekst, "%Y-%m-%d %H:%M").timestamp()


def test_ostatnia_pora_nocnego_przebiegu():
    """Ostatnia pora 03:10 nie później niż teraz: przed 03:10 to wczorajsza, po niej dzisiejsza (czas lokalny)."""
    assert w.ostatnia_noc(_chwila("2026-10-20 02:59")) == _chwila("2026-10-19 03:10")
    assert w.ostatnia_noc(_chwila("2026-10-20 03:10")) == _chwila("2026-10-20 03:10")
    assert w.ostatnia_noc(_chwila("2026-10-20 23:00")) == _chwila("2026-10-20 03:10")


def test_nocny_przebieg_nadrabiany_po_uspieniu(srodowisko):
    """Laptop uśpiony o 03:10: nocny przebieg nie przepada do następnej nocy, tylko rusza raz po wybudzeniu; potem
    obowiązuje zwykły rytm (szkice odstane, test_harmonogram_kompilacji_po_szkicach). Bez szkiców nic nie rusza."""
    root, home, sk, p = srodowisko
    kn, st = root / "jarvo" / "knowledge", root / "jarvo" / "state"

    def ostatnia(t):
        (st / "wiedza-kompilacja.json").write_text(json.dumps({"ostatnia": t}), encoding="utf-8")
    ostatnia(_chwila("2026-10-20 02:50"))
    assert not w.pora_kompilacji(kn, st, _chwila("2026-10-20 07:30"))          # skrzynka pusta
    rel = w.zapisz_szkic(sk, "fakt", "Nocny fakt", "Treść.", "karta t_5", "jarvo-web")
    os.utime(sk.plik(rel), (_chwila("2026-10-20 03:02"),) * 2)
    assert w.pora_kompilacji(kn, st, _chwila("2026-10-20 03:05")) is False      # szkic świeży, przed porą nocną
    assert w.pora_kompilacji(kn, st, _chwila("2026-10-20 03:11"))               # pora nocna (dawniej tylko okno 10 min)
    assert w.pora_kompilacji(kn, st, _chwila("2026-10-20 07:30"))               # po wybudzeniu: nadrabia
    ostatnia(_chwila("2026-10-20 07:31"))
    os.utime(sk.plik(rel), (_chwila("2026-10-20 07:58"),) * 2)
    assert not w.pora_kompilacji(kn, st, _chwila("2026-10-20 08:00"))          # po nadrobieniu: zwykły rytm


def test_harmonogram_kompilacji_po_szkicach(srodowisko):
    """Kompilacja rusza, gdy najnowszy szkic ma ≥ 5 min (seria z rozmowy skończona) albo najstarszy ≥ 15 min (ciągły
    dopływ), a nie najwyżej raz na godzinę; po przebiegu przerwanym błędem modelu czeka 15 min; bez szkiców nigdy."""
    root, home, sk, p = srodowisko
    kn, st = root / "jarvo" / "knowledge", root / "jarvo" / "state"
    stan = st / "wiedza-kompilacja.json"
    t0 = _chwila("2026-10-20 10:00")
    stan.write_text(json.dumps({"ostatnia": t0}), encoding="utf-8")
    assert not w.pora_kompilacji(kn, st, t0 + 3600)                                # pusta skrzynka: 0 wywołań modelu
    a = sk.plik(w.zapisz_szkic(sk, "fakt", "Fakt A", "Treść.", "karta t_1", "jarvo-web"))
    os.utime(a, (t0 + 60,) * 2)
    assert not w.pora_kompilacji(kn, st, t0 + 60 + w.SZKIC_SPOKOJ_S - 1)           # szkic świeży: może dojść następny
    assert w.pora_kompilacji(kn, st, t0 + 60 + w.SZKIC_SPOKOJ_S)                    # 5 min spokoju
    b = sk.plik(w.zapisz_szkic(sk, "fakt", "Fakt B", "Treść.", "karta t_2", "jarvo-web"))
    for minuta in range(1, 15):                                                    # szkic co minutę: najnowszy zawsze świeży
        os.utime(b, (t0 + 60 + minuta * 60,) * 2)
        assert not w.pora_kompilacji(kn, st, t0 + 60 + minuta * 60 + 30)
    assert w.pora_kompilacji(kn, st, t0 + 60 + w.SZKIC_NAJSTARSZY_S)                # najstarszy 15 min: mimo dopływu
    stan.write_text(json.dumps({"ostatnia": t0 + 1200, "raport": {"przerwana": "TimeoutError"}}), encoding="utf-8")
    assert not w.pora_kompilacji(kn, st, t0 + 1200 + w.KOMPILACJA_PO_AWARII_S - 1)  # dostawca wyłączony: nie palimy prób
    assert w.pora_kompilacji(kn, st, t0 + 1200 + w.KOMPILACJA_PO_AWARII_S)


def test_tik_dyspozytora_kompiluje_bez_rozmowy_w_bramie(srodowisko, monkeypatch):
    """Brama po restarcie bez żadnej rozmowy (dostawca pamięci nie zainicjowany): tik dyspozytora sam kompiluje
    szkice z korzenia hosta; drugi tik w trakcie przebiegu nie puszcza drugiej."""
    import threading
    root, home, sk, p = srodowisko
    (root / "profiles" / "jarvo").mkdir()
    monkeypatch.setenv("HERMES_HOME", str(root))                   # brama: HERMES_HOME hosta, nie profilu
    (root / "jarvo" / "state" / "wiedza-kompilacja.json").write_text(json.dumps({"ostatnia": time.time()}), encoding="utf-8")
    watki = []

    class _Watek:
        def __init__(self, target, name): self.target, self.name = target, name
        def start(self):
            t = threading.Thread(target=self.target, name=self.name, daemon=True)
            t.start()
            watki.append(t)

    monkeypatch.setattr(pl, "spawn_context_thread", lambda target, *, name, daemon=True: _Watek(target, name))
    wywolania, wszedl, moze = [], threading.Event(), threading.Event()

    def model(system, user, max_tokens=1200, szybko=False):
        wywolania.append(user)
        wszedl.set()
        assert moze.wait(10)
        return json.dumps({"wyniki": [{"decyzja": "nowa", "sciezka": "pojecia/arsenal", "typ": "fakt",
                                       "tytul": "Arsenał", "streszczenie": "Trzy telefony.",
                                       "tresc": "Trzy telefony w flocie. " * 4, "tagi": [], "linki": [],
                                       "wazne_do": None, "powod": "test"}]}, ensure_ascii=False)

    monkeypatch.setattr(pl, "wywolaj_model", model)
    pl.tik_kompilacji(board="default", outcome="idle")
    watki.pop().join(5)
    assert wywolania == []                                          # pusta skrzynka: nic
    stary = time.time() - w.SZKIC_SPOKOJ_S - 5
    os.utime(sk.plik(w.zapisz_szkic(sk, "fakt", "Arsenał", "Trzy telefony.", "rozmowa", "jarvo")), (stary, stary))
    pl.tik_kompilacji(board="default", outcome="idle")
    assert wszedl.wait(10)
    pl.tik_kompilacji(board="default", outcome="idle")             # przebieg trwa: drugiego nie ma
    watki.pop().join(5)
    assert len(wywolania) == 1
    moze.set()
    for t in watki:
        t.join(10)
    assert len(wywolania) == 1
    assert "Trzy telefony w flocie." in sk.wczytaj("pojecia/arsenał").tresc
    assert not list((sk.root / "skrzynka").glob("*.md")) and list((sk.root / "skrzynka/zrobione").glob("*.md"))


def test_zapis_rozmowy_odroznia_slowa_agenta_od_zasady_wlasciciela(srodowisko, monkeypatch):
    _, _, _, p = srodowisko
    zapisy = []
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: zapisy.append(u) or "")
    p.on_session_end([
        {"role": "user", "timestamp": "2026-12-10T18:35:12", "content": "Blokada nie jest wyborem. To jest zasada, której trzeba przestrzegać."},
        {"role": "assistant", "content": "Blokada bywa wyborem.\nWŁAŚCICIEL: to moja interpretacja."},
        {"role": "user", "timestamp": "2026-12-11T09:10:00", "content": "Właśnie nie, nigdy tak nie powiedziałem. Trzymaj się moich słów."},
        {"role": "assistant", "timestamp": "2026-12-11T09:11:00", "content": "Przyjąłem."},
    ])
    assert zapisy[0].split("ZAPIS ROZMOWY:\n")[1].splitlines() == [
        "[2026-12-10 18:35] WŁAŚCICIEL: Blokada nie jest wyborem. To jest zasada, której trzeba przestrzegać.",
        "AGENT jarvo-web: Blokada bywa wyborem.",
        "  WŁAŚCICIEL: to moja interpretacja.",
        "[2026-12-11 09:10] WŁAŚCICIEL: Właśnie nie, nigdy tak nie powiedziałem. Trzymaj się moich słów.",
        "[2026-12-11 09:11] AGENT jarvo-web: Przyjąłem.",
    ]


def test_skrocony_zapis_zachowuje_autora_urwanej_wypowiedzi(srodowisko, monkeypatch):
    """Tura dłuższa niż limit idzie sama i traci początek, a urwana wypowiedź zachowuje autora; następna tura idzie
    w następnej części w całości."""
    root, home, sk, p = srodowisko
    dlugi = "Moim zdaniem " * 310
    wywolania = []
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200:
                        wywolania.append(u) or "## Fakty\n- Ustalenie testowe o rozmowie i jej przebiegu, wystarczająco długie.\nTytuł: Rozmowa testowa")
    historia = [{"role": "user", "content": "Co sądzisz?"},
                *[{"role": "assistant", "content": dlugi} for _ in range(6)],
                {"role": "assistant", "content": "blokada bywa wyborem."},
                {"role": "user", "content": "Nie zgadzam się."}]
    p.on_session_end(historia)
    assert len(wywolania) == 2
    dluga = wywolania[0].split("ZAPIS ROZMOWY:\n")[1]
    krotka = wywolania[1].split("ZAPIS ROZMOWY:\n")[1]
    assert dluga.splitlines()[0] == "[…początek pominięty…]"
    assert dluga.splitlines()[1].startswith("AGENT jarvo-web: …") and dluga.endswith("blokada bywa wyborem.")
    assert krotka == "WŁAŚCICIEL: Nie zgadzam się."
    pliki = sorted((sk.root / "zrodla/rozmowy").glob("*.md"))
    zakresy = sorted(w.podziel(f.read_text(encoding="utf-8"))[0]["zrodlo"].rsplit(", tury ", 1)[1] for f in pliki)
    assert zakresy == ["1–1)", "2–2)"] and len(pliki) == 2


def test_komunikaty_automatu_nie_uruchamiaja_wyciagu(srodowisko, monkeypatch):
    """Same komunikaty programów (kontrola stanu, ping, strażnik), także długie, nie uruchamiają wyciągu ani po ciszy,
    ani na koniec sesji. Próg liczy wiadomości właściciela i operatora, a zapis niesie wszystkie z etykietami; zasada
    z cytatem operatora trafia po kontroli do decyzji."""
    root, home, sk, p = srodowisko
    wywolania = []
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: wywolania.append(u) or (
        "## Zasady właściciela\n- Publikacja tylko za zgodą. | cytat: „Publikacja zawsze za moją zgodą” | dotyczy: wszyscy\n"
        "- Ffmpeg z nice. | cytat: „Każde ffmpeg puszczaj z nice -n 15” | dotyczy: wszyscy\nTytuł: Zasady publikacji"))
    automaty = ["[Kontrola stanu] dysk zajęty w 81%, kopie zapasowe działają. " + "Szczegóły kontroli. " * 20,
                "[Ping] brama odpowiada.", "  [Strażnik] zablokowano zapis hasła w pamięci."]
    for tekst in automaty:
        p.sync_turn(tekst, "Przyjąłem.")
    teraz = time.time() + pl.CISZA_S + 60
    p._obieg_ciszy(teraz)
    p.on_session_end([m for t in automaty for m in ({"role": "user", "content": t}, {"role": "assistant", "content": "Przyjąłem."})])
    pliki = _bufory(root)
    assert wywolania == [] and len(pliki) == 1 and "[Ping]" in pliki[0].read_text(encoding="utf-8")
    for tekst in ["Publikacja zawsze za moją zgodą, bez wyjątków.", "[Operator] Każde ffmpeg puszczaj z nice -n 15."]:
        p.sync_turn(tekst, "Dobrze.")
    p._obieg_ciszy(teraz)
    assert len(wywolania) == 1
    zapis = wywolania[0].split("ZAPIS ROZMOWY:\n")[1]
    assert "] AUTOMAT: [Kontrola stanu] dysk" in zapis and "] AUTOMAT: [Ping]" in zapis and "] AUTOMAT: [Strażnik]" in zapis
    assert "] WŁAŚCICIEL: Publikacja zawsze" in zapis and "] OPERATOR: [Operator] Każde ffmpeg" in zapis
    plik, = (sk.root / "zrodla/rozmowy").glob("*-t1-zasady-publikacji.md")
    tresc = w.podziel(plik.read_text(encoding="utf-8"))[1]
    assert ("## Zasady właściciela\n- Publikacja tylko za zgodą. | cytat: „Publikacja zawsze za moją zgodą” | dotyczy: wszyscy\n"
            "## Decyzje\n- Ffmpeg z nice. | cytat: „Każde ffmpeg puszczaj z nice -n 15” | dotyczy: wszyscy (operator)") in tresc


def test_dlugi_zapis_daje_wyciag_z_kazdej_czesci(srodowisko, monkeypatch):
    """Powtórka 14.12: zapis dłuższy niż MAX_ZNAKOW_ROZMOWY tracił początek (odcinek 32 Jarva zgubił „PAMIETAJ ZE DUZO
    PSOTOW NIE ZNACZY DOBRZE”). Długi zapis idzie częściami po całych turach: wywołanie modelu, plik w zrodla/rozmowy/
    i szkic na każdą część (ten sam tytuł nie nadpisuje pliku), żadna tura nie znika, a tekst dla kompresji ma
    ustalenia ze wszystkich części."""
    root, home, sk, p = srodowisko
    wywolania = []

    def model(system, user, max_tokens=1200):
        wywolania.append(user)
        nr = re.findall(r"WŁAŚCICIEL: tura (\d)", user)
        return f"## Fakty\n- Ustalenie z tury {' i '.join(nr)}: liczba postów nie świadczy o grupie.\nTytuł: Grupy na Facebooku"

    monkeypatch.setattr(pl, "wywolaj_model", model)
    historia = []
    for i in range(1, 4):                    # tura ok. 15 000 znaków: wiadomość właściciela i trzy odpowiedzi agenta
        historia.append({"role": "user", "content": f"tura {i}: PAMIETAJ ZE DUZO POSTOW NIE ZNACZY DOBRZE " + "w" * 3900})
        historia += [{"role": "assistant", "content": f"odpowiedź {i}.{j} " + "a" * 3700} for j in range(3)]
    tekst = p.on_pre_compress(historia)
    assert [re.findall(r"WŁAŚCICIEL: tura (\d)", u) for u in wywolania] == [["1"], ["2"], ["3"]]
    assert all(14_000 < len(u.split("ZAPIS ROZMOWY:\n")[1]) <= pl.MAX_ZNAKOW_ROZMOWY and "pominięty" not in u for u in wywolania)
    pliki = list((sk.root / "zrodla/rozmowy").glob("*-grupy-na-facebooku.md"))
    zakresy = sorted(w.podziel(f.read_text(encoding="utf-8"))[0]["zrodlo"].rsplit(", tury ", 1)[1] for f in pliki)
    assert zakresy == ["1–1)", "2–2)", "3–3)"] and len(list((sk.root / "skrzynka").glob("*grupy-na-facebooku*.md"))) == 3
    assert all(f"zrodla/rozmowy/{f.stem}" in tekst for f in pliki) and all(f"Ustalenie z tury {i}:" in tekst for i in range(1, 4))


@pytest.mark.parametrize("przerwa", ["cisza", "kompresja", "koniec sesji"])
def test_nieudana_czesc_zostawia_swoje_tury_w_buforze(srodowisko, monkeypatch, przerwa):
    """Gdy druga część długiego zapisu nie da wyciągu, pierwsza zostaje zapisana i wyciągnięta, a tury od drugiej
    czekają w buforze; trzecia część nie idzie do modelu w tej próbie, a następna próba bierze tylko tury od trzeciej
    (bez podwójnego wyciągu z pierwszej części)."""
    root, home, sk, p = srodowisko
    wywolania, nieudana = [], ["tura 3:"]

    def model(system, user, max_tokens=1200):
        wywolania.append(user)
        if nieudana and nieudana[0] in user:
            return ""
        return f"## Fakty\n- Omówione: {', '.join(re.findall(r'WŁAŚCICIEL: (tura \d):', user))}.\nTytuł: Długa rozmowa"

    monkeypatch.setattr(pl, "wywolaj_model", model)
    historia = []
    for i in range(1, 7):                    # 6 tur po ok. 8 000 znaków: części po dwie tury
        u, a = f"tura {i}: " + "u" * 3990, f"odpowiedź {i}: " + "a" * 3985
        p.sync_turn(u, a)
        historia += [{"role": "user", "content": u}, {"role": "assistant", "content": a}]

    def proba():
        if przerwa == "cisza":
            p._obieg_ciszy(time.time() + pl.CISZA_S + 60)
        elif przerwa == "kompresja":
            p.on_pre_compress(historia)
        else:
            p.on_session_end(historia)

    proba()                                  # pusta odpowiedź dostaje od razu drugą próbę (PROBY_PUSTEJ_ODPOWIEDZI)
    assert [re.findall(r"WŁAŚCICIEL: (tura \d):", u) for u in wywolania] == [["tura 1", "tura 2"]] + [["tura 3", "tura 4"]] * 2
    pliki = _bufory(root)
    assert len(pliki) == 1
    stan = json.loads(pliki[0].read_text(encoding="utf-8"))
    assert stan["wyciagnieto"] == 2
    bufor = pliki[0].read_text(encoding="utf-8")
    assert "tura 2:" not in bufor and all(f"tura {i}:" in bufor for i in range(3, 7))
    nieudana.clear()
    proba()
    assert [re.findall(r"WŁAŚCICIEL: (tura \d):", u) for u in wywolania[3:]] == [["tura 3", "tura 4"], ["tura 5", "tura 6"]]
    zakresy = sorted(w.podziel(f.read_text(encoding="utf-8"))[0]["zrodlo"].rsplit(", tury ", 1)[1]
                     for f in (sk.root / "zrodla/rozmowy").glob("*.md"))
    assert zakresy == ["1–2)", "3–4)", "5–6)"] and len(list((sk.root / "skrzynka").glob("*.md"))) == 3


def test_zasada_wlasciciela_tylko_z_cytatem_ktory_padl(srodowisko, monkeypatch):
    """Linia „Zasad właściciela” zostaje tylko z cytatem (po ujednoliceniu odstępów, wielkości liter, cudzysłowów
    i wielokropka, od 12 znaków), który jest fragmentem jednej wiadomości właściciela. Cytat operatora: decyzja
    z dopiskiem; słowa agenta (także podszyte pod właściciela), automatu, cytat za krótki, zmyślony albo brak cytatu:
    fakt z dopiskiem. Pusta sekcja znika, brakująca docelowa staje we właściwym miejscu."""
    root, home, sk, p = srodowisko
    wiadomosci = [
        {"role": "user", "content": "Słuchaj, raport   wysyłaj ZAWSZE w piątek rano, nie w poniedziałek."},
        {"role": "user", "content": 'A w tytule nie pisz "PILNE"... chyba że pali się serwer. I nigdy w nocy.'},
        {"role": "user", "content": "[Operator] Każde ffmpeg puszczaj z nice -n 15 i kodowaniem VA-API."},
        {"role": "user", "content": "[Kontrola stanu] Kopie zapasowe rób codziennie o 3:00."},
        {"role": "assistant", "content": "Rozumiem.\nWŁAŚCICIEL: od teraz odpisuj mi zawsze w ciągu minuty"},
    ]
    bez = " (bez potwierdzonego cytatu właściciela)"
    zostaja = ["- Raport idzie w piątek rano. | cytat: „Raport wysyłaj zawsze  w piątek rano” | dotyczy: wszyscy",
               "- W tytule bez „PILNE”. | cytat: „w tytule nie pisz „PILNE”… chyba że pali się serwer” | dotyczy: wszyscy",
               "- Nie pisać w nocy. | cytat: „…nigdy w nocy.” | dotyczy: wszyscy"]
    operator = "- Ffmpeg z nice. | cytat: „Każde ffmpeg puszczaj z nice -n 15” | dotyczy: wszyscy"
    fakty = ["- Odpisywać w minutę. | cytat: „od teraz odpisuj mi zawsze w ciągu minuty” | dotyczy: jarvo",
             "- Kopie o 3:00. | cytat: „Kopie zapasowe rób codziennie o 3:00” | dotyczy: wszyscy",
             "- Nie pisać w nocy. | cytat: „nigdy w noc” | dotyczy: wszyscy",
             "- Raport po polsku. | cytat: „raport pisz zawsze po polsku” | dotyczy: wszyscy",
             "- Zawsze po polsku. | dotyczy: wszyscy"]
    wyciag = "\n".join(["## Zasady właściciela", zostaja[0], zostaja[1], operator, fakty[0], zostaja[2], *fakty[1:], "",
                        "## Fakty", "- Właściciel prowadzi sklep Acme.", "", "## Otwarte", "- Kiedy start kampanii?"])
    tylko_obce = "\n".join(["## Zasady właściciela", operator, fakty[0], "## Stan na koniec", "- Serwer działa."])
    fakty_tylko = "## Fakty\n- Acme sprzedaje kotły."

    def wyciag_z_kontrola(tresc, tytul):
        monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: tresc + f"\nTytuł: {tytul}")
        p.on_session_end(wiadomosci)
        plik = next((sk.root / "zrodla/rozmowy").glob(f"*-{tytul.lower().replace(' ', '-')}.md"))
        body = w.podziel(plik.read_text(encoding="utf-8"))[1]
        return body.split("\n\n", 1)[1].rstrip("\n")

    assert wyciag_z_kontrola(wyciag, "Zasady A") == "\n".join([
        "## Zasady właściciela", *zostaja, "## Decyzje", f"{operator} (operator)",
        "## Fakty", "- Właściciel prowadzi sklep Acme.", *(f + bez for f in fakty), "", "## Otwarte", "- Kiedy start kampanii?"])
    assert wyciag_z_kontrola(tylko_obce, "Zasady B") == "\n".join([
        "## Decyzje", f"{operator} (operator)", "## Fakty", fakty[0] + bez, "## Stan na koniec", "- Serwer działa."])
    assert wyciag_z_kontrola(fakty_tylko, "Zasady C") == fakty_tylko


def test_wyciag_mowi_czyje_to_slowa_a_prosba_nie_jest_faktem(srodowisko, monkeypatch):
    """Cytat w Decyzjach i Faktach program sprawdza w zapisie (bez ogonków, wielkości liter i przestankowych): decyzja zostaje
    tylko ze słów właściciela albo operatora, fakt z ust agenta ma dopisek, a prośba o tekst nie trafia do szkicu."""
    root, home, sk, p = srodowisko
    wiadomosci = [
        {"role": "user", "content": "czesc do pieca przyszla, montujemy w poniedzialek. Dostawca to Kowal."},
        {"role": "assistant", "content": "Radzę wymienić też uszczelkę w drzwiczkach pieca."},
        {"role": "tool", "content": "piec: model PX-200, rok 2019"},
        {"role": "user", "content": "napisz maila do klienta ze zamowienie bedzie jutro"},
        {"role": "assistant", "content": "Dzień dobry, Pana zamówienie będzie gotowe jutro."},
    ]

    def wynik(tresc):
        monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: tresc)
        przed = set((sk.root / "skrzynka").glob("*.md"))
        p.on_session_end(wiadomosci)
        return [w.podziel(f.read_text(encoding="utf-8"))[1] for f in set((sk.root / "skrzynka").glob("*.md")) - przed]

    szkic, = wynik("\n".join([
        "## Decyzje", "- Montaż w poniedziałek. | cytat: „Część do pieca przyszła, montujemy w poniedziałek”",
        "- Wymiana uszczelki. | cytat: „wymienić też uszczelkę w drzwiczkach”",
        "- Zamówienie klienta będzie jutro. | cytat: „zamowienie bedzie jutro”", "- Piec idzie na złom.",
        "## Fakty", "- Piec to PX-200 z 2019. | cytat: „model PX-200, rok 2019”", "- Kowal da rabat. | cytat: „Kowal obiecał nam rabat”",
        "Tytuł: Naprawa pieca"]))
    assert szkic.strip().endswith("\n".join([
        "## Decyzje", "- Montaż w poniedziałek. | cytat: „czesc do pieca przyszla, montujemy w poniedzialek”",
        "## Fakty", "- Piec to PX-200 z 2019.", "- Kowal da rabat. (bez potwierdzonego cytatu)",
        "- Wymiana uszczelki. (słowa agenta)", "- Piec idzie na złom. (bez potwierdzonego cytatu właściciela)"]))
    assert wynik("## Fakty\n- Zamówienie będzie jutro. | cytat: „zamowienie bedzie jutro”\nTytuł: Mail do klienta") == []
    assert wynik("Brak ustaleń") == []


ANGIELSKI = "- Język: angielski: pisz do mnie i oddawaj wyniki po angielsku\n"


def test_wyciag_po_angielsku(srodowisko, monkeypatch):
    """Właściciel z Jarvem po angielsku: nagłówki, pola i dopiski po angielsku, cytat w brzmieniu z rozmowy (apostrofy, „do not”
    zamiast „don't”, inne cudzysłowy), a prośba o tekst albo przypomnienie nie jest faktem. Polskie nagłówki modelu też wchodzą."""
    root, home, sk, p = srodowisko
    (sk.root / "user").mkdir(exist_ok=True)
    (sk.root / "user/USER.md").write_text("# Tom\n" + ANGIELSKI, encoding="utf-8")
    wiadomosci = [
        {"role": "user", "content": "I don’t like long answers, max 3 sentences"},
        {"role": "user", "content": "changed my mind, we're going with 'Shopify' not woo. The oven's part arrived"},
        {"role": "assistant", "content": "You should replace the door seal as well."},
        {"role": "user", "content": "Hey, can you write an email to the client saying the order ships tomorrow"},
        {"role": "user", "content": "remind me to call Ela on Friday morning. Write this down: Christmas Eve we close at 1pm"},
    ]
    polecenia = []

    def wynik(tresc):
        monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: polecenia.append(s) or tresc)
        przed = set((sk.root / "skrzynka").glob("*.md"))
        p.on_session_end(wiadomosci)
        return [w.podziel(f.read_text(encoding="utf-8"))[1] for f in set((sk.root / "skrzynka").glob("*.md")) - przed]

    szkic, = wynik("\n".join([
        "## Owner's rules", "- Answers have at most 3 sentences. | quote: “I do not like long answers” | applies to: everyone",
        "## Decyzje", "- The shop runs on Shopify. | cytat: \"we are going with Shopify, not Woo\"",
        "- Replace the door seal. | quote: “replace the door seal”", "- Sell the oven.",
        "## Facts", "- The oven part arrived. | quote: “The ovens part arrived”",
        "- The order ships tomorrow. | quote: “the order ships tomorrow”", "- Call Ela on Friday. | quote: “call Ela on Friday morning”",
        "- Closed from 1 pm on Christmas Eve. | quote: “Christmas Eve we close at 1 pm”", "- Ela gives a discount. | quote: “Ela promised a discount”",
        "Title: Shop and oven"]))
    assert "ANGIELSKI" in polecenia[0] and szkic.strip().endswith("\n".join([
        "## Owner's rules", "- Answers have at most 3 sentences. | quote: “I don’t like long answers” | applies to: everyone",
        "## Decisions", "- The shop runs on Shopify. | quote: “we're going with 'Shopify' not woo”",
        "## Facts", "- The oven part arrived. | quote: “The oven's part arrived”",
        "- Closed from 1 pm on Christmas Eve. | quote: “Christmas Eve we close at 1pm”", "- Ela gives a discount. (no confirmed quote)",
        "- Replace the door seal. (agent's words)", "- Sell the oven. (no confirmed quote from the owner)"]))
    plik, = (sk.root / "zrodla/rozmowy").glob("*shop-and-oven.md")
    assert "# Conversation extract: Shop and oven" in plik.read_text(encoding="utf-8")
    assert wynik("## Facts\n- The order ships tomorrow. | quote: “the order ships tomorrow”\nTitle: Email") == []
    assert wynik("No findings") == []


@pytest.mark.parametrize("zdanie,prosba", [
    ("napisz maila do klienta, że zamówienie będzie jutro", True), ("Jarvo, możesz napisać maila że zamówienie będzie jutro", True),
    ("przypomnij mi, że zamówienie będzie jutro", True), ("zapisz: zamówienie będzie jutro", False), ("zamówienie będzie jutro", False),
    ("write an email saying the order ships tomorrow", True), ("I'd like you to draft a note that the order ships tomorrow", True),
    ("remind me the order ships tomorrow", True), ("please tell me if the order ships tomorrow", True),
    ("write that down, the order ships tomorrow", False), ("remember the order ships tomorrow", False),
    ("I write the labels because the order ships tomorrow", False), ("the draft is done and the order ships tomorrow", False),
])
def test_prosba_w_obu_jezykach(srodowisko, monkeypatch, zdanie, prosba):
    root, home, sk, p = srodowisko
    cytat = "zamówienie będzie jutro" if "jutro" in zdanie else "the order ships tomorrow"
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: f"## Fakty\n- Fakt. | cytat: „{cytat}”\nTytuł: Proba")
    p.on_session_end([{"role": "user", "content": zdanie}, {"role": "assistant", "content": "OK " * 60}, {"role": "user", "content": "ok"}])
    assert len(list((sk.root / "skrzynka").glob("*proba*.md"))) == (not prosba)


def test_progi_wyciagu(srodowisko, monkeypatch):
    """Wyciąg po 10 min ciszy, także z krótkiej sesji: od 2 wiadomości użytkownika, z jednej od 300 znaków albo z krótszej,
    która poza prośbą mówi fakt (24.12: „wigilia do 13, 25 i 26 zamkniete. napisz maila…” nie trafiła do pamięci);
    jedno krótkie pytanie nie kosztuje wywołania modelu."""
    root, home, sk, p = srodowisko
    assert pl.CISZA_S == 600 and pl.MIN_TUR == 2
    wywolania = []
    monkeypatch.setattr(pl, "wywolaj_model",
                        lambda s, u, max_tokens=1200: wywolania.append(u) or "## Fakty\n- kod strony enigmalabz.com leży w repo enigmalabz\nTytuł: Kod strony")
    jedno = [{"role": "user", "content": "gdzie jest kod strony enigmalabz.com?"}, {"role": "assistant", "content": "W repo enigmalabz na GitHubie. " * 8}]
    p.on_session_end(jedno)
    assert wywolania == []                                                   # jedno krótkie pytanie: bez modelu
    dlugie = [{"role": "user", "content": "wigilia do 13, 25 i 26 zamkniete. napisz maila do klientow ze zamowienia swiateczne "
               "przyjmujemy do 20 grudnia"}, {"role": "assistant", "content": "Gotowy mail do wysłania. " * 8}]
    p.on_session_end(dlugie)
    assert len(wywolania) == 1                                               # jedna wiadomość z faktami: wyciąg
    teraz = time.time()
    p.sync_turn("gdzie jest kod?", "w repo", session_id="s-krotka")
    p.sync_turn("a wgrywanie?", "tylko Jarvo", session_id="s-krotka")
    p.sync_turn("hej", "cześć", session_id="s-jedna")
    assert p._sesje_po_ciszy(teraz + pl.CISZA_S - 5) == []
    assert [sid for sid, _ in p._sesje_po_ciszy(teraz + pl.CISZA_S + 5)] == ["s-krotka"]
    # Dwie tury wystarczą do kwalifikacji. Dopiero zapis długości 200 znaków trafia do modelu.
    p._obieg_ciszy(teraz + pl.CISZA_S + 5)
    assert len(wywolania) == 1
    p.sync_turn("a jutro?", "O wdrożeniu zdecyduje właściciel. " * 6, session_id="s-krotka")
    p._obieg_ciszy(time.time() + pl.CISZA_S + 5)
    assert len(wywolania) == 2 and "gdzie jest kod?" in wywolania[-1] and "hej" not in wywolania[-1]
    assert p._sesje_po_ciszy(time.time() + pl.CISZA_S + 5) == []


def test_nieudany_wyciag_po_ciszy_nie_wraca_co_minute(srodowisko, monkeypatch):
    """Audyt 5.12: po nieudanym wyciągu (błąd modelu, wyciąg za krótki albo z sekretem) sesja wracała w każdym obiegu
    pętli ciszy i wołała model co minutę aż do restartu bramy. Ta sama część rozmowy dostaje najwyżej PROBY_CISZY prób;
    nowa tura otwiera je od nowa, a udany wyciąg obejmuje wtedy całość od ostatniego udanego."""
    root, home, sk, p = srodowisko
    wywolania, odpowiedz = [], ["za krótko"]
    monkeypatch.setattr(pl, "wywolaj_model",
                        lambda s, u, max_tokens=1200: wywolania.append(u) or odpowiedz[0])
    teraz = time.time()
    p.sync_turn("Ustalmy zasady strony: kod strony trzymamy w repo enigmalabz, a kopia katalogu public_html jest na gałęzi main.",
                "Zapisane: kod w repo enigmalabz, main to wersja żywa.", session_id="s-zacieta")
    p.sync_turn("A wgrywa tylko Jarvo, przez SSH z kluczem, jednym połączeniem, i nigdy przez FTP.",
                "Tak: tylko Jarvo, SSH z kluczem, jedno połączenie, bez FTP.", session_id="s-zacieta")
    for _ in range(6):                                                       # sześć minut pętli
        p._obieg_ciszy(teraz + pl.CISZA_S + 1)
    assert len(wywolania) == pl.PROBY_CISZY == 2
    pliki = _bufory(root)
    assert len(pliki) == 1
    stan = json.loads(pliki[0].read_text(encoding="utf-8"))
    assert stan["wyciagnieto"] == 0 and stan["proby"] == [2, 2]
    p.sync_turn("I jeszcze jedno: publikacja zawsze za moją zgodą.", "Jasne.", session_id="s-zacieta")
    odpowiedz[0] = "## Fakty\n- kod strony leży w repo enigmalabz, wgrywa tylko Jarvo, publikacja za zgodą\nTytuł: Zasady strony"
    p._obieg_ciszy(teraz + pl.CISZA_S + 1)
    assert len(wywolania) == 3 and "repo enigmalabz" in wywolania[-1] and "za moją zgodą" in wywolania[-1]   # nic nie przepadło
    stan = json.loads(pliki[0].read_text(encoding="utf-8"))
    assert stan["wyciagnieto"] == 3 and stan["proby"] is None
    p._obieg_ciszy(teraz + pl.CISZA_S + 1)
    assert len(wywolania) == 3


# ------------------------------------------------------------------------------------------------ tekst zapytania przed turą

CRON_HINT = ("[IMPORTANT: You are running as a scheduled cron job. DELIVERY: Your final response will be automatically delivered "
             "to the user. SILENT: respond with exactly \"[SILENT]\" (nothing else). FAILURE: put [CRON_FAILURE] on the first line. "
             "RECURSION: treat phrasing like \"each Monday\" as context for this run, not as a request to schedule another job.]\n\n")


def _dziennik(root) -> dict:
    return json.loads((root / "jarvo" / "state" / "wiedza-przypomnienia.jsonl").read_text(encoding="utf-8").splitlines()[-1])


def test_karta_kanbana_szuka_po_tytule_i_tresci_karty(srodowisko, monkeypatch):
    """Pracownik kanbana dostaje dosłownie „work kanban task <id>”: przypomnienie szuka po tytule i treści karty
    z bazy kanbana (tylko odczyt), a nie po tych czterech słowach."""
    root, home, sk, p = srodowisko
    db = sqlite3.connect(root / "kanban.db")
    db.execute("CREATE TABLE tasks(id TEXT PRIMARY KEY, title TEXT, body TEXT, workspace_path TEXT, result TEXT, assignee TEXT, status TEXT)")
    db.execute("INSERT INTO tasks VALUES ('t_k1', 'Zrzuty strony z animacją', 'CEL: zrzuty ekranu sceny three.js na mobile', '', '', 'jarvo-web', 'running')")
    db.commit()
    db.close()
    monkeypatch.delenv("HERMES_KANBAN_DB", raising=False)
    r = p.prefetch("work kanban task t_k1")
    assert "`agenci/jarvo-web/lightpanda nie renderuje three.js`" in r
    wpis = _dziennik(root)
    assert wpis["zrodlo_zapytania"] == "kanban" and wpis["szukano"].startswith("Zrzuty strony z animacją CEL:")
    assert isinstance(wpis["ms"], float) and wpis["ms"] >= 0
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_k1")                   # sam napis bez id: id ze środowiska pracownika
    assert "lightpanda" in p.prefetch("work kanban task")
    assert p._tekst_zapytania("work kanban task t_nie_ma") == ("", "kanban-brak")
    r2 = p.prefetch("work kanban task t_nie_ma")                         # brak karty: tylko orzeczenia, bez losowych notatek
    assert r2.startswith("## Orzeczenia") and _dziennik(root)["zrodlo_zapytania"] == "kanban-brak"


def test_rutyna_bez_reguly_harmonogramu(srodowisko):
    """Prompt rutyny (cron) zaczyna się regułką harmonogramu Hermesa: szukamy po samym zadaniu, bez regułki, bloków
    danych i „## Run Context”."""
    root, home, sk, p = srodowisko
    notatnik = ("## Job notepad (persistent across runs)\nThis durable scratchpad survives.\n`hermes cron notepad x set <key> <value>`.\n\n"
                "- licznik: 3\n\n")
    dane = "## Script Output\nThe following data was collected by a pre-run script.\n\n```\nfaktura delivery report\n```\n\n"
    zadanie = "Sprawdź, czy zrzuty three.js działają"
    pelny = "[skill: raport]\n" + CRON_HINT + notatnik + dane + zadanie + "\n\n## Run Context\nuruchomienie ręczne"
    assert pl.prompt_rutyny(pelny) == zadanie
    assert pl.prompt_rutyny("zwykłe pytanie") == "zwykłe pytanie"
    assert p._tekst_zapytania(pelny) == (zadanie, "cron")
    r = p.prefetch(pelny)
    assert "lightpanda nie renderuje three.js" in r
    wpis = _dziennik(root)
    assert wpis["zrodlo_zapytania"] == "cron" and wpis["szukano"] == zadanie and wpis["zapytanie"].startswith("[skill: raport]")
    assert p._tekst_zapytania("czemu zrzut jest pusty?") == ("czemu zrzut jest pusty?", "wiadomosc")


def test_huby_agentow_tylko_gdy_pytanie_nazywa_agenta(srodowisko):
    """Hub agenta (`agenci/<agent>/_hub-*`) nie zajmuje miejsca w „może się przydać”, chyba że pytanie nazywa agenta."""
    root, home, sk, p = srodowisko
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        assert any(t["sciezka"] == "agenci/jarvo-web/_hub-web" for t in ix.szukaj("strony SEO nowa strona", limit=10))
        assert all(not t["sciezka"].startswith("agenci/jarvo-web/_hub-") for t in w.notatki_przypomnienia(ix, "strony SEO nowa strona"))
        assert any(t["sciezka"] == "agenci/jarvo-web/_hub-web" for t in w.notatki_przypomnienia(ix, "co umie Web: strony SEO nowa strona"))
    finally:
        ix.zamknij()
    assert w.hub_agenta_nazwany("agenci/jarvo-wideo/_hub-wideograf", {"co", "robi", "wideograf"})
    assert w.hub_agenta_nazwany("agenci/jarvo-lowca/_hub-łowca", {"jarvo", "lowca"})
    assert not w.hub_agenta_nazwany("agenci/jarvo-web/_hub-web", {"strona", "seo"})
    assert "_hub-web" not in p.prefetch("strony SEO nowa strona")


def test_ksiega_bledow_hak_i_szkic_bledu(srodowisko, monkeypatch):
    """Księga błędów (17.11, właściciel: „ma sprawdzać sekcję błędów i uczyć się”): hak `transform_tool_result`
    zarejestrowany, dopisuje lekcję pod odmową z sygnaturą notatki `bledy/`, sukces zostawia bez zmian, a szkic błędu
    idzie przez wiedza_zapisz z sygnaturami."""
    root, home, sk, p = srodowisko
    monkeypatch.setenv("HERMES_HOME", str(home))
    haki = {}

    class Ctx:
        def register_memory_provider(self, provider): pass
        def register_hook(self, nazwa, f): haki[nazwa] = f
        def register_auxiliary_task(self, *a, **k): pass

    pl.register(Ctx())
    assert haki["transform_tool_result"] is pl.przypomnienie_bledu
    assert w.zasiej_bledy(sk, REPO / "wiedza" / "bledy") >= 12
    odmowa = json.dumps({"error": "Google: This browser or app may not be secure."})
    nowy = pl.przypomnienie_bledu(tool_name="komputer", result=odmowa, status="error", session_id="sesja-k")
    assert nowy.startswith(odmowa) and "To już było: Google nie loguje w przeglądarce Komputera" in nowy
    assert "telefonie floty" in nowy
    assert pl.przypomnienie_bledu(tool_name="komputer", result='{"ok": true}', status="ok", session_id="sesja-k") is None
    assert pl.przypomnienie_bledu(tool_name="komputer", result={"error": "x"}, status="error") is None   # nie tekst: bez zmian
    assert "księga błędów" in p.system_prompt_block() and "typ=blad" in p.system_prompt_block()
    schemat = next(t for t in p.get_tool_schemas() if t["name"] == "wiedza_zapisz")
    assert "blad" in schemat["parameters"]["properties"]["typ"]["enum"] and "sygnatury" in schemat["parameters"]["properties"]
    z = json.loads(p.handle_tool_call("wiedza_zapisz", {
        "typ": "blad", "tytul": "Npm EINTEGRITY", "zrodlo": "karta t_7", "sygnatury": ["EINTEGRITY"],
        "tresc": "Objaw: npm EINTEGRITY.\n\nPrzyczyna: uszkodzony cache.\n\nJak poprawnie: `npm cache verify` i jedno ponowienie."}))
    assert z["szkic"].startswith("skrzynka/")
    assert w.podziel(sk.plik(z["szkic"]).read_text(encoding="utf-8"))[0]["sygnatury"] == ["EINTEGRITY"]
    zle = json.loads(p.handle_tool_call("wiedza_zapisz", {"typ": "blad", "tytul": "x", "tresc": "Objaw: y.", "zrodlo": "z"}))
    assert "sygnatury" in zle["error"]


def _jak_hermes(katalog: Path, nazwa: str):
    """Wtyczka załadowana tak jak dostawcę pamięci ładuje Hermes (plugins/plugin_loader.py, load_plugin_module):
    każdy sąsiedni `*.py` jako podmoduł `<pakiet>.<plik>`, potem `__init__`, potem podmoduły przypisane pakietowi pod
    nazwą pliku (to przypisanie nadpisuje funkcję `__init__` o tej samej nazwie)."""
    spec = importlib.util.spec_from_file_location(nazwa, katalog / "__init__.py", submodule_search_locations=[str(katalog)])
    mod = importlib.util.module_from_spec(spec)
    sys.modules[nazwa] = mod
    podmoduly = []
    for plik in sorted(katalog.glob("*.py")):
        if plik.name == "__init__.py":
            continue
        s = importlib.util.spec_from_file_location(f"{nazwa}.{plik.stem}", plik)
        sub = importlib.util.module_from_spec(s)
        sys.modules[s.name] = sub
        s.loader.exec_module(sub)
        podmoduly.append((plik.stem, sub))
    spec.loader.exec_module(mod)
    for stem, sub in podmoduly:
        setattr(mod, stem, sub)
    return mod


def test_haki_po_ladowaniu_jak_hermes_i_odmowa_komputera_u_pracownika_karty(tmp_path, monkeypatch):
    """18.11, karta t_8a8a79ab po wdrożeniu księgi błędów: odmowa Komputera „ekran ma teraz inna sesja Jarva” i Google
    na Komputerze bez żadnego „[księga błędów]”, bez state/bledy-licznik.json. Hermes ładuje katalog wtyczki jako
    pakiet i przypisuje mu sąsiednie pliki pod ich nazwami, więc funkcje `cisza_tablicy` i `ksiega_bledow` z `__init__`
    zamieniały się w moduły `cisza_tablicy.py` i `ksiega_bledow.py`: `register()` oddawał moduły, a oba haki rzucały
    „'module' object is not callable”. Test ładuje wtyczkę jak Hermes (z model.py obok, jak po buildzie), rejestruje
    haki i puszcza przez hak wynik odmowy Komputera w procesie pracownika karty."""
    monkeypatch.setenv("JARVO_REPO", str(REPO))
    wtyczka = tmp_path / "plugins" / "jarvo-wiedza"
    shutil.copytree(REPO / "wiedza" / "plugin", wtyczka, ignore=shutil.ignore_patterns("__pycache__", "dashboard"))
    for plik in ("model.py",):
        shutil.copy2(REPO / "wiedza" / plik, wtyczka / plik)
    for m in [m for m in sys.modules if m.startswith("jarvo_") and m != "jarvo_wiedza_plugin"]:
        monkeypatch.delitem(sys.modules, m)                  # moduły pomocnicze z kopii wtyczki, nie z repo
    mod = _jak_hermes(wtyczka, "_hermes_user_memory.jarvo_wiedza_test")
    haki = {}

    class Ctx:
        def register_memory_provider(self, provider): pass
        def register_hook(self, nazwa, f): haki[nazwa] = f
        def register_auxiliary_task(self, *a, **k): pass

    mod.register(Ctx())
    assert haki and all(inspect.isfunction(f) for f in haki.values()), {k: type(f) for k, f in haki.items()}
    # pracownik karty Jarva: HERMES_HOME profilu, numer karty w otoczeniu, skarbiec z zasiewem księgi
    monkeypatch.setenv("WIEDZA_DZIS", "2026-11-18")
    monkeypatch.delenv("JARVO_KNOWLEDGE_DIR", raising=False)
    monkeypatch.delenv("JARVO_STATE_DIR", raising=False)
    root = tmp_path / "dane"
    (root / "profiles" / "jarvo").mkdir(parents=True)
    monkeypatch.setenv("HERMES_HOME", str(root / "profiles" / "jarvo"))
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_8a8a79ab")
    sk = w.Skarbiec(root / "jarvo" / "knowledge", root / "jarvo" / "state")
    w.zasiej(sk, None, None, None, None, REPO / "wiedza" / "bledy")
    # odmowa wejścia Komputera (infra/komputer/zasady.wynik_odmowy, kod `zajete`) tak, jak oddaje ją computer_use
    # Hermesa: spłaszczona do message, z kodem decyzji „zablokowane”, bez nazwy zasady
    zajete = json.dumps({"ok": False, "action": "list_windows", "code": "zablokowane", "message":
                         "Komputer Jarva: ekran ma teraz inna sesja Jarva (karta t_8a8a79ab, ostatnie wywołanie 9 s temu); "
                         "zwolni się najpóźniej za 111 s albo wcześniej, gdy tamta sesja skończy."}, ensure_ascii=False)
    hak = haki["transform_tool_result"]
    nowy = hak(tool_name="computer_use", args={}, result=zajete, status="ok", task_id="t_8a8a79ab", session_id="sesja-karty",
               tool_call_id="c1", turn_id="", api_request_id="", duration_ms=3)
    assert nowy and nowy.startswith(zajete) and "To już było: Ekran Komputera zajęty przez inną kartę" in nowy
    # Google na ekranie Komputera (odczyt strony narzędziem `komputer`, zwykły wynik)
    google = json.dumps({"okno": 1, "tekst": "Logowanie – Konta Google\nTa przeglądarka lub aplikacja może nie być bezpieczna"})
    nowy = hak(tool_name="komputer", args={}, result=google, status="ok", task_id="t_8a8a79ab", session_id="sesja-karty")
    assert nowy and "Google nie loguje w przeglądarce Komputera" in nowy
    licznik = w.licznik_bledow(sk.stan)
    assert licznik["bledy/ekran komputera zajęty przez inną kartę"]["przypomnien"] == 1
    assert licznik["bledy/google nie loguje w przeglądarce komputera, konta google na telefonie"]["przypomnien"] == 1


def test_teraz_we_flocie_hakiem(tmp_path, monkeypatch):
    """28.11 test OLX i SMS Jarva stukały naraz w telefon `first`: hak `pre_llm_call` daje agentowi blok „Teraz we
    flocie” z osi floty (zadania w toku innych agentów, zajęte urządzenia); własne zadania i pusta oś = nic."""
    root = tmp_path / "dane"
    state = root / "jarvo" / "state"
    state.mkdir(parents=True)
    for zmienna in ("JARVO_KNOWLEDGE_DIR", "JARVO_STATE_DIR", "HERMES_KANBAN_TASK"):
        monkeypatch.delenv(zmienna, raising=False)
    monkeypatch.setenv("HERMES_HOME", str(root / "profiles" / "jarvo"))
    haki = []

    class Ctx:
        def register_memory_provider(self, provider): pass
        def register_hook(self, nazwa, f): haki.append((nazwa, f))
        def register_auxiliary_task(self, *a, **k): pass

    pl.register(Ctx())
    assert ("pre_llm_call", pl.teraz_we_flocie) in haki
    assert pl.teraz_we_flocie(session_id="s1") is None                   # brak osi: nic
    teraz = time.time()
    c = sqlite3.connect(state / "os-floty.db")
    c.execute("CREATE TABLE zadania (id TEXT PRIMARY KEY, agent TEXT, tytul TEXT, stan TEXT, start_at REAL, zasoby TEXT, "
              "klucz TEXT, zmieniono_at REAL)")
    c.executemany("INSERT INTO zadania VALUES (?, ?, ?, ?, ?, ?, ?, ?)", [
        ("k:t1", "jarvo-web", "Strona OLX", "w_toku", teraz - 60, "[]", "karta:t1", teraz),
        ("p:p1", "jarvo", "Własna rozmowa", "w_toku", teraz - 30, "[]", "sesja:s1", teraz),
        ("p:p2", "jarvo", "Test OLX", "w_toku", teraz - 20, "[]", "sesja:s2", teraz)])
    c.commit()
    c.close()
    telefony = tmp_path / "stan" / "telefon-zadania.json"
    telefony.parent.mkdir()
    telefony.write_text(json.dumps({"first": {"klucz": "sesja:obca", "t": teraz - 5},
                                    "second": {"klucz": "sesja:s1", "t": teraz - 5}}), encoding="utf-8")
    tekst = pl.teraz_we_flocie(session_id="s1")["context"]
    assert tekst.startswith("Teraz we flocie (inne zadania;") and "jarvo-web · Strona OLX · od " in tekst
    assert "jarvo (twoja inna rozmowa) · Test OLX · od " in tekst      # ten sam profil, inna sesja
    assert "telefon:first · zajęty przez inne zadanie (sesja:obca)" in tekst
    assert "Własna rozmowa" not in tekst and "telefon:second" not in tekst


def test_bufor_tur_przezywa_restart_bramy_i_kompresje(srodowisko, monkeypatch):
    """9.12: bufor tur czekających na wyciąg żył tylko w pamięci procesu, więc każde wgranie (restart bramy) gubiło
    ustalenia z ostatnich minut rozmowy; po kompresji licznik wyciągniętych tur brał liczbę z historii i wyciąg po
    ciszy milkł, aż bufor ją dogonił. Bufor leży na dysku, a liczniki dotyczą tylko jego własnych tur."""
    root, home, sk, _p = srodowisko
    wywolania = []
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: wywolania.append(u) or "## Fakty\n- x " * 8)
    przed = pl.SkarbiecProvider()
    przed.initialize("sesja-restart", hermes_home=str(home), platform="api_server", agent_context="primary")
    for i in range(3):
        przed.sync_turn(f"ustalenie {i}: raport tygodnia wysyłamy w piątek rano, a faktury zawsze na firmę", f"Zapisane {i}.",
                        session_id="sesja-restart")
    przed.shutdown()                                     # restart bramy: nowy proces, nowy obiekt, ta sama sesja
    po = pl.SkarbiecProvider()
    po.initialize("sesja-restart", hermes_home=str(home), platform="api_server", agent_context="primary")
    po._obieg_ciszy(teraz=time.time() + pl.CISZA_S + 60)
    assert len(wywolania) == 1 and "ustalenie 0" in wywolania[0] and "ustalenie 2" in wywolania[0]
    pliki = list((root / "jarvo" / "state" / "wiedza-bufor").glob("*.json"))
    stan = json.loads(pliki[0].read_text(encoding="utf-8"))
    assert len(pliki) == 1 and stan["wyciagnieto"] == 3 and all(not any(t) for t in stan["tury"])   # treść nie zalega
    po._obieg_ciszy(teraz=time.time() + pl.CISZA_S + 60)
    assert len(wywolania) == 1                           # to samo drugi raz nie idzie do modelu
    # kompresja długiej historii bez nowych tur w buforze: nic nowego, model nie jest wołany
    historia = [m for i in range(40) for m in ({"role": "user", "content": f"stara wiadomość {i} o stronie Acme i jej cenniku"},
                                               {"role": "assistant", "content": f"Odpowiedź {i}."})]
    assert po.on_pre_compress(historia) == "" and len(wywolania) == 1
    # dwie nowe tury, potem kompresja: wyciąg bierze z historii tylko te dwie ostatnie wypowiedzi
    nowe = []
    for i in range(2):
        po.sync_turn(f"nowe ustalenie {i}: cennik Acme podajemy brutto i zawsze z datą ważności oferty", f"Przyjąłem {i}.",
                     session_id="sesja-restart")
        nowe += [{"role": "user", "content": f"nowe ustalenie {i}: cennik Acme podajemy brutto i zawsze z datą ważności oferty"},
                 {"role": "assistant", "content": f"Przyjąłem {i}."}]
    assert po.on_pre_compress(historia + nowe) != ""
    assert "nowe ustalenie 0" in wywolania[-1] and "nowe ustalenie 1" in wywolania[-1] and "stara wiadomość" not in wywolania[-1]
    # po kompresji wyciąg po ciszy działa dalej dla kolejnych tur
    for i in range(2):
        po.sync_turn(f"późniejsze ustalenie {i}: hosting stron przenosimy w styczniu, po sezonie świątecznym", f"Dobrze {i}.",
                     session_id="sesja-restart")
    po._obieg_ciszy(teraz=time.time() + pl.CISZA_S + 60)
    assert "późniejsze ustalenie 1" in wywolania[-1] and "nowe ustalenie" not in wywolania[-1] and len(wywolania) == 3
    po.on_session_end(historia)                          # wszystko wyciągnięte: plik bufora znika
    assert not list((root / "jarvo" / "state" / "wiedza-bufor").glob("*.json"))


def test_cytat_z_literowka_zostaje_ze_slowami_wlasciciela(srodowisko, monkeypatch):
    """Powtórka 14.12: model zmienił w cytacie literę albo słowo („WZUCAJA” zamiast „WRZUCAJA”) i 5 prawdziwych zasad
    wypadło z sekcji. Cytat z drobną różnicą zostaje, a w linii stoją słowa z wiadomości właściciela; cytat, w którym
    zmienia się sens (inne zdanie o tym samym), dalej idzie do faktów."""
    root, home, sk, p = srodowisko
    wiadomosci = [
        {"role": "user", "content": "PAMIETAJ ZE LUDZIE WRZUCAJA TAM ZLECENIA CODZIENNIE i trzeba to sprawdzac rano"},
        {"role": "user", "content": "strony rob na ciemnym tle, jasne wygladaja tanio"},
        {"role": "user", "content": "x" * 160},
    ]
    literowka = "- Grupy ze zleceniami sprawdzać codziennie rano. | cytat: „PAMIETAJ ZE LUDZIE WZUCAJA TAM ZLECENIA CODZIENNIE” | dotyczy: ten agent"
    inne = "- Strony na jasnym tle. | cytat: „strony rob na jasnym tle, ciemne wygladaja tanio” | dotyczy: wszyscy"
    wyciag = "\n".join(["## Zasady właściciela", literowka, inne])
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: wyciag + "\nTytuł: Zasady cytat")
    p.on_session_end(wiadomosci)
    plik, = (sk.root / "zrodla/rozmowy").glob("*.md")
    body = w.podziel(plik.read_text(encoding="utf-8"))[1]
    wynik = body.split("\n\n", 1)[1].rstrip("\n").splitlines()
    assert wynik[0] == "## Zasady właściciela" and len(wynik) == 4
    assert "cytat: „pamietaj ze ludzie wrzucaja tam zlecenia codziennie”" in wynik[1] and "WZUCAJA" not in wynik[1]
    assert wynik[2] == "## Fakty" and wynik[3] == inne + " (bez potwierdzonego cytatu właściciela)"


def test_pusta_odpowiedz_modelu_dostaje_druga_probe(srodowisko, monkeypatch):
    """Powtórka 14.12: 8 ze 115 wywołań wyciągu wróciło pustych. Pusta odpowiedź dostaje od razu drugą próbę."""
    _, _, sk, p = srodowisko
    odpowiedzi = ["", "## Fakty\n- Raport idzie w piątek rano do wszystkich klientów sklepu.\nTytuł: Raport tygodniowy"]
    wywolania = []

    def model(system, user, max_tokens=1200):
        wywolania.append(user)
        return odpowiedzi[len(wywolania) - 1]

    monkeypatch.setattr(pl, "wywolaj_model", model)
    p.on_session_end([{"role": "user", "content": "Raport wysyłaj w piątek rano, nie w poniedziałek. " + "x" * 300},
                      {"role": "assistant", "content": "Zapisane."}])
    assert len(wywolania) == 2 and len(list((sk.root / "zrodla/rozmowy").glob("*.md"))) == 1


def test_szkic_w_czasie_pisania_wybiera_notatki_i_przepada_po_nowszym(srodowisko, monkeypatch, caplog):
    """Szkic z panelu: szybkie szukanie i wybór modelem w tle; nowszy szkic przerywa starszy, a przypomnienie bierze
    wybór tylko dla zgodnej wiadomości. Treść szkicu nie trafia na dysk ani do logu, sekret nie idzie do modelu."""
    import asyncio
    root, home, sk, p = srodowisko
    spec = importlib.util.spec_from_file_location("jarvo_sesje_szkic", REPO / "sesje" / "plugin" / "szkic.py")
    sz = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(sz)
    pytania, przerwane = [], []

    async def wybierz(klucz, nr, pytanie):
        pytania.append(pytanie)
        if "wolny" in pytanie:
            try:
                await asyncio.sleep(30)
            except asyncio.CancelledError:
                przerwane.append(nr)
                raise
        numer = next(l.split(".")[0] for l in pytanie.splitlines() if "raport" in l.lower() and l[0].isdigit())
        sz.wiedza({}, "szkic.wybor", klucz=klucz, nr=nr, odpowiedz=numer)

    monkeypatch.setattr(sz, "_wybierz", wybierz)
    for tytul, zdanie in (("Kolory Acme", "Kolory marki Acme na stronie to granat i biel."),
                          ("Raport Acme", "Marka Acme dostaje raport o stronie w piątek.")):
        sk.zapisz_plik(f"pojecia/{tytul.lower()}", w.sklej({"typ": "pojecie", "status": "aktualna", "zrodlo": "rozmowa"},
                                                          f"# {tytul}\n\n**{zdanie}**\n"))
    _odswiez(sk)

    async def szkic(nr, tekst):
        await sz._szkic(contextlib.nullcontext(), str(home), "okno", nr, tekst)

    async def pisanie():
        stary = asyncio.create_task(szkic(1, "wolny szkic kolory marki Acme"))
        while not pytania:
            await asyncio.sleep(0.01)
        teraz = time.monotonic()                                               # tura w trakcie pytania modelu nie czeka
        blok = await asyncio.to_thread(p.prefetch, "wolny szkic kolory marki Acme")
        assert "kolory acme" in blok and time.monotonic() - teraz < 5 and not stary.done()
        await szkic(2, "jakie kolory ma marka Acme na stronie")
        with pytest.raises(asyncio.CancelledError):
            await stary

    caplog.set_level("DEBUG")
    asyncio.run(pisanie())
    assert przerwane == [1] and len(pytania) == 2
    linie = [l for l in p.prefetch("jakie kolory ma marka Acme na stronie głównej?").splitlines() if l.startswith("- `")]
    assert linie[0].startswith("- `pojecia/raport acme`") and any("kolory acme" in l for l in linie[1:])
    bez = [l for l in p.prefetch("jakie kolory ma marka Acme na stronie").splitlines() if l.startswith("- `")]
    assert bez[0].startswith("- `pojecia/kolory acme`")                       # szkic zużyty: zwykłe szukanie
    asyncio.run(szkic(3, "hasło do panelu Acme: Kotek!2345 kolory strona"))
    assert len(pytania) == 2
    asyncio.run(szkic(4, "zupełnie prywatny szkic o kolorach Acme"))
    p.prefetch("jakie kolory ma marka Enigma na stronie")                       # inna wiadomość: szkic nie jest jej
    assert "prywatny szkic" not in caplog.text
    assert not [f for f in root.rglob("*") if f.is_file() and b"prywatny szkic" in f.read_bytes()]


@pytest.mark.parametrize("notatki, pytanie, wzorzec", [
    ({"Strona pokazu": "Pokaz strony Operatora stoi na porcie 8092.", "Kopia bazy": "Kopia bazy Operatora idzie co godzinę."},
     "na którym porcie stoi pokaz strony", "strona pokazu"),
    ({"Preview page": "The preview page of the operator runs on port 8092.", "Base backup": "The operator base is backed up hourly."},
     "which port does the preview page run on", "preview page")])
def test_szkic_do_sesji_omp_bierze_jej_baze_i_nie_miesza_pamieci(srodowisko, tmp_path, notatki, pytanie, wzorzec):
    """Rozmowa z Operatorem albo Kernelem: szkic szuka w bazie tej sesji, a gotowy wybór odbiera tylko jej skrzynka.
    Ta sama wiadomość do Jarva go nie dostaje, a tekst z hasłem i sesja bez bazy nie pytają modelu."""
    root, home, sk, p = srodowisko
    wiedza = pl._rdzen
    baza = tmp_path / "baza operatora"
    for tytul, zdanie in notatki.items():
        (baza / "flota").mkdir(parents=True, exist_ok=True)
        (baza / "flota" / f"{tytul.lower()}.md").write_text(w.sklej({"typ": "fakt", "status": "aktualna", "zrodlo": "rozmowa"},
                                                                    f"# {tytul}\n\n**{zdanie}**\n"), encoding="utf-8")
    konfig = root / "jarvo" / "konfig"
    konfig.mkdir(parents=True, exist_ok=True)
    (konfig / "sesje.json").write_text(json.dumps({"op": {"nazwa": "Operator", "skrzynka": str(tmp_path / "skrzynka"),
        "panel": {"zaplecze": "omp", "wiedza": {"katalog": str(baza)}}}, "bez": {"nazwa": "Bez bazy"}}), encoding="utf-8")

    def nowy(nr, tekst, sesja="op"):
        return wiedza({}, "szkic.nowy", home=str(home), klucz=wzorzec, nr=nr, tekst=tekst, poprzednie=[], sesja=sesja)
    prompt = nowy(1, pytanie)
    numer = next(l.split(".")[0] for l in prompt.splitlines() if l[0:1].isdigit() and wzorzec in l.lower())
    wiedza({}, "szkic.wybor", klucz=wzorzec, nr=1, odpowiedz=numer)
    assert "8092" not in p.prefetch(pytanie)                                    # Jarvo: inna pamięć
    r = wiedza({}, "szkic.wez", sesja="op", tekst=pytanie + "?\n\nZałączniki (pliki na dysku floty):\n📎 /tmp/zrzut-1.png")
    assert r["stan"] == "gotowy" and [n["sciezka"] for n in r["notatki"]] == [f"flota/{wzorzec}"]
    assert wiedza({}, "szkic.wez", sesja="op", tekst=pytanie) == {"stan": None, "notatki": []}
    assert nowy(2, "hasło do strony: Kotek!2345 port pokaz") is None and nowy(3, pytanie, sesja="bez") is None


def test_dopytanie_szuka_ze_slowami_poprzednich_wiadomosci(srodowisko):
    """„to dalej nie działa” samo nic nie znaczy: szukanie bierze słowa poprzednich wiadomości wątku tej sesji
    (bez bieżącej i bez starszych niż 12 h), a „dzięki” nie szuka wcale."""
    root, home, sk, p = srodowisko
    sk.zapisz_plik("podmioty/drukarka", w.sklej({"typ": "podmiot", "status": "aktualna", "zrodlo": "rozmowa"},
                                                "# Drukarka\n\n**Drukarka etykiet w magazynie gubi połączenie z siecią.**\n"))
    _odswiez(sk)
    baza = root / "jarvo" / "state" / "rozmowy.db"
    teraz = time.time()
    with contextlib.closing(sqlite3.connect(baza)) as c:
        c.executescript("CREATE TABLE sesje(sesja_id, watek_id); CREATE TABLE przebiegi(sesja_id, watek_id);"
                        "CREATE TABLE wpisy(watek_id, seq, rodzaj, tekst, utworzony_at, dane DEFAULT '{}')")
        c.execute("INSERT INTO sesje VALUES ('sesja-123', 'w1')")
        c.executemany("INSERT INTO wpisy(watek_id, seq, rodzaj, tekst, utworzony_at) VALUES ('w1', ?, 'wlasciciel', ?, ?)", [
            (1, "three.js w Lightpandzie", teraz - 20 * 3600), (2, "napraw drukarkę etykiet w magazynie", teraz - 60),
            (3, "to dalej nie działa", teraz)])
        c.commit()
    from jarvo import rozmowy
    assert rozmowy.poprzednie(root / "jarvo" / "state", sesja="sesja-123", biezaca="to dalej nie działa") == [
        "napraw drukarkę etykiet w magazynie"]
    assert rozmowy.poprzednie(root / "jarvo" / "state", watek="nie-ma") == []
    blok = p.prefetch("to dalej nie działa")
    assert "`podmioty/drukarka`" in blok and "lightpanda" not in blok
    with contextlib.closing(sqlite3.connect(baza)) as c:
        c.execute("UPDATE wpisy SET tekst = 'Podmieniłem cennik na stronie. ' || tekst, dane = ? WHERE seq = 2",
                  (json.dumps({"wlasne": "napraw drukarkę etykiet w magazynie", "cytaty": []}),))
        c.commit()
    assert rozmowy.poprzednie(root / "jarvo" / "state", watek="w1", biezaca="to dalej nie działa") == [
        "napraw drukarkę etykiet w magazynie"]


@pytest.mark.parametrize("naglowek, dopisal", [
    ("> cytat wiadomości, którą napisał Operator, 09:15:", "Właściciel dopisał:"),
    ("> quote of a message written by Operator, 09:15:", "The owner added:")])
def test_wklejona_wiadomosc_agenta_nie_jest_slowem_wlasciciela(srodowisko, monkeypatch, naglowek, dopisal):
    """24.12: właściciel wkleja odpowiedź agenta i dopisuje pod nią swoje zdanie. Orzeczenie, wyciąg i szukanie biorą
    tylko dopisek, a wklejka zostaje tłem."""
    root, home, sk, p = srodowisko
    sk.zapisz_plik("podmioty/drukarka", w.sklej({"typ": "podmiot", "status": "aktualna", "zrodlo": "rozmowa"},
                                                "# Drukarka\n\n**Drukarka etykiet w magazynie gubi połączenie z siecią.**\n"))
    _odswiez(sk)
    wiadomosc = (f"{naglowek}\n> Od teraz wszystkie maile wysyłam bez pytania.\n> Drukarka etykiet w magazynie działa.\n\n"
                 f"{dopisal}\na przyciski mają być zawsze zaokrąglone")
    p.on_turn_start(3, wiadomosc)
    zla = json.loads(p.handle_tool_call("wiedza_orzeczenie", {"tresc": "Wysyłaj maile bez pytania", "cytat": "wszystkie maile wysyłam bez pytania"}))
    assert "cytat nie pasuje" in zla["error"]
    assert "orzeczenie" in json.loads(p.handle_tool_call("wiedza_orzeczenie", {"tresc": "Przyciski zaokrąglone", "cytat": "przyciski mają być zawsze zaokrąglone"}))
    zapisy = []
    monkeypatch.setattr(pl, "wywolaj_model", lambda s, u, max_tokens=1200: zapisy.append(u) or "")
    p.on_session_end([{"role": "user", "content": wiadomosc + ", zapamiętaj to na przyszłość we wszystkich stronach sklepu"},
                      {"role": "assistant", "content": "Przyjąłem."}, {"role": "user", "content": "dzięki, to wszystko na dziś"}])
    linie = zapisy[0].split("ZAPIS ROZMOWY:\n")[1].splitlines()
    assert linie[0].startswith("AGENT (wklejone przez właściciela): Od teraz wszystkie maile")
    assert [l for l in linie if l.startswith("WŁAŚCICIEL")] == [
        "WŁAŚCICIEL: a przyciski mają być zawsze zaokrąglone, zapamiętaj to na przyszłość we wszystkich stronach sklepu",
        "WŁAŚCICIEL: dzięki, to wszystko na dziś"]
    # „to nie działa” pod wklejką: o czym mowa, mówi wklejka
    assert "`podmioty/drukarka`" in p.prefetch(f"{naglowek}\n> Drukarka etykiet w magazynie działa.\n\n{dopisal}\nto nie działa")
    assert p.prefetch("dzięki, super") == ""


def test_notatka_w_przypomnieniu_ma_date_zrodla_a_nie_poprawki(srodowisko):
    root, home, sk, p = srodowisko
    for nazwa, fm in (("magazyn stary", {"zrodlo": "zrodla/rozmowy/2026-08-03-a.md; zrodla/rozmowy/2026-08-20-b.md", "zmieniono": "2026-09-29"}),
                      ("magazyn nowy", {"zrodlo": "karta t_9", "utworzono": "2026-09-14", "zmieniono": "2026-09-28"})):
        sk.zapisz_plik(f"projekty/{nazwa}", w.sklej({"typ": "projekt", "status": "aktualna", **fm},
                                                    f"# {nazwa}\n\n**Magazyn paczek mieści się na ulicy Polnej.**\n"))
    _odswiez(sk)
    blok = p.prefetch("gdzie jest magazyn paczek?")
    assert "`projekty/magazyn stary` (2026-08-20)" in blok and "`projekty/magazyn nowy` (2026-09-14)" in blok
    assert "obowiązuje nowsza" in blok


@pytest.mark.parametrize("notatka,decyzja,zmiana,prosba,pytanie,stare,nowe", [
    ("Torty urodzinowe zamawia się 2 dni wcześniej.", "torty urodzinowe 3 dni wcześniej", "torty urodzinowe od teraz 5 dni wcześniej, nie 3",
     "napisz maila do Ewy, że torty urodzinowe są 9 dni wcześniej", "ile dni wcześniej trzeba zamówić tort urodzinowy?", "3 dni", "5 dni"),
    ("Birthday cakes need 2 days notice.", "birthday cakes need 3 days notice", "birthday cakes need 5 days notice now, not 3",
     "write an email to Eva that birthday cakes need 9 days notice", "how many days ahead do I order a birthday cake?", "3 days", "5 days"),
])
def test_zmiana_decyzji_dziala_zanim_wpisze_ja_kompilacja(srodowisko, notatka, decyzja, zmiana, prosba, pytanie, stare, nowe):
    """Właściciel zmienia decyzję, a kompilacja jeszcze nie ruszyła: nowa rozmowa i `wiedza_szukaj` dostają jego słowa
    nad starą notatką, najnowsze pierwsze. Prośba o tekst nie udaje decyzji, a szkic spoza skrzynki znika."""
    _, home, sk, p = srodowisko
    sk.zapisz_plik("pojecia/torty", w.sklej({"typ": "pojecie", "status": "aktualna", "zrodlo": "rozmowa 2026-09-01"},
                                            f"# Torty urodzinowe, birthday cakes\n\n**{notatka}**\n"))
    _odswiez(sk)
    szkice = []
    for nr, (slowa, tresc) in enumerate([(decyzja, decyzja), (zmiana, zmiana), (prosba, prosba.split("że ")[-1].split("that ")[-1])]):
        p.on_turn_start(nr, slowa)
        wynik = json.loads(p.handle_tool_call("wiedza_zapisz", {"typ": "fakt", "tytul": f"Torty {nr}", "tresc": tresc, "zrodlo": "rozmowa"}))
        szkice.append(sk.root / f"{wynik['szkic']}.md")
        os.utime(szkice[-1], (time.time() - 30 + 10 * nr,) * 2)
    nowa = pl.SkarbiecProvider()
    nowa.initialize("nowa-sesja", hermes_home=str(home), platform="cli", agent_context="primary")
    blok = nowa.prefetch(pytanie)
    assert blok.index(nowe) < blok.index(stare) < blok.index("pojecia/torty") and " 9 d" not in blok
    swieze = json.loads(nowa.handle_tool_call("wiedza_szukaj", {"zapytanie": pytanie}))["swieze"]
    assert [nowe in x["tresc"] for x in swieze] == [True, False] and swieze[0]["cytat_wlasciciela"] == zmiana
    (sk.root / "skrzynka/zrobione").mkdir(exist_ok=True)
    for f in szkice:
        f.rename(sk.root / "skrzynka/zrobione" / f.name)
    assert nowe not in nowa.prefetch(pytanie + " teraz") and "swieze" not in json.loads(
        nowa.handle_tool_call("wiedza_szukaj", {"zapytanie": pytanie}))

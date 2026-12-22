"""Agent biznesowy (fleet.yaml `marka`, docs/WIEDZA.md „Agenci biznesowi”): w skarbcu widzi tylko `brands/<marka>/`,
`agenci/<siebie>/`, `fleet/`, `inspiracje/`, księgę błędów `bledy/` i orzeczenia swoje, swojej marki i wszystkich. Szukanie (słowa i wektory),
czytanie, przypomnienia, szkice, orzeczenia, strażnik narzędzi plików i kompilacja; agent bez marki widzi wszystko."""
import importlib.util
import json
import re
import sys
import types
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO / "wiedza"))
import wiedza as w  # noqa: E402
import kompilacja as k  # noqa: E402
from atrapa_wektorow import AtrapaWektorow, usluga_atrapy  # noqa: E402

# stub interfejsu Hermesa (jak w test_wiedza_plugin.py): agent/memory_provider.py bez importu Hermesa
if "agent.memory_provider" not in sys.modules:
    agent_pkg = types.ModuleType("agent")
    mp = types.ModuleType("agent.memory_provider")

    class MemoryProvider:                      # noqa: D401 - stub
        pass

    class _Thread:
        def __init__(self, target, name): self.target = target
        def start(self): pass

    mp.MemoryProvider = MemoryProvider
    mp.is_trivial_prompt = lambda text: not text or len(text.strip()) < 4 or text.strip().startswith("/")
    mp.spawn_context_thread = lambda target, *, name, daemon=True: _Thread(target, name)
    agent_pkg.memory_provider = mp
    sys.modules["agent"], sys.modules["agent.memory_provider"] = agent_pkg, mp

if "jarvo_wiedza_plugin" in sys.modules:
    pl = sys.modules["jarvo_wiedza_plugin"]
else:
    spec = importlib.util.spec_from_file_location("jarvo_wiedza_plugin", REPO / "wiedza" / "plugin" / "__init__.py")
    pl = importlib.util.module_from_spec(spec)
    sys.modules["jarvo_wiedza_plugin"] = pl
    spec.loader.exec_module(pl)


def _agent(name, short, **extra):
    return {"name": name, "short": short, "title": short, "emoji": "", "kind": "specialist", "description": f"Agent {short}.",
            "room": "office", "label": short, "telegram_topic": short.lower(), "autonomy_max": "A1", "skills": [], "scripts": [], **extra}


FLEET = {"orchestrator": "jarvo", "agents": [_agent("jarvo", "Jarvo"), _agent("jarvo-web", "Web"),
                                             _agent("jarvo-sklep", "Sklep", marka="sklep", handle="sklep")]}
ZAKRES = ("brands/sklep/", "agenci/jarvo-sklep/", "fleet/", "inspiracje/", "bledy/", "orzeczenia/sklep", "orzeczenia/marki/sklep",
          "orzeczenia/wszyscy")


def notatka(sk, rel, tytul, tresc, typ="fakt", **fm):
    front = {"typ": typ, "tagi": ["test"], "utworzono": "2026-11-01", "zmieniono": "2026-11-01", "status": "aktualna", "zrodlo": "karta t_1", **fm}
    sk.zapisz_plik(rel, w.sklej(front, f"# {tytul}\n\n**{tresc}**\n\n## Powiązane\n- [[brands/_hub-marki|Marki]]\n"))


@pytest.fixture
def skarbiec(tmp_path, monkeypatch):
    """Dane floty jak natywnie: <root>/jarvo/knowledge i state, profile <root>/profiles/<agent>."""
    monkeypatch.setenv("WIEDZA_DZIS", "2026-11-14")
    for zmienna in ("JARVO_KNOWLEDGE_DIR", "JARVO_STATE_DIR", "HERMES_HOME"):
        monkeypatch.delenv(zmienna, raising=False)
    root = tmp_path / "data"
    kn, stan = root / "jarvo" / "knowledge", root / "jarvo" / "state"
    for a in FLEET["agents"]:
        (root / "profiles" / a["name"]).mkdir(parents=True)
    fleet = tmp_path / "fleet.json"
    fleet.write_text(json.dumps(FLEET, ensure_ascii=False), encoding="utf-8")
    assert w.main(["--skarbiec", str(kn), "--stan", str(stan), "zasiej", "--fleet", str(fleet)]) == 0
    sk = w.Skarbiec(kn, stan)
    notatka(sk, "projekty/strona pani basi", "Strona pani Basi", "Strona internetowa dla pani Basi: wizytówka salonu fryzjerskiego.", typ="projekt")
    notatka(sk, "user/firma wlasciciela", "Firma właściciela", "Właściciel robi strona internetowa i automatyzacje dla firm.")
    notatka(sk, "brands/enigmalabz/kernel gpu", "Kernel GPU Enigma", "Silnik GPU Enigmalabz: strona internetowa produktu i kernel.")
    sk.plik("brands/enigmalabz/BRAND.md").write_text("# Brand kit: Enigmalabz\n\nStrona internetowa enigmalabz, kolory czarne.\n", encoding="utf-8")
    notatka(sk, "brands/sklep/oferta sklep", "Oferta Sklep", "Sklep: strona internetowa i automatyzacja dla małych firm.")
    sk.plik("brands/sklep/BRAND.md").write_text("# Brand kit: Sklep\n\nStrona internetowa sklep.pl, kolory granatowe.\n", encoding="utf-8")
    notatka(sk, "agenci/jarvo-sklep/lejek klientow", "Lejek klientów", "Lejek: grupy na Facebooku, kto szuka strona internetowa.",
            agent="jarvo-sklep")
    notatka(sk, "agenci/jarvo-web/lighthouse", "Lighthouse w Chromium", "Web mierzy strona internetowa Lighthouse w Chromium.", agent="jarvo-web")
    notatka(sk, "fleet/strona w tydzien", "Strona w tydzień", "Lekcja floty: strona internetowa w tydzień, bez dziur w treści.", typ="lekcja")
    w.dodaj_orzeczenie(sk, "wszyscy", "Odpowiadaj po polsku", "człowiek")
    w.dodaj_orzeczenie(sk, "marki/sklep", "Ceny podawaj brutto", "człowiek")
    w.dodaj_orzeczenie(sk, "marki/enigmalabz", "Kernel nazywaj silnikiem Enigmy", "człowiek")
    w.dodaj_orzeczenie(sk, "jarvo-sklep", "Posty publikuj dopiero po tak właściciela", "człowiek")
    assert w.main(["--skarbiec", str(kn), "--stan", str(stan), "indeksuj"]) == 0
    return root, sk


def provider(root, agent):
    p = pl.SkarbiecProvider()
    p.initialize("sesja-marki", hermes_home=str(root / "profiles" / agent), platform="api_server", agent_context="primary")
    return p


def szukaj(p, **args):
    return json.loads(p.handle_tool_call("wiedza_szukaj", {"zapytanie": "strona internetowa", "limit": 12, **args}))


def test_zasiew_niesie_marke_i_hub_marki(skarbiec):
    root, sk = skarbiec
    meta = json.loads((sk.stan / "wiedza-agenci.json").read_text(encoding="utf-8"))
    assert meta["jarvo-sklep"]["marka"] == "sklep" and "marka" not in meta["jarvo"] and "marka" not in meta["jarvo-web"]
    assert meta["jarvo-sklep"]["orzeczenia"] == "orzeczenia/sklep"
    hub = sk.wczytaj("brands/sklep/_hub-sklep")
    assert hub.fm["typ"] == "hub" and "[[orzeczenia/marki/sklep|" in hub.tresc
    assert "brands/sklep/oferta sklep" in hub.tresc                          # lista automatyczna marki (indeksuj)
    assert "marka: [[brands/sklep/_hub-sklep|sklep]]" in sk.wczytaj("agenci/jarvo-sklep/_hub-sklep").tresc
    assert "marka:" not in sk.wczytaj("agenci/jarvo-web/_hub-web").tresc
    assert sk.istnieje("orzeczenia/marki/sklep")
    assert w.zakres_marki("sklep", "jarvo-sklep", "orzeczenia/sklep") == ZAKRES
    assert w.zakres_marki("") == ()
    with pytest.raises(ValueError, match="marka"):
        w.zakres_marki("../x")
    ix = w.Indeks(sk)
    try:
        bledy = [b for b in w.lint(sk, ix)["bledy"] if "sklep" in b]
    finally:
        ix.zamknij()
    assert bledy == []


@pytest.mark.parametrize("dane", ['{"jarvo-sklep":', '[]', '{"jarvo-sklep":null}',
                                  '{"jarvo-sklep":{"marka":"sklep","marka":""}}'])
def test_nieczytelne_przypisania_nie_daja_pelnego_dostepu(skarbiec, monkeypatch, dane):
    root, sk = skarbiec
    home = str(root / "profiles" / "jarvo-sklep")
    monkeypatch.setenv("HERMES_HOME", home)
    p = provider(root, "jarvo-sklep")
    (sk.stan / "wiedza-agenci.json").write_text(dane, encoding="utf-8")
    with pytest.raises(ValueError):
        p.initialize("nowa", hermes_home=home)
    assert "error" in szukaj(p)
    assert not p.system_prompt_block()
    assert pl.straznik(tool_name="read_file", args={"path": str(sk.root / "user/firma wlasciciela.md")})["action"] == "block"
    with pytest.raises(ValueError):
        k.Kompilacja(sk, _model([]), rownolegle=1).uruchom()


def test_bledna_marka_nie_otwiera_skarbca(skarbiec, monkeypatch):
    root, sk = skarbiec
    plik = sk.stan / "wiedza-agenci.json"
    przed = plik.read_bytes()
    with pytest.raises(ValueError, match="marka"):
        w.zasiej(sk, {"agents": [dict(FLEET["agents"][-1], marka="../x")]}, None, None)
    assert plik.read_bytes() == przed
    meta = json.loads(przed)
    meta["jarvo-sklep"]["marka"] = "../x"
    plik.write_text(json.dumps(meta), encoding="utf-8")
    monkeypatch.setenv("HERMES_HOME", str(root / "profiles" / "jarvo-sklep"))
    blok = pl.straznik(tool_name="read_file", args={"path": str(sk.root / "user/firma wlasciciela.md")})
    assert blok["action"] == "block"
    assert "error" in szukaj(provider(root, "jarvo-sklep"))


@pytest.mark.parametrize("obca", ["enigmalabz", "../x"])
def test_szkic_z_obca_marka_nie_trafia_do_modelu(skarbiec, obca):
    _, sk = skarbiec
    w.zapisz_szkic(sk, "fakt", "Oferta", "Oferta na stronę internetową", "rozmowa", "jarvo-sklep", [],
                   skad="test", marka=obca)
    model = _model([])
    wynik = k.Kompilacja(sk, model, rownolegle=1).uruchom()
    assert wynik["odrzucone"] == 1 and not model.prompty and not wynik["notatki"]


def test_szukaj_tylko_w_zakresie_marki(skarbiec):
    root, sk = skarbiec
    p = provider(root, "jarvo-sklep")
    wyn = szukaj(p)
    sciezki = [r["sciezka"] for r in wyn["wyniki"]]
    assert "brands/sklep/oferta sklep" in sciezki and "agenci/jarvo-sklep/lejek klientow" in sciezki
    assert "fleet/strona w tydzien" in sciezki
    assert all(w.w_zakresie(s, ZAKRES) for s in sciezki), sciezki
    assert "enigma" not in json.dumps(wyn, ensure_ascii=False).lower() and "basi" not in json.dumps(wyn, ensure_ascii=False).lower()
    assert len([r for r in szukaj(p, limit=2)["wyniki"] if r["typ"] != "orzeczenia"]) == 2     # limit liczony w zakresie
    for zly in ("projekty", "user", "brands/enigmalabz", "agenci/jarvo-web", "rozmowy"):
        blad = szukaj(p, folder=zly)["error"]
        assert "poza Twoim zakresem" in blad and "`brands/sklep`" in blad, zly
    assert {r["sciezka"] for r in szukaj(p, folder="brands")["wyniki"]} <= {"brands/sklep/oferta sklep", "brands/sklep/BRAND",
                                                                                "orzeczenia/marki/sklep"}
    assert [r["sciezka"] for r in szukaj(p, folder="brands/sklep")["wyniki"]]


def test_szukaj_wektorami_tylko_w_zakresie(skarbiec):
    root, sk = skarbiec
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        ix.odswiez_wektory(AtrapaWektorow())
        wyn = ix.szukaj("strona internetowa enigmalabz kernel", limit=5, wektory=AtrapaWektorow(), zakres=ZAKRES)
        assert ix.silnik == "hybryda" and wyn and all(w.w_zakresie(r["sciezka"], ZAKRES) for r in wyn)
        wszystkie = ix.szukaj("strona internetowa enigmalabz kernel", limit=5, wektory=AtrapaWektorow())
        assert any(r["sciezka"].startswith("brands/enigmalabz/") for r in wszystkie)     # bez zakresu: cały skarbiec
    finally:
        ix.zamknij()
    with usluga_atrapy(sk.stan):                                                 # wtyczka przez usługę wektorów
        assert w.main(["--skarbiec", str(sk.root), "--stan", str(sk.stan), "indeksuj"]) == 0
        sciezki = [r["sciezka"] for r in szukaj(provider(root, "jarvo-sklep"), zapytanie="kernel gpu enigmalabz")["wyniki"]]
        assert all(w.w_zakresie(s, ZAKRES) for s in sciezki), sciezki


def test_czytaj_tylko_w_zakresie(skarbiec):
    root, sk = skarbiec
    p = provider(root, "jarvo-sklep")

    def czytaj(s):
        return json.loads(p.handle_tool_call("wiedza_czytaj", {"sciezka": s}))
    for dozwolona in ("brands/sklep/oferta sklep", "brands/sklep/BRAND", "agenci/jarvo-sklep/lejek klientow",
                      "fleet/strona w tydzien", "orzeczenia/wszyscy", "orzeczenia/marki/sklep", "orzeczenia/sklep"):
        assert "tresc" in czytaj(dozwolona), dozwolona
    for zakazana in ("projekty/strona pani basi", "user/firma wlasciciela", "brands/enigmalabz/kernel gpu", "brands/enigmalabz/BRAND",
                     "brands/sklep/../enigmalabz/kernel gpu", "orzeczenia/marki/enigmalabz", "agenci/jarvo-web/lighthouse",
                     "brands/_hub-marki", "_hub-skarbiec"):
        odp = czytaj(zakazana)
        assert "tresc" not in odp and "poza Twoim zakresem" in odp["error"] and "wiedza_szukaj" in odp["error"], zakazana


def test_przypomnienie_i_prompt_agenta_marki(skarbiec):
    root, sk = skarbiec
    p = provider(root, "jarvo-sklep")
    blok = p.system_prompt_block()
    assert blok.startswith("# Skarbiec wiedzy (jarvo-wiedza): zakres marki `sklep`") and "`brands/sklep/`" in blok
    assert "Masz wspólny skarbiec" not in blok and "Jestem agentem marki `sklep`" in blok
    assert "Ceny podawaj brutto" in blok and "Posty publikuj dopiero po tak właściciela" in blok and "Odpowiadaj po polsku" in blok
    assert "Kernel nazywaj silnikiem Enigmy" not in blok                          # orzeczenia innej marki nigdy
    r = p.prefetch("klient pyta o strona internetowa dla firmy enigmalabz kernel")
    assert "brands/sklep/oferta sklep" in r or "agenci/jarvo-sklep/lejek klientow" in r
    for notatka_ in re.findall(r"^- `([^`]+)`", r, re.M):
        assert w.w_zakresie(notatka_, ZAKRES), notatka_
    assert "enigma" not in r.lower() and "basi" not in r.lower() and "projekty/" not in r
    assert "Ceny podawaj brutto" not in r and "Orzeczenia" not in r              # orzeczenia stoją w prompcie, nie przed turą
    schematy = {t["name"]: t for t in p.get_tool_schemas()}
    assert schematy["wiedza_orzeczenie"]["parameters"]["properties"]["kogo"]["description"] == "ja (ten agent) albo marki/sklep; domyślnie ja"
    assert "brands/sklep" in schematy["wiedza_szukaj"]["parameters"]["properties"]["folder"]["description"]


def test_agent_bez_marki_widzi_wszystko(skarbiec):
    root, sk = skarbiec
    p = provider(root, "jarvo")
    sciezki = {r["sciezka"] for r in szukaj(p)["wyniki"]}
    assert {"projekty/strona pani basi", "brands/enigmalabz/kernel gpu", "brands/sklep/oferta sklep"} <= sciezki
    assert "tresc" in json.loads(p.handle_tool_call("wiedza_czytaj", {"sciezka": "projekty/strona pani basi"}))
    assert "error" not in szukaj(p, folder="projekty")
    blok = p.system_prompt_block()
    assert blok.startswith("# Skarbiec wiedzy floty (jarvo-wiedza)\nMam wspólny skarbiec wiedzy floty:")
    assert "Kernel nazywaj silnikiem Enigmy" in blok and "Ceny podawaj brutto" in blok     # każda marka
    r = p.prefetch("kernel gpu enigmalabz")
    assert "brands/enigmalabz/kernel gpu" in r and "Kernel nazywaj silnikiem Enigmy" not in r
    schematy = {t["name"]: t for t in p.get_tool_schemas()}
    assert schematy["wiedza_orzeczenie"]["parameters"]["properties"]["kogo"]["description"] == "ja (ten agent), wszyscy albo marki/<marka>; domyślnie ja"
    z = json.loads(p.handle_tool_call("wiedza_zapisz", {"typ": "fakt", "tytul": "Fakt Jarva", "tresc": "Treść.", "zrodlo": "rozmowa"}))
    assert "marka" not in w.podziel((sk.root / f"{z['szkic']}.md").read_text(encoding="utf-8"))[0]


def test_orzeczenia_w_bloku_promptu_wszystkie_i_raz(skarbiec):
    """15.11: jeden limit znaków obcinał przypomnienie z końca i Jarvo dostawał 3 z 20 orzeczeń. 20.11: orzeczenia
    szły w każdym przypomnieniu przed turą (25 linii, ok. 7 000 znaków na wiadomość, zostają w historii), więc stoją
    raz w bloku promptu: każdy plik z własnym limitem, każda marka dla agenta bez marki, bez „(źródło: …)”."""
    root, sk = skarbiec
    for i in range(18):
        w.dodaj_orzeczenie(sk, "wszyscy", f"Zasada numer {i} dla całej floty z długim uzasadnieniem " + "słowo " * 40, "rozmowa z cytatem " * 8)
    for agent in ("jarvo", "jarvo-web"):
        p = provider(root, agent)
        blok = p.system_prompt_block()
        assert all(blok.count(f"Zasada numer {i} ") == 1 for i in range(18))
        assert "Kernel nazywaj silnikiem Enigmy" in blok and "Ceny podawaj brutto" in blok    # marki bez dopasowanej notatki
        assert "(źródło:" not in blok and blok.index("## Orzeczenia właściciela") > blok.index("- Nigdy nie zapisuję sekretów")
        r = p.prefetch("kernel gpu enigmalabz strona internetowa")
        assert "Zasada numer" not in r and "## Skarbiec wiedzy" in r and len(r) <= pl.MAX_PRZYPOMNIENIA
    blok = provider(root, "jarvo-sklep").system_prompt_block()
    assert "Ceny podawaj brutto" in blok and "Zasada numer 17 " in blok and "Enigmy" not in blok


def test_szkic_i_lustro_pamieci_niosa_marke(skarbiec):
    root, sk = skarbiec
    p = provider(root, "jarvo-sklep")
    z = json.loads(p.handle_tool_call("wiedza_zapisz", {"typ": "fakt", "tytul": "Piekarnia chce stronę", "tresc": "Piekarnia z Lublina pyta o stronę.",
                                                        "zrodlo": "grupa FB"}))
    fm, _ = w.podziel((sk.root / f"{z['szkic']}.md").read_text(encoding="utf-8"))
    assert fm["marka"] == "sklep" and fm["agent"] == "jarvo-sklep"
    (root / "profiles" / "jarvo-sklep" / "memories").mkdir(parents=True, exist_ok=True)
    (root / "profiles" / "jarvo-sklep" / "memories" / "MEMORY.md").write_text("Właściciel odpowiada klientom wieczorem (rozmowa 2026-11-14)",
                                                                             encoding="utf-8")
    p.on_memory_write("add", "memory", "Właściciel odpowiada klientom wieczorem (rozmowa 2026-11-14)")
    fm, _ = w.podziel((sk.root / "skrzynka/pamiec-jarvo-sklep.md").read_text(encoding="utf-8"))
    assert fm["marka"] == "sklep"


def test_orzeczenie_agenta_marki_tylko_ja_albo_marka(skarbiec):
    root, sk = skarbiec
    p = provider(root, "jarvo-sklep")
    p.on_turn_start(1, "Nie, ceny w ofertach zawsze podawaj z VAT, brutto, nigdy netto.")
    cytat = "ceny w ofertach zawsze podawaj z VAT"
    for kogo in ("wszyscy", "marki/enigmalabz", "jarvo-web", "web"):
        odp = json.loads(p.handle_tool_call("wiedza_orzeczenie", {"kogo": kogo, "tresc": "Ceny brutto", "cytat": cytat}))
        assert "tylko dla siebie" in odp["error"] and "marki/sklep" in odp["error"], kogo
    assert "Ceny brutto" not in (sk.root / "orzeczenia/wszyscy.md").read_text(encoding="utf-8")
    ok = json.loads(p.handle_tool_call("wiedza_orzeczenie", {"kogo": "marki/sklep", "tresc": "Ceny w ofertach brutto", "cytat": cytat}))
    assert "Ceny w ofertach brutto" in ok["orzeczenie"]
    for kogo in ("ja", "sklep", "jarvo-sklep"):
        ok = json.loads(p.handle_tool_call("wiedza_orzeczenie", {"kogo": kogo, "tresc": f"Ceny z VAT {kogo}", "cytat": cytat}))
        assert "orzeczenie" in ok, kogo
    assert "Ceny z VAT sklep" in (sk.root / "orzeczenia/sklep.md").read_text(encoding="utf-8")


def test_straznik_narzedzi_plikow_w_zakresie_marki(skarbiec, monkeypatch):
    root, sk = skarbiec
    kn = sk.root
    monkeypatch.setenv("HERMES_HOME", str(root / "profiles" / "jarvo-sklep"))
    for narzedzie, sciezka in (("read_file", "projekty/strona pani basi.md"), ("read_file", "brands/enigmalabz/BRAND.md"),
                               ("read_file", "orzeczenia/marki/enigmalabz.md"), ("search_files", ""), ("search_files", "brands"),
                               ("search_files", "projekty"), ("write_file", "brands/enigmalabz/BRAND.md"),
                               ("read_file", "brands/sklep/../enigmalabz/BRAND.md")):
        blok = pl.straznik(tool_name=narzedzie, args={"path": str(kn / sciezka) if sciezka else str(kn), "pattern": "x"})
        assert blok and blok["action"] == "block" and "poza Twoim zakresem" in blok["message"] and "wiedza_szukaj" in blok["message"], (narzedzie, sciezka)
    v4a = f"*** Begin Patch\n*** Update File: {kn / 'user/firma wlasciciela.md'}\n@@\n-a\n+b\n*** End Patch"
    assert pl.straznik(tool_name="patch", args={"mode": "patch", "patch": v4a})["action"] == "block"
    for narzedzie, sciezka in (("read_file", "brands/sklep/BRAND.md"), ("read_file", "agenci/jarvo-sklep/lejek klientow.md"),
                               ("search_files", "fleet"), ("search_files", "brands/sklep"), ("read_file", "orzeczenia/wszyscy.md"),
                               ("write_file", "brands/sklep/BRAND.md"), ("read_file", "inspiracje/strony/x/y.md")):
        assert pl.straznik(tool_name=narzedzie, args={"path": str(kn / sciezka), "pattern": "x"}) is None, (narzedzie, sciezka)
    zapis = pl.straznik(tool_name="write_file", args={"path": str(kn / "agenci/jarvo-sklep/lejek klientow.md"), "content": "x"})
    assert zapis["action"] == "block" and "pisze tylko kompilacja" in zapis["message"]          # w zakresie, ale notatka
    assert pl.straznik(tool_name="read_file", args={"path": str(root / "workspaces" / "raport.md")}) is None
    monkeypatch.setenv("HERMES_HOME", str(root / "profiles" / "jarvo"))                           # bez marki: bez zmian
    assert pl.straznik(tool_name="read_file", args={"path": str(kn / "projekty/strona pani basi.md")}) is None
    assert pl.straznik(tool_name="search_files", args={"path": str(kn), "pattern": "x"}) is None


def _model(odpowiedzi):
    prompty, kolejka = [], list(odpowiedzi)

    def f(system, user):
        prompty.append(user)
        return json.dumps(kolejka.pop(0) if kolejka else {"wyniki": []}, ensure_ascii=False)
    f.prompty = prompty
    return f


def test_kompilacja_kladzie_szkic_marki_w_brands(skarbiec):
    root, sk = skarbiec
    w.zapisz_szkic(sk, "projekt", "Strona dla piekarni", "Piekarnia z Lublina chce strona internetowa z menu.", "grupa FB",
                   "jarvo-sklep", ["lead"], skad="test", marka="sklep")
    model = _model([
        {"wyniki": [{"decyzja": "nowa", "sciezka": "projekty/strona dla piekarni", "typ": "projekt", "tytul": "Strona dla piekarni",
                     "streszczenie": "Piekarnia z Lublina chce stronę z menu", "tresc": "Piekarnia z Lublina pyta o stronę z menu.",
                     "linki": ["projekty/strona pani basi", "brands/enigmalabz/kernel gpu", "brands/sklep/oferta sklep"]},
                    {"decyzja": "aktualizacja", "sciezka": "projekty/strona pani basi", "typ": "projekt", "tytul": "Piekarnia: termin",
                     "streszczenie": "Termin piekarni to grudzień", "tresc": "Piekarnia chce stronę do grudnia."},
                    {"decyzja": "aktualizacja", "sciezka": "brands/sklep/BRAND", "typ": "fakt", "tytul": "Kolory piekarni",
                     "streszczenie": "Piekarnia lubi brąz", "tresc": "Piekarnia chce brązowe kolory."}]}])
    przed_basia = (sk.root / "projekty/strona pani basi.md").read_text(encoding="utf-8")
    przed_kit = (sk.root / "brands/sklep/BRAND.md").read_text(encoding="utf-8")
    r = k.Kompilacja(sk, model, rownolegle=1).uruchom()
    prompt = model.prompty[0]
    assert "Marka agenta: sklep. Notatki tylko w folderach: brands/sklep/, agenci/jarvo-sklep/" in prompt
    assert "enigma" not in prompt.lower() and "projekty/" not in prompt and "user/" not in prompt and "pani basi" not in prompt.lower()
    assert "- brands/sklep/_hub-sklep" in prompt and "Ceny podawaj brutto" in prompt and "Kernel nazywaj" not in prompt
    assert r["nowe"] == 3 and all(n.startswith("brands/sklep/") for n in r["notatki"]), r["notatki"]
    nowa = sk.wczytaj("brands/sklep/strona dla piekarni")
    cele = [c for c, _e, _a in nowa.linki]
    assert cele[0] == "brands/sklep/_hub-sklep" and "brands/sklep/oferta sklep" in cele
    assert all(w.w_zakresie(c, ZAKRES) for c in cele), cele
    assert (sk.root / "projekty/strona pani basi.md").read_text(encoding="utf-8") == przed_basia          # cudza notatka nietknięta
    assert (sk.root / "brands/sklep/BRAND.md").read_text(encoding="utf-8") == przed_kit                 # brand kit nietknięty
    assert "brands/sklep/strona dla piekarni" in sk.wczytaj("brands/sklep/_hub-sklep").tresc       # lista huba marki
    ix = w.Indeks(sk)
    try:
        assert [b for b in w.lint(sk, ix)["bledy"] if "sklep" in b] == []
    finally:
        ix.zamknij()


def test_kompilacja_marka_z_agenta_gdy_szkic_jej_nie_ma(skarbiec):
    """Szkic z karty albo `wiedza.py zapisz` bez pola `marka`: kompilacja bierze markę agenta z wiedza-agenci.json."""
    root, sk = skarbiec
    w.zapisz_szkic(sk, "lekcja", "Grupy FB rano", "Posty w grupach rano mają więcej odpowiedzi.", "karta t_5", "jarvo-sklep", [], skad="test")
    model = _model([{"wyniki": [{"decyzja": "nowa", "sciezka": "pojecia/grupy fb rano", "typ": "lekcja", "tytul": "Grupy FB rano",
                                 "streszczenie": "Posty rano mają więcej odpowiedzi", "tresc": "Posty w grupach rano mają więcej odpowiedzi.",
                                 "linki": []}]}])
    r = k.Kompilacja(sk, model, rownolegle=1).uruchom()
    assert r["notatki"] == ["brands/sklep/grupy fb rano"]
    assert not (sk.root / "pojecia/grupy fb rano.md").exists()


def test_orzeczenie_ponad_limit_nie_ginie_po_cichu_a_uchylone_nie_ida_do_kompilacji(skarbiec, capfd):
    """9.12: plik orzeczeń Jarva miał 23 obowiązujące linie przy limicie 20 i trzy korekty właściciela (m.in. „konto
    dla JARO zakładasz od razu”) nie dochodziły do agenta bez żadnego śladu. Limit 60 mieści wszystko, co dziś jest,
    a linia ponad limit jest zgłaszana (`pominiete`, ostrzeżenie w logu). Kompilacja dostaje te same linie co agent:
    bez uchylonych i bez ich uchyleń."""
    _root, sk = skarbiec
    for i in range(23):
        w.dodaj_orzeczenie(sk, "wszyscy", f"Zasada numer {i} dla całej floty", "rozmowa")
    w.dodaj_orzeczenie(sk, "wszyscy", "Orzeczenie z 2026-11-14 „Zasada numer 3 dla całej floty” jest uchylone", "rozmowa")
    linie, uchylenia, pominiete = w.orzeczenia_w_mocy(sk, [("orzeczenia/wszyscy", w.MAX_ORZECZEN)])
    assert len(linie) == 22 + _zasiane(sk) and not pominiete and len(uchylenia) == 1
    assert any("Zasada numer 0 " in l for l in linie) and not any("numer 3 " in l for l in linie)
    _, _, pominiete = w.orzeczenia_w_mocy(sk, [("orzeczenia/wszyscy", 20)])
    assert pominiete == {"orzeczenia/wszyscy": 2 + _zasiane(sk)}
    capfd.readouterr()
    pl.orzeczenia_obowiazujace(sk, [("orzeczenia/wszyscy", 20)])
    assert "najstarsze nie idą do promptu" in capfd.readouterr().err
    w.zapisz_szkic(sk, "fakt", "Orzeczenia w kompilacji", "Sprawdzenie linii orzeczeń w kompilacji.", "rozmowa", "")
    prompty = []
    k.Kompilacja(sk, lambda system, user: prompty.append(user) or '{"wyniki": [{"decyzja": "odrzuc", "powod": "test"}]}',
                 rownolegle=1).uruchom()
    do_kompilacji = prompty[0].splitlines()
    assert any("Zasada numer 0 " in l for l in do_kompilacji) and not any("numer 3 " in l for l in do_kompilacji)
    assert not any("jest uchylone" in l for l in do_kompilacji)


def _zasiane(sk) -> int:
    """Linie, które zasiew sam wpisuje do `orzeczenia/wszyscy` (zwykle zero)."""
    return sum(1 for l in w.linie_orzeczen(sk, "orzeczenia/wszyscy") if "Zasada numer" not in l and "uchylone" not in l)


def test_orzeczenie_tylko_do_znanego_adresata_i_bez_gubienia_linii(skarbiec):
    """9.12 (audyt): adresat spoza floty (np. „flota”) tworzył plik, którego nikt nie czyta, a agent potwierdzał zapis;
    dwa zapisy naraz gubiły linię (odczyt, dopisanie i zapis bez zamka, wspólny plik `.tmp`)."""
    _root, sk = skarbiec
    with pytest.raises(ValueError, match="nieznany adresat"):
        w.dodaj_orzeczenie(sk, "flota", "Zawsze pisz po polsku", "rozmowa")
    assert not (sk.root / "orzeczenia/flota.md").exists()
    assert w.adresat_orzeczenia(sk, "jarvo-sklep")[0] == w.adresat_orzeczenia(sk, "Sklep")[0]      # pełna i krótka nazwa
    import threading
    bledy = []

    def pisz(n):
        try:
            w.dodaj_orzeczenie(sk, "wszyscy", f"Równoległa zasada {n} dla floty", "rozmowa")
        except Exception as e:                   # noqa: BLE001
            bledy.append(e)
    watki = [threading.Thread(target=pisz, args=(n,)) for n in range(8)]
    [t.start() for t in watki]
    [t.join() for t in watki]
    linie = w.linie_orzeczen(sk, "orzeczenia/wszyscy")
    assert not bledy and all(any(f"Równoległa zasada {n} " in l for l in linie) for n in range(8)), (bledy, linie)
    assert not list((sk.root / "orzeczenia").glob("*.tmp"))

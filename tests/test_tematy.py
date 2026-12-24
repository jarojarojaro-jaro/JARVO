"""Główne tematy (docs/WIEDZA.md §6b): rozmowa → właściwy temat → następna rozmowa to wie; temat zakłada się sam i nie
powstaje drugi raz; nowsza decyzja wygrywa z odesłaniem do starej; żaden fakt nie ginie; sekcje nie rosną bez końca;
prośby właściciela „zrób główny temat X” i „połącz X z Y”; drugi krok szukania; licznik w statusie; świeża instalacja nie ma cudzych tematów."""
import json
import re

import pytest

import kompilacja_lib as k
import wiedza_lib as w
from test_kompilacja import _w_main, notatka, szkic
from test_wiedza_plugin import pl  # stub interfejsu Hermesa i moduł wtyczki

DZIS = "2026-10-20"
ANGIELSKI = "angielski: pisz do mnie i oddawaj wyniki po angielsku"      # wartość z pierwszego spotkania w panelu
SEKCJE = {"pl": ["Stan teraz", "Decyzje właściciela", "Plan", "Czego się nauczyliśmy", "Linki i badania", "Otwarte pytania", "Dziennik"],
          "en": ["Now", "Decisions", "Plan", "What we learned", "Links", "Open questions", "Log"]}
FLEET = {"orchestrator": "jarvo", "agents": [
    {"name": "jarvo", "short": "Jarvo", "title": "Main Judge", "emoji": "🛰️", "kind": "orchestrator", "description": "Szef.",
     "room": "bridge", "label": "Mostek", "telegram_topic": "general", "autonomy_max": "A1", "skills": [], "scripts": []}]}


@pytest.fixture
def sk(tmp_path, monkeypatch):
    monkeypatch.setenv("WIEDZA_DZIS", DZIS)
    root = tmp_path / "jarvo" / "knowledge"
    (tmp_path / "fleet.json").write_text(json.dumps(FLEET), encoding="utf-8")
    _w_main(["--skarbiec", str(root), "--stan", str(tmp_path / "jarvo" / "state"), "zasiej", "--fleet", str(tmp_path / "fleet.json")])
    return w.Skarbiec(root, tmp_path / "jarvo" / "state")


class Model:
    """Atrapa modelu: rozpoznaje pytanie po poleceniu systemowym i pamięta wszystkie wywołania."""

    def __init__(self, szkice=(), wypelnij=None, nowe=None, pary=None, o_temacie=None):
        self.szkice, self.wypelnij, self.nowe, self.pary, self.o_temacie = list(szkice), wypelnij, nowe, pary, o_temacie
        self.wolane = []

    def __call__(self, system, user):
        rodzaj = ("wypelnij" if system.startswith("Budujesz główny temat") else "nowe" if system.startswith("Pilnujesz listy")
                  else "pary" if system.startswith("Porządkujesz")
                  else "o_temacie" if system.startswith("Dostajesz nazwę głównego tematu") else "szkic")
        self.wolane.append((rodzaj, system, user))
        if rodzaj == "szkic":
            odp = self.szkice.pop(0) if self.szkice else {"decyzja": "odrzuc", "powod": "szum"}
            odp = odp(user) if callable(odp) else odp
            return json.dumps({"wyniki": odp if isinstance(odp, list) else [odp]}, ensure_ascii=False)
        if rodzaj == "wypelnij":
            ile = len(re.findall(r"^NOTATKA \d+ ", user, re.M))
            odp = self.wypelnij(user) if self.wypelnij else {"wpisy": [], "nie_na_temat": []}
            assert ile
        elif rodzaj == "nowe":
            odp = self.nowe(user) if self.nowe else {"tagi": []}
        elif rodzaj == "o_temacie":
            odp = self.o_temacie(user) if self.o_temacie else {}
        else:
            odp = self.pary(user) if callable(self.pary) else {}
        return json.dumps(odp, ensure_ascii=False)

    def ile(self, rodzaj):
        return sum(r == rodzaj for r, _, _ in self.wolane)


def kompiluj(sk, model):
    return k.Kompilacja(sk, model, rownolegle=1).uruchom()


def zaloz(sk, nazwa="Pamięć i Mózg", aliasy=("pamięć", "skarbiec"), opis="Jak Jarvo pamięta rozmowy.", model=None, **kw):
    w.wiedza({}, "zapisz_szkic", skarbiec=sk.root, stan=sk.stan, args=dict(
        typ="temat", tytul=nazwa, tresc=opis, zrodlo="rozmowa z właścicielem", agent="jarvo", tagi=list(aliasy), **kw))
    return kompiluj(sk, model or Model())


def sekcja(sk, temat, tytul):
    tresc = (sk.root / f"{temat}.md").read_text(encoding="utf-8")
    if f"## {tytul}\n" not in tresc:          # pustej sekcji nie ma w notatce
        return []
    return [x for x in tresc.split(f"## {tytul}\n", 1)[1].split("\n## ", 1)[0].splitlines() if x.startswith("- ")]


def notatki(sk):
    pliki = (p.relative_to(sk.root) for p in sk.root.rglob("*.md"))
    return {p.with_suffix("").as_posix() for p in pliki
            if len(p.parts) > 1 and p.parts[0] not in ("skrzynka", "zrodla") and not p.name.startswith("_")}


def dostawca(sk, monkeypatch, sesja="nowa", kontekst="subagent"):
    profil = sk.root.parents[1] / "profiles" / "jarvo"
    profil.mkdir(parents=True, exist_ok=True)
    monkeypatch.setenv("HERMES_HOME", str(profil))
    p = pl.SkarbiecProvider()
    p.initialize(sesja, hermes_home=str(profil), agent_context=kontekst, platform="cli")
    return p


def przypomnienie(sk, monkeypatch, pytanie, sesja="nowa"):
    p = dostawca(sk, monkeypatch, sesja)
    try:
        p.system_prompt_block()
        return p.prefetch(pytanie)
    finally:
        p.shutdown()


ROZMOWA = """## Decyzje
- Właściciel postanowił, że wyciąg z rozmowy powstaje po 5 minutach ciszy: „ma być po pięciu minutach”.

## Fakty
- Trafność przypomnień wynosi 72 z 91 pytań.
- Kopia skarbca trafia na dysk zewnętrzny co 6 godzin.

## Pliki
- /tmp/raport.md · raport"""


def test_caly_obieg_rozmowa_temat_nastepna_rozmowa(sk, monkeypatch):
    zaloz(sk)
    przed = notatki(sk)
    assert "tematy/pamięć i mózg" in przed
    szkic(sk, "rozmowa", "Pamięć Jarva i wyciągi", ROZMOWA, zrodlo="rozmowa 2026-10-20 panel", agent="jarvo")
    m = Model([{"decyzja": "temat", "sciezka": "tematy/pamięć i mózg", "wpisy": [
        {"sekcja": "decyzja", "tekst": "Wyciąg z rozmowy powstaje po 5 minutach ciszy.", "cytat": "ma być po pięciu minutach"},
        {"sekcja": "stan", "tekst": "Trafność przypomnień wynosi 72 z 91 pytań."}]}])
    r = kompiluj(sk, m)
    # rozmowa o temacie nie zostawia luźnej notatki, a model dostał listę tematów
    assert notatki(sk) == przed and r["wpisy_tematow"] == 2 and r["nowe"] == 0
    assert "tematy/pamięć i mózg" in m.wolane[0][2] and "GŁÓWNE TEMATY" in m.wolane[0][1]
    assert sekcja(sk, "tematy/pamięć i mózg", "Decyzje właściciela") == [
        "- 2026-10-20 · Wyciąg z rozmowy powstaje po 5 minutach ciszy. Cytat: „ma być po pięciu minutach”. (źródło: rozmowa 2026-10-20 panel)"]
    # zdanie, którego model nie oddał, kod dopisał dosłownie; lista plików to nie fakt
    dziennik = "\n".join(sekcja(sk, "tematy/pamięć i mózg", "Dziennik"))
    assert "Kopia skarbca trafia na dysk zewnętrzny co 6 godzin." in dziennik and "raport.md" not in dziennik
    # następna rozmowa to wie: temat stoi pierwszy, ze stanem i decyzją
    t = przypomnienie(sk, monkeypatch, "na czym stoimy z pamięcią?")
    assert t.startswith("## Główny temat: Pamięć i Mózg (całość: wiedza_czytaj `tematy/pamięć i mózg`)\nTrafność przypomnień wynosi 72 z 91 pytań.\nStan teraz:\n")
    assert "72 z 91" in t and "po 5 minutach ciszy" in t
    assert "Główny temat" not in przypomnienie(sk, monkeypatch, "jaka jutro pogoda", "druga")


def test_nowsza_decyzja_wygrywa_a_stara_zostaje_w_dzienniku(sk):
    zaloz(sk)
    t = "tematy/pamięć i mózg"
    szkic(sk, "decyzja", "Wyciąg po 10 minutach", "Wyciąg powstaje po 10 minutach ciszy.", zrodlo="rozmowa 1", agent="jarvo")
    kompiluj(sk, Model([{"decyzja": "temat", "sciezka": t, "wpisy": [
        {"sekcja": "decyzja", "tekst": "Wyciąg powstaje po 10 minutach ciszy."}]}]))
    szkic(sk, "decyzja", "Wyciąg po 5 minutach", "Wyciąg powstaje po 5 minutach ciszy.", zrodlo="rozmowa 2", agent="jarvo")

    def nowsza(user):
        nr = re.search(r"\[([0-9a-f]{6})\] 2026-10-20 · Wyciąg powstaje po 10 minut", user)[1]
        return {"decyzja": "temat", "sciezka": t, "wpisy": [
            {"sekcja": "decyzja", "tekst": "Wyciąg powstaje po 5 minutach ciszy.", "zastepuje": [nr]}]}
    kompiluj(sk, Model([nowsza]))
    decyzje = sekcja(sk, t, "Decyzje właściciela")
    assert len(decyzje) == 1 and "po 5 minutach" in decyzje[0] and "zastępuje wpis z 2026-10-20, jest w Dzienniku" in decyzje[0]
    assert "Nieaktualne, było w „Decyzje właściciela”: 2026-10-20 · Wyciąg powstaje po 10 minutach ciszy." in sekcja(sk, t, "Dziennik")[0]
    # wpis innej sekcji nie rusza decyzji właściciela, a wymyślona liczba nie wchodzi
    szkic(sk, "fakt", "Wyciąg do pamięci", "Wyciąg trwa 40 sekund na jednym rdzeniu serwera.", zrodlo="rozmowa 3", agent="jarvo")
    kompiluj(sk, Model([lambda u: {"decyzja": "temat", "sciezka": t, "wpisy": [
        {"sekcja": "stan", "tekst": "Wyciąg trwa 99 sekund.", "zastepuje": [re.search(r"\[([0-9a-f]{6})\] 2026-10-20 · Wyciąg powstaje po 5", u)[1]]}]}]))
    assert sekcja(sk, t, "Decyzje właściciela") == decyzje and "99" not in (sk.root / f"{t}.md").read_text(encoding="utf-8")
    assert any("Wyciąg trwa 40 sekund na jednym rdzeniu serwera." in x for x in sekcja(sk, t, "Dziennik"))


def rozmowy_o_ogrodzie(sk, od, ile):
    for i in range(od, od + ile):
        zrodlo = f"zrodla/rozmowy/2026-10-{i + 1:02}-jarvo-s{i:010x}-t1-ogrod"
        notatka(sk, zrodlo, f"Ogród {i}", f"Rozmowa {i}", typ="zrodlo")
        notatka(sk, f"projekty/ogród krok {i}", f"Ogród krok {i}", f"W ogrodzie zrobiony krok numer {i}", typ="fakt", zrodlo=zrodlo,
                tagi=["ogród", "fakt"], utworzono=f"2026-10-{i + 1:02}", zmieniono=f"2026-10-{i + 1:02}")


def test_temat_zaklada_sie_sam_i_drugi_raz_nie_powstaje(sk):
    def nowe(user):
        assert re.search(r"^- ogrod · notatek \d+, dni \d+, rozmów \d+", user, re.M)
        return {"tagi": [{"tag": "ogrod", "decyzja": "nowy", "nazwa": "ogród", "nazwy": ["ogród", "działka"], "opis": "Budowa ogrodu."}]}
    wypelnij = lambda u: {"wpisy": [{"notatka": int(n), "sekcja": "stan", "tekst": t}  # noqa: E731
                                    for n, t in re.findall(r"^NOTATKA (\d+) .*\n(W ogrodzie zrobiony krok numer \d+)", u, re.M)]}
    # poniżej progu kod nawet nie pyta
    rozmowy_o_ogrodzie(sk, 0, 3)
    szkic(sk, "fakt", "Szum", "Szum bez znaczenia dla nikogo.", agent="jarvo")
    m = Model(nowe=nowe, wypelnij=wypelnij)
    assert kompiluj(sk, m)["nowe_tematy"] == 0 and m.ile("nowe") == 0
    rozmowy_o_ogrodzie(sk, 3, 5)
    szkic(sk, "fakt", "Szum 2", "Szum bez znaczenia dla nikogo innego.", agent="jarvo")
    assert kompiluj(sk, m)["nowe_tematy"] == 1 and m.ile("nowe") == 1
    stan = sekcja(sk, "tematy/ogród", "Stan teraz")
    assert "# Ogród\n" in (sk.root / "tematy/ogród.md").read_text(encoding="utf-8")
    assert len(stan) == 5 and all("[[projekty/ogród krok" in x for x in stan) and "2026-10-08" in stan[0]
    # te same notatki i nowe rozmowy: bez drugiego pytania i bez drugiego tematu
    rozmowy_o_ogrodzie(sk, 8, 4)
    szkic(sk, "fakt", "Szum 3", "Szum bez znaczenia dla nikogo trzeciego.", agent="jarvo")
    assert kompiluj(sk, m)["nowe_tematy"] == 0 and m.ile("nowe") == 1
    # ta sama nazwa od właściciela uzupełnia temat, nie zakłada nowego
    zaloz(sk, "Ogród", ["ogród"])
    assert [p.stem for p in (sk.root / "tematy").glob("*.md") if not p.name.startswith("_")] == ["ogród"]


def test_polacz_temat_z_notatka_i_z_tematem(sk):
    zaloz(sk, "Komputer i telefon", ["telefon"])
    sk.zapisz_plik("projekty/phone use od a do z", w.sklej(
        {"typ": "projekt", "tagi": [], "utworzono": "2026-10-01", "zmieniono": "2026-10-02", "status": "aktualna", "sekcje": True, "zrodlo": "raport"},
        "# Phone use od A do Z\n\n**Wszystko o telefonie.**\n\n## Stan dziś\n\nKrok trwa 6,6 s.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n"
        "## Powiązane\n- hub: [[projekty/_hub-projekty]]\n"))
    notatka(sk, "pojecia/klikanie", "Klikanie", "Klikanie jest wolne", linki=["projekty/phone use od a do z"])
    zaloz(sk, "Komputer i telefon", (), polacz_z="projekty/phone use od a do z")
    tresc = (sk.root / "tematy/komputer i telefon.md").read_text(encoding="utf-8")
    assert "## Stan dziś\n\nKrok trwa 6,6 s.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n" in tresc
    assert (sk.root / "archiwum/projekty/phone use od a do z.md").exists() and not (sk.root / "projekty/phone use od a do z.md").exists()
    assert "[[tematy/komputer i telefon" in (sk.root / "pojecia/klikanie.md").read_text(encoding="utf-8")
    zaloz(sk, "Tablet", ["tablet"])
    zaloz(sk, "Komputer i telefon", (), polacz_z="Tablet")
    assert not (sk.root / "tematy/tablet.md").exists() and (sk.root / "archiwum/tematy/tablet.md").exists()
    assert "tablet" in (sk.root / "tematy/komputer i telefon.md").read_text(encoding="utf-8").split("---")[1].lower()


def test_pelna_sekcja_oddaje_najstarsze_linie_do_dziennika_miesiaca(sk):
    zaloz(sk)
    t = "tematy/pamięć i mózg"
    zdania = [f"Pomiar {i} skarbca dał {1000 + i} trafień w próbie {i}." for i in range(130)]
    for a in range(0, 130, 65):
        szkic(sk, "fakt", f"Pomiary {a}", " ".join(zdania[a:a + 65]), zrodlo=f"rozmowa {a}", agent="jarvo")
        kompiluj(sk, Model([{"decyzja": "temat", "sciezka": t, "wpisy": [{"sekcja": "stan", "tekst": z} for z in zdania[a:a + 65]]}]))
    assert len(sekcja(sk, t, "Stan teraz")) == 5 and len(sekcja(sk, t, "Dziennik")) == 60
    calosc = "".join(p.read_text(encoding="utf-8") for p in (sk.root / "tematy").rglob("*.md"))
    assert [z for z in zdania if z not in calosc] == []
    assert "[[tematy/dziennik/pamięć i mózg 2026-10]]" in (sk.root / f"{t}.md").read_text(encoding="utf-8")


def test_stan_ma_piec_linii_a_zdanie_w_skrocie_mowi_na_czym_stoimy(sk, monkeypatch):
    """„Stan teraz” czyta się w 10 sekund; „W skrócie” pisze się od nowa z każdą zmianą, a liczba spoza tematu go nie zmieni;
    linia, której od miesiąca nic nie potwierdziło, schodzi do Dziennika bez żadnego szkicu o temacie."""
    zaloz(sk)
    t = "tematy/pamięć i mózg"
    p = sk.root / f"{t}.md"
    zdania = [f"Moduł {x} skarbca działa na porcie {8000 + i}." for i, x in enumerate("abcdefgh")]
    odp = {"decyzja": "temat", "sciezka": t, "wpisy": [{"sekcja": "stan", "tekst": z} for z in zdania]}
    skrot = "Osiem modułów działa na portach od 8000."
    szkic(sk, "fakt", "Moduły skarbca", " ".join(zdania), zrodlo="rozmowa", agent="jarvo")
    kompiluj(sk, Model([odp], pary=lambda u: {"stan": re.findall(r"^\[([0-9a-f]{6})\]", u, re.M)[:9], "skrot": skrot}))
    stan, dziennik = sekcja(sk, t, "Stan teraz"), "\n".join(sekcja(sk, t, "Dziennik"))
    assert len(stan) == 5 and [z for z in zdania if z not in "\n".join(stan) + dziennik] == []
    assert f"\n**{skrot}**\n" in p.read_text(encoding="utf-8") and "opis: Jak Jarvo pamięta rozmowy." in p.read_text(encoding="utf-8")
    szkic(sk, "fakt", "Moduł z skarbca", "Moduł z skarbca działa od rana.", zrodlo="rozmowa 2", agent="jarvo")
    kompiluj(sk, Model([{**odp, "wpisy": [{"sekcja": "stan", "tekst": "Moduł z skarbca działa od rana."}]}],
                       pary=lambda u: {"stan": re.findall(r"^\[([0-9a-f]{6})\]", u, re.M)[:1], "skrot": "Działa 77 modułów."}))
    assert "77" not in p.read_text(encoding="utf-8") and "**Moduł z skarbca działa od rana.**" in p.read_text(encoding="utf-8")
    monkeypatch.setenv("WIEDZA_DZIS", "2026-12-01")
    szkic(sk, "fakt", "Szum", "Szum bez znaczenia dla nikogo.", agent="jarvo")
    kompiluj(sk, Model())
    assert sekcja(sk, t, "Stan teraz") == [] and "Moduł z skarbca działa od rana." in "\n".join(sekcja(sk, t, "Dziennik"))


def test_do_tematu_wchodza_tylko_zdania_o_nim(sk):
    """Rozmowa zahaczyła o pamięć, ale jedno zdanie jest o czym innym: temat go nie dostaje, a fakt nie ginie."""
    zaloz(sk)
    t = "tematy/pamięć i mózg"
    o_tym, obce = "Skarbiec ma 1144 notatki.", "Spotkanie w kawiarni jest 27 grudnia o 8:30."
    szkic(sk, "rozmowa", "Skarbiec i spotkanie", f"## Fakty\n- {o_tym}\n- {obce}\n", zrodlo="rozmowa 5", agent="jarvo")
    kompiluj(sk, Model([{"decyzja": "temat", "sciezka": t, "wpisy": [{"sekcja": "stan", "tekst": o_tym}, {"sekcja": "dziennik", "tekst": obce}]}],
                       o_temacie=lambda u: {"tak": [int(n) for n in re.findall(r"^\[(\d+)\] Skarbiec", u, re.M)]}))
    assert o_tym in "\n".join(sekcja(sk, t, "Stan teraz")) and obce not in (sk.root / f"{t}.md").read_text(encoding="utf-8")
    assert obce in (sk.root / "rozmowy/skarbiec i spotkanie.md").read_text(encoding="utf-8")


def test_licznik_w_statusie_i_temat_ktory_stoi(sk):
    zaloz(sk)
    for i in range(3):
        szkic(sk, "rozmowa", f"Rozmowa o pamięci {i}", f"## Fakty\n- Sprawa numer {i} pamięci bez decyzji i bez wpisu.", zrodlo=f"rozmowa {i}", agent="jarvo")
        kompiluj(sk, Model([{"decyzja": "nowa", "typ": "fakt", "sciezka": f"pojecia/{'abc'[i] * 5}", "tytul": "abc"[i] * 5,
                             "streszczenie": "Luźna.", "tresc": f"Sprawa numer {i} pamięci bez decyzji i bez wpisu."}]))
    s = w._sk("licznik_tematow", sk=sk)
    assert s == {"ile": 1, "wpisy_doba": 0, "luzem_doba": 3, "nowe_doba": 1, "dopisane_kodem_doba": 0,
                 "stoja": [{"temat": "tematy/pamięć i mózg", "rozmow_bez_wpisu": 3}]}
    szkic(sk, "fakt", "Pamięć", "Pamięć ma 1 temat.", zrodlo="rozmowa 9", agent="jarvo")
    kompiluj(sk, Model([{"decyzja": "temat", "sciezka": "tematy/pamięć i mózg", "wpisy": [{"sekcja": "stan", "tekst": "Pamięć ma 1 temat."}]}]))
    s = w._sk("licznik_tematow", sk=sk)
    assert s["stoja"] == [] and s["wpisy_doba"] == 1


def test_swieza_instalacja_bez_cudzych_tematow_a_aktualizacja_ich_nie_rusza(sk, tmp_path):
    assert [p.name for p in (sk.root / "tematy").glob("*.md")] == ["_hub-tematy.md"]
    zaloz(sk)
    p = sk.root / "tematy/pamięć i mózg.md"
    przed = p.read_bytes()
    stan = (sk.root / ".tematy.json").read_bytes()
    _w_main(["--skarbiec", str(sk.root), "--stan", str(sk.stan), "zasiej", "--fleet", str(tmp_path / "fleet.json")])
    assert p.read_bytes() == przed and (sk.root / ".tematy.json").read_bytes() == stan


def test_drugi_krok_szukania_znajduje_w_surowej_rozmowie(sk, monkeypatch):
    """Rzecz, której nie ma w żadnej notatce: `dokladnie` przegląda surowe zapisy wzorami modelu i oddaje odpowiedź ze
    źródłem; bez `dokladnie` model nie jest wołany, a agent marki nie dostaje drugiego kroku."""
    surowa = sk.root / "zrodla" / "rozmowy" / "2026-10-19-jarvo-karta.md"
    surowa.parent.mkdir(parents=True, exist_ok=True)
    surowa.write_text("# Rozmowa\nKarta wirtualna kosztuje 10 USD jednorazowo, doładowania osobno 5%.\n", encoding="utf-8")
    pytania = []

    def model(system, user, tokeny, szybko):
        assert szybko
        pytania.append(user)
        if len(pytania) == 1:
            return json.dumps({"szukaj": [{"wzor": "10 (usd|dolar)", "gdzie": "zrodla/"}], "czytaj": []})
        assert "zrodla/rozmowy/2026-10-19-jarvo-karta" in user and "jednorazowo" in user
        return json.dumps({"odpowiedz": "Tak, 10 USD to opłata jednorazowa.", "zrodla": ["zrodla/rozmowy/2026-10-19-jarvo-karta", "zmyślone/x"]})
    monkeypatch.setitem(pl._HERMES, "model", model)
    p = dostawca(sk, monkeypatch)
    assert "wyniki" in json.loads(p.handle_tool_call("wiedza_szukaj", {"zapytanie": "czy 10 dolarów to jednorazowo"})) and pytania == []
    w = json.loads(p.handle_tool_call("wiedza_szukaj", {"zapytanie": "czy 10 dolarów to jednorazowo", "dokladnie": True}))
    assert w["odpowiedz"].startswith("Tak, 10 USD") and w["zrodla"] == ["zrodla/rozmowy/2026-10-19-jarvo-karta"] and w["tury"] == 2


def test_decyzja_w_temacie_tylko_ze_slow_wlasciciela(sk):
    """Wpis „decyzja” bez słów właściciela idzie do Dziennika, wpis z cytatem spoza szkicu przepada, a jego fakt kod dopisuje
    dosłownie ze szkicu: nic nie ginie i nic nie udaje decyzji właściciela."""
    zaloz(sk)
    szkic(sk, "rozmowa", "Pamięć Jarva", "## Decyzje\n- Wyciąg po 5 minutach ciszy. | cytat: „robimy po pieciu minutach”\n"
          "## Fakty\n- Pamięć warto przenieść do bazy grafowej (słowa agenta)\n- Skarbiec pamięci ma dziś 1100 krótkich notatek.",
          zrodlo="rozmowa 2026-10-20", agent="jarvo")
    kompiluj(sk, Model([{"decyzja": "temat", "sciezka": "tematy/pamięć i mózg", "wpisy": [
        {"sekcja": "decyzja", "tekst": "Wyciąg powstaje po 5 minutach ciszy.", "cytat": "Robimy po pięciu minutach."},
        {"sekcja": "decyzja", "tekst": "Pamięć przechodzi do bazy grafowej.", "cytat": "przenieść do bazy grafowej"},
        {"sekcja": "stan", "tekst": "Notatek jest 1100 i wystarczy.", "cytat": "tysiąc sto notatek wystarczy"}]}]))
    t = "tematy/pamięć i mózg"
    decyzja, = sekcja(sk, t, "Decyzje właściciela")
    dziennik = "\n".join(sekcja(sk, t, "Dziennik"))
    assert "po 5 minutach" in decyzja and "bazy grafowej" in dziennik
    assert "wystarczy" not in (sk.root / f"{t}.md").read_text(encoding="utf-8") and "1100 krótkich notatek" in dziennik


def test_spis_tematow_w_stalym_bloku(sk, monkeypatch):
    """Każda sesja zna główne tematy: nazwa, zdanie „W skrócie” i ścieżka, w stałej kolejności i do 2000 znaków, także przy wielu."""
    zaloz(sk)
    zaloz(sk, "Ogród", ("ogród",), "Budowa ogrodu za domem.")

    def spis():
        p = dostawca(sk, monkeypatch)
        try:
            blok = p.system_prompt_block()
        finally:
            p.shutdown()
        return blok.split("## Główne tematy właściciela", 1)[1] if "## Główne tematy właściciela" in blok else ""

    linie = [x for x in spis().splitlines() if x.startswith("- ")]
    assert [re.search(r"`(.+?)`", x)[1] for x in linie] == ["tematy/ogród", "tematy/pamięć i mózg"]
    assert "Budowa ogrodu za domem" in linie[0] and spis() == spis()
    for i in range(24):
        notatka(sk, f"tematy/wątek {i:02}", f"Wątek {i:02}", "Zdanie o tym, na czym stoimy. " * 12, typ="temat")
    pelny = spis()
    assert len(pelny) < 2000 and all(f"`tematy/wątek {i:02}`" in pelny for i in range(24)) and "`tematy/ogród`" in pelny


def test_dawny_stan_nie_wraca_ze_starszej_notatki_a_pusty_temat_nie_zmysla(sk):
    """Stan zastąpiony nowszym siedzi w Dzienniku: ta sama treść ze starszej rozmowy już nie wchodzi, a właściciel może do niej
    wrócić nową rozmową. Temat założony na prośbę, bez wpisów, zostaje przy swoim opisie."""
    t = "tematy/pamięć i mózg"
    zmysla = Model(pary=lambda u: {"skrot": "Prawie wszystko zrobione."})
    zaloz(sk, model=zmysla)
    assert zmysla.ile("pary") == 0 and "Prawie wszystko" not in (sk.root / f"{t}.md").read_text(encoding="utf-8")

    def wpis(dzien, tekst, zastepuje=""):
        szkic(sk, "decyzja", f"Port skarbca {dzien}", tekst, zrodlo=f"rozmowa 2026-10-{dzien} panel", agent="jarvo")
        kompiluj(sk, Model([lambda u: {"decyzja": "temat", "sciezka": t, "wpisy": [{"sekcja": "decyzja", "tekst": tekst, "zastepuje":
                 re.findall(rf"\[([0-9a-f]{{6}})\] \S+ · {zastepuje}", u) if zastepuje else []}]}]))
        return [x.split(" · ")[1].split(" (")[0] for x in sekcja(sk, t, "Decyzje właściciela")]
    stary, nowy = "Skarbiec pamięci działa na porcie 8001.", "Skarbiec pamięci działa na porcie 9002."
    assert wpis(12, stary) == [stary] and wpis(14, nowy, "Skarbiec pamięci") == [nowy]
    assert wpis(13, stary) == [nowy] and wpis(16, stary, "Skarbiec pamięci") == [stary]


def ustaw_jezyk(sk, jezyk):
    sk.zapisz_plik("user/USER.md", f"# USER\n\n- Imię / jak się zwracać: Emma\n- Język: {ANGIELSKI if jezyk == 'en' else 'polski'}\n")


@pytest.mark.parametrize("jezyk", ["pl", "en"])
def test_temat_w_jezyku_wlasciciela(sk, monkeypatch, jezyk):
    """Nagłówki, dopiski kodu, polecenia dla modelu, przypomnienie i strona „Główne tematy” są w języku z USER.md. Po zmianie
    języka temat czyta się dalej, a następny wpis nazywa wszystkie sekcje na nowo i żadnej nie podwaja."""
    en = jezyk == "en"
    ustaw_jezyk(sk, jezyk)
    zaloz(sk, "Kitchen renovation", ["kitchen", "worktop"], "Rebuilding the kitchen at home.")
    t = "tematy/kitchen renovation"
    klucze = ["stan", "decyzja", "plan", "nauka", "link", "pytanie", "dziennik"]
    zdania = [f"The {x} costs 4{i}00 pounds at the kitchen showroom." for i, x in enumerate(
        ["oven", "worktop", "sink", "floor", "catalogue", "extractor", "delivery"])]
    szkic(sk, "decyzja", "Kitchen costs", " ".join(zdania), zrodlo="conversation 2026-10-20 panel", agent="jarvo")
    m = Model([{"decyzja": "temat", "sciezka": t, "wpisy": [{"sekcja": s, "tekst": z} for s, z in zip(klucze, zdania)]}])
    kompiluj(sk, m)

    def naglowki():
        return [x for x in re.findall(r"^## (.+)$", (sk.root / f"{t}.md").read_text(encoding="utf-8"), re.M) if x != "Powiązane"]
    assert naglowki() == SEKCJE[jezyk]
    assert all(("= Now," in u) == en for r, _, u in m.wolane if r == "szkic")
    assert all(("= Now," in s) == en for r, s, _ in m.wolane if r != "szkic")
    hub = (sk.root / "tematy/_hub-tematy.md").read_text(encoding="utf-8")
    assert ("# Main topics\n" in hub) == en and ("Najważniejsze wątki" in hub) != en

    # nowa decyzja zastępuje starą: oba dopiski w języku właściciela
    szkic(sk, "decyzja", "Kitchen worktop", "The kitchen worktop will be oak instead.", zrodlo="conversation 2 panel", agent="jarvo")
    kompiluj(sk, Model([lambda u: {"decyzja": "temat", "sciezka": t, "wpisy": [
        {"sekcja": "decyzja", "tekst": "The kitchen worktop will be oak instead.",
         "zastepuje": re.findall(r"\[([0-9a-f]{6})\] \S+ · The worktop", u)}]}]))
    decyzja, = sekcja(sk, t, SEKCJE[jezyk][1])
    dopisek, stara, zrodlo = (("replaces the entry from 2026-10-20, now in the Log", "No longer current, was in “Decisions”: ", "(source: ")
                              if en else ("zastępuje wpis z 2026-10-20, jest w Dzienniku", "Nieaktualne, było w „Decyzje właściciela”: ", "(źródło: "))
    assert dopisek in decyzja and zrodlo in decyzja and stara in "\n".join(sekcja(sk, t, SEKCJE[jezyk][6]))
    p = przypomnienie(sk, monkeypatch, "what did we decide about the kitchen worktop?")
    assert p.startswith("## Main topic: Kitchen renovation (full note: " if en else "## Główny temat: Kitchen renovation (całość: ")
    assert f"\n{SEKCJE[jezyk][1]}:\n" in p and "oak instead" in p and "(source" not in p

    # szkice i pytania do skarbca agent też pisze w jego języku
    prov = dostawca(sk, monkeypatch, "narzedzia")
    opisy = {n["name"]: json.dumps(n, ensure_ascii=False) for n in prov.get_tool_schemas()}
    prov.shutdown()
    assert ("in English" in opisy["wiedza_zapisz"]) == en and ("po polsku, kilka słów" in opisy["wiedza_szukaj"]) != en

    # właściciel zmienia język: te same linie, nowe nagłówki
    inny = "pl" if en else "en"
    ustaw_jezyk(sk, inny)
    assert "oak instead" in przypomnienie(sk, monkeypatch, "kitchen worktop", "po zmianie")
    szkic(sk, "fakt", "Kitchen sink", "The kitchen sink arrives on 28 October.", zrodlo="conversation 3 panel", agent="jarvo")
    kompiluj(sk, Model([{"decyzja": "temat", "sciezka": t, "wpisy": [
        {"sekcja": "plan", "tekst": "The kitchen sink arrives on 28 October."}]}]))
    assert naglowki() == SEKCJE[inny] and sekcja(sk, t, SEKCJE[inny][1]) == [decyzja] and len(sekcja(sk, t, "Plan")) == 2


@pytest.mark.parametrize("jezyk, tag, nazwa, odmiana", [("pl", "ogród", "Ogród", "ogrodzie"), ("en", "app", "App", "apps")])
def test_szum_i_odmiana_w_obu_jezykach(sk, monkeypatch, jezyk, tag, nazwa, odmiana):
    """Tag, który jest rodzajem notatki, nigdy nie zakłada tematu; odmieniona nazwa w pytaniu i tak trafia w temat."""
    ustaw_jezyk(sk, jezyk)
    for i in range(8):
        notatka(sk, f"projekty/{tag} {i}", f"{nazwa} {i}", f"Step {i} is done at {i + 7} o'clock", typ="fakt", tagi=[tag, "decision", "conversation"],
                zrodlo=f"conversation {i} panel", utworzono=f"2026-10-{i + 1:02}", zmieniono=f"2026-10-{i + 1:02}")
    szkic(sk, "fakt", "Szum", "Szum bez znaczenia dla nikogo.", agent="jarvo")

    def nowe(user):
        tagi = re.findall(r"^- (\S+) · notatek 8, dni 8, rozmów 8", user, re.M)
        assert len(tagi) == 1, user                      # „decision” i „conversation” kod odrzucił sam
        return {"tagi": [{"tag": tagi[0], "decyzja": "nowy", "nazwa": tag, "nazwy": [tag], "opis": f"{nazwa}."}]}
    kompiluj(sk, Model(nowe=nowe, wypelnij=lambda u: {"wpisy": [
        {"notatka": int(n), "sekcja": "stan", "tekst": x} for n, x in re.findall(r"^NOTATKA (\d+) .*\n(Step \d+ is done at \d+ o'clock)", u, re.M)]}))
    tresc = (sk.root / f"tematy/{tag}.md").read_text(encoding="utf-8")
    assert f"## {SEKCJE[jezyk][0]}\n" in tresc and ("8 conversations" in tresc) == (jezyk == "en")
    assert f": {nazwa} (" in przypomnienie(sk, monkeypatch, f"co w {odmiana}" if jezyk == "pl" else f"any news on the {odmiana}?").splitlines()[0]


def powiedz(sk, monkeypatch, tytul, slowa, tresc):
    """Tura właściciela: agent zgłasza temat narzędziem, a jego dosłowną wiadomość dokłada kod."""
    p = dostawca(sk, monkeypatch, "rozmowa", "primary")
    try:
        p.on_turn_start(1, slowa)
        r = json.loads(p.handle_tool_call("wiedza_zapisz", {"typ": "temat", "tytul": tytul, "tresc": tresc, "zrodlo": "conversation 2026-10-20",
                                                            "tagi": []}))
    finally:
        p.shutdown()
    return sk.root / f"{r['szkic']}.md"


ZMIANY = {
    "pl": ("Torty urodzinowe", "Zamówienia tortów urodzinowych.", [
        ("zróbmy temat torty urodzinowe, zamówienie minimum 3 dni wcześniej", "Tort zamawia się minimum 3 dni wcześniej.", "zamówienie minimum 3 dni wcześniej"),
        ("jednak 5 dni wcześniej, nie 3, i bierzemy 30% zaliczki", "Tort zamawia się 5 dni wcześniej, z zaliczką 30%.", "jednak 5 dni wcześniej"),
        ("dobra, przed świętami 7 dni wcześniej", "Przed świętami tort zamawia się 7 dni wcześniej.", "7 dni wcześniej")]),
    "en": ("Birthday cakes", "Birthday cake orders.", [
        ("make a main topic birthday cakes, orders need 3 days notice", "Birthday cakes need 3 days notice.", "orders need 3 days notice"),
        ("change of plan, birthday cakes need 5 days notice now, not 3. and we take 30% deposit", "Birthday cakes need 5 days notice and a 30% deposit.", "birthday cakes need 5 days notice now, not 3"),
        ("ok before christmas make it 7 days notice", "Before Christmas birthday cakes need 7 days notice.", "make it 7 days notice")])}


@pytest.mark.parametrize("jezyk", ["pl", "en"])
@pytest.mark.parametrize("cytat_modelu", ["właściciela", "agenta", "strzęp"])
def test_decyzja_zmiana_i_druga_zmiana_w_temacie(sk, monkeypatch, jezyk, cytat_modelu):
    """Prośba o temat niesie decyzję, a kolejne wiadomości ją zmieniają: w „Decyzjach” stoi zawsze ostatnia, z jego słowami,
    każda poprzednia jest w Dzienniku. Cytat z opisu agenta albo strzęp powtarzający wpis kod zamienia na zdanie właściciela, a „W skrócie”
    nie podaje zastąpionej liczby, także gdy model go nie napisał."""
    ustaw_jezyk(sk, jezyk)
    tytul, opis, kroki = ZMIANY[jezyk]
    t, sekcje = f"tematy/{tytul.lower()}", SEKCJE[jezyk]
    for i, (slowa, tekst, cytat) in enumerate(kroki):
        plik = powiedz(sk, monkeypatch, tytul, slowa, f"{opis if i == 0 else ''} {tekst}")

        def wynik(user):
            assert slowa in user and f"TEN SZKIC właściciel sam skierował do tematu {t}" in user
            stare = re.findall(r"\[([0-9a-f]{6})\] 2026-10-20 · ", user.split("TERAZ W TEMACIE", 1)[1]) if i else []
            return {"decyzja": "temat", "sciezka": t, "opis": opis, "bez_faktu": [], "wpisy": [
                {"sekcja": "decyzja", "tekst": tekst, "zastepuje": stare,
                 "cytat": {"właściciela": cytat, "agenta": tekst, "strzęp": re.search(r"\d \w+ \w+", tekst)[0]}[cytat_modelu]}]}
        r = kompiluj(sk, Model([wynik]))
        assert r["wpisy_tematow"] == 1 and (plik.parent / "zrobione" / plik.name).exists(), r["wpisy"]
        decyzja, = sekcja(sk, t, sekcje[1])
        assert tekst in decyzja and cytat in decyzja.split(tekst, 1)[1]
        dziennik = "\n".join(sekcja(sk, t, sekcje[6]))
        assert [k[1] for k in kroki[:i] if k[1] not in dziennik] == [] and tekst not in dziennik
        skrot, = re.findall(r"^\*\*(.+)\*\*$", (sk.root / f"{t}.md").read_text(encoding="utf-8"), re.M)
        assert skrot == tekst
    tresc = (sk.root / f"{t}.md").read_text(encoding="utf-8")
    assert f"opis: {opis}" in tresc                                                # opis bez terminu, który się zmienił
    p = przypomnienie(sk, monkeypatch, tytul)
    assert kroki[2][1] in p


@pytest.mark.parametrize("jezyk", ["pl", "en"])
@pytest.mark.parametrize("odpowiedz", ["odrzuc", "pusto", "bez json"])
def test_zmiana_ktorej_model_nie_przypisal_wchodzi_do_decyzji(sk, monkeypatch, jezyk, odpowiedz):
    """Model odrzuca szkic, oddaje pusty wynik albo wcale: ustalenie właściciela i tak stoi w temacie, z datą i jego słowami."""
    ustaw_jezyk(sk, jezyk)
    tytul, opis, kroki = ZMIANY[jezyk]
    zaloz(sk, tytul, [], opis)
    p = powiedz(sk, monkeypatch, tytul, kroki[1][0], kroki[1][1])
    wyniki = {"odrzuc": {"decyzja": "odrzuc", "powod": "duplikat"}, "pusto": {"decyzja": "temat", "sciezka": "tematy/nie ma takiego", "wpisy": []}}
    for _ in range(1 if odpowiedz in wyniki else k.LIMIT_PROB):
        kompiluj(sk, Model([wyniki[odpowiedz]]) if odpowiedz in wyniki else lambda s, u: "to nie json")
    linia, = [x for x in sekcja(sk, f"tematy/{tytul.lower()}", SEKCJE[jezyk][1]) if "30%" in x]
    assert linia.startswith(f"- {DZIS} · {kroki[1][1]}") and kroki[1][2] in linia and (p.parent / "zrobione" / p.name).exists()


@pytest.mark.parametrize("jezyk", ["pl", "en"])
@pytest.mark.parametrize("odpowiedz", ["dziennik", "nagłówek", "obca nazwa", "sama treść", "bez wpisów", "odrzuc"])
def test_pierwsza_decyzja_stoi_w_decyzjach_bez_wzgledu_na_wynik_modelu(sk, monkeypatch, jezyk, odpowiedz):
    """Właściciel zakłada temat i od razu coś postanawia: to jego decyzja z cytatem, choćby model nazwał ją zdarzeniem, podał
    sekcję po angielsku albo nic nie oddał. Drugi szkic o tym samym nie tworzy drugiej linii, a zdanie o temacie nie jest decyzją."""
    ustaw_jezyk(sk, jezyk)
    tytul, opis, tekst, slowa, cytat = {
        "pl": ("Torty weselne", "Zasady zamawiania tortów.", "Torty weselne przyjmujemy tylko z 14 dniami wyprzedzenia i zaliczką 30%.",
               "załóż główny temat Torty weselne. ustalamy, że torty weselne bierzemy z 14 dniami wyprzedzenia i zaliczką 30%", "zaliczką 30%”"),
        "en": ("Birthday cakes", "Birthday cake ordering policy.", "Birthday cakes are accepted only with 3 days notice and a 30% deposit.",
               "create a main topic Birthday cakes. we decided: from now on birthday cakes only with 3 days notice and a deposit of 30%", "deposit of 30%”")}[jezyk]
    t, w = f"tematy/{tytul.lower()}", {"decyzja": "temat", "sciezka": f"tematy/{tytul.lower()}"}
    for _ in range(2):
        powiedz(sk, monkeypatch, tytul, slowa, f"{opis} {tekst}")
        kompiluj(sk, Model([{
            "dziennik": {**w, "wpisy": [{"sekcja": "dziennik", "tekst": tekst, "cytat": tekst}]},
            "nagłówek": {**w, "wpisy": [{"sekcja": SEKCJE[jezyk][1], "tekst": tekst, "cytat": slowa.split(". ")[1]}]},
            "obca nazwa": {**w, "wpisy": [{"sekcja": "rule", "tekst": tekst, "cytat": tekst}]},
            "sama treść": {**w, "tresc": tekst}, "bez wpisów": {**w, "wpisy": []}, "odrzuc": {"decyzja": "odrzuc", "powod": "szum"}}[odpowiedz]]))
    decyzja, = sekcja(sk, t, SEKCJE[jezyk][1])
    assert tekst in decyzja and cytat in decyzja and opis not in decyzja
    assert [x for x in sekcja(sk, t, SEKCJE[jezyk][6]) if tekst in x] == []


def test_szkic_bez_sladu_w_skarbcu_nie_jest_zrobiony(sk):
    """Odrzucony szkic, którego faktów nie ma nigdzie, zostaje w `odrzucone/` (nikt go nie kasuje); powtórka idzie do `zrobione/`."""
    zaloz(sk)
    szkic(sk, "fakt", "Pamięć", "Skarbiec pamięci ma 1100 notatek.", zrodlo="rozmowa 1", agent="jarvo")
    kompiluj(sk, Model([{"decyzja": "temat", "sciezka": "tematy/pamięć i mózg", "wpisy": [{"sekcja": "stan", "tekst": "Skarbiec pamięci ma 1100 notatek."}]}]))
    powtorka = szkic(sk, "fakt", "Pamięć znowu", "Skarbiec pamięci ma 1100 notatek.", zrodlo="rozmowa 2", agent="jarvo")
    nowosc = szkic(sk, "fakt", "Piec", "Piec w piekarni grzeje do 280 stopni.", zrodlo="rozmowa 3", agent="jarvo")
    r = kompiluj(sk, Model())
    gdzie = {s: [d for d in ("zrobione", "odrzucone") if (sk.root / "skrzynka" / d / f"{s.split('/')[1]}.md").exists()] for s in (powtorka, nowosc)}
    assert gdzie == {powtorka: ["zrobione"], nowosc: ["odrzucone"]} and any("odrzucone/" in x for x in r["wpisy"])

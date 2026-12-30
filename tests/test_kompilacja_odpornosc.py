"""Wiedza z rozmów nie ginie: przerwany proces, dwie sesje naraz, awaria i limit dostawcy, nieczytelny plik, szkic bez
śladu w notatkach, krótka wiadomość z faktem, Jarvo po angielsku i raport karty z hasłem. Model jest podstawiony."""
import contextlib
import json
import os
import sqlite3
import subprocess
import sys
import threading
import time
import types

import pytest

from test_kompilacja import REPO, k, model_z, notatka, sk, szkic, w  # noqa: F401
from test_wiedza_plugin import pl, srodowisko  # noqa: F401

FAKT = "Magazyn przenosimy do Opola 14 marca 2027, umowę podpisuje Nowak."


def wynik(**pola):
    return {"wyniki": [{"decyzja": "nowa", "sciezka": "pojecia/x", "typ": "fakt", "tytul": "X", "streszczenie": "x", "tresc": "x",
                        "powod": "test", **pola}]}


def szkice(sk):
    return sorted(p.name for p in (sk.root / "skrzynka").glob("*.md"))


# ---------------------------------------------------------------- dostawca modelu

class Blad(Exception):
    def __init__(self, tekst, status=None):
        super().__init__(tekst)
        if status:
            self.status_code = status


def odpowiedz(tekst):
    return {"choices": [{"message": {"content": tekst}}]}


@pytest.fixture
def dostawcy(monkeypatch):
    """Atrapa Hermesa: `dzialanie[dostawca]` to odpowiedź albo wyjątek, `wolania` to (dostawca, ustawienia)."""
    cfg = {"auxiliary": {"jarvo_wiedza": {"provider": "commandcode", "model": "a", "timeout": 600}},
           "fallback_providers": [{"provider": "numes", "model": "b"}, {"provider": "local-ai", "model": "c"}]}
    dzialanie, wolania = {}, []

    def call_llm(task=None, provider=None, model=None, **kw):
        kto = provider or cfg["auxiliary"][task].get("provider") or cfg["model"]["provider"]
        wolania.append((kto, kw))
        if isinstance(dzialanie[kto], Exception):
            raise dzialanie[kto]
        return odpowiedz(dzialanie[kto])

    klient = types.SimpleNamespace(call_llm=call_llm, aux_progress_hook=contextlib.nullcontext)
    monkeypatch.setitem(sys.modules, "agent.auxiliary_client", klient)
    monkeypatch.setitem(sys.modules, "hermes_cli.config", types.SimpleNamespace(load_config_readonly=lambda: cfg))
    model = k.model_hermes()
    return types.SimpleNamespace(cfg=cfg, dzialanie=dzialanie, wolania=wolania, pytaj=lambda: model("system", "szkic"))


@pytest.mark.parametrize('urwana', [None, {'choices': []}, {'choices': [{'message': {'reasoning_content': 'working'}}]},
                                    {'choices': [{'message': {'content': [{'text': 'wrong format'}]}}]}])
@pytest.mark.parametrize('droga', ['wyciag', 'kompilacja'])
def test_urwana_odpowiedz_przechodzi_na_zapasowego(dostawcy, monkeypatch, urwana, droga):
    from test_wiedza_plugin import pl
    def klient(*, provider=None, **kw):
        if not provider:
            return urwana
        return odpowiedz('Ustalono godzinę dostawy: 12:45')
    monkeypatch.setattr(sys.modules['agent.auxiliary_client'], 'call_llm', klient)
    wynik = pl.wywolaj_model('wyciąg', 'notatka') if droga == 'wyciag' else dostawcy.pytaj()
    assert wynik == 'Ustalono godzinę dostawy: 12:45'


@pytest.mark.parametrize('status,opis', [(400, 'This model does not support reasoning_effort'),
                                         (422, "reasoning_effort: Invalid value: 'off'")])
def test_odmowa_dodanego_pola_nie_gubi_wyniku(dostawcy, monkeypatch, status, opis):
    def klient(*, provider=None, **kw):
        if provider:
            return odpowiedz('inna odpowiedź')
        if 'extra_body' in kw:
            raise Blad(opis, status)
        return odpowiedz('pierwotny dostawca przyjął tekst')
    monkeypatch.setattr(sys.modules['agent.auxiliary_client'], 'call_llm', klient)
    assert dostawcy.pytaj() == 'pierwotny dostawca przyjął tekst'


def test_model_w_tle_nie_mysli_a_po_ciszy_pyta_nastepnego(dostawcy):
    d = dostawcy
    d.dzialanie.update({"commandcode": TimeoutError("request timed out"), "numes": "", "local-ai": "z komputera"})
    assert d.pytaj() == "z komputera"
    assert [(kto, kw["extra_body"]["reasoning_effort"], kw.get("timeout")) for kto, kw in d.wolania] == [
        ("commandcode", "off", w.CISZA_DOSTAWCY_S), ("numes", "none", w.CISZA_DOSTAWCY_S), ("local-ai", "none", None)]
    # zmieniony dostawca i wysiłek właściciela działają od następnego pytania, bez restartu; jedyny dostawca ma czas zadania
    d.wolania.clear()
    d.cfg["auxiliary"]["jarvo_wiedza"] = {"provider": "nowy", "model": "z", "reasoning_effort": "high"}
    d.cfg["fallback_providers"] = []
    d.dzialanie["nowy"] = "od nowego"
    assert d.pytaj() == "od nowego"
    (kto, kw), = d.wolania
    assert kto == "nowy" and "extra_body" not in kw and "timeout" not in kw
    assert kw["messages"] == [{"role": "system", "content": "system"}, {"role": "user", "content": "szkic"}]


@pytest.mark.parametrize("provider,wysilek", [("commandcode", "off"), ("ollama", "none")])
def test_tlo_dziedziczy_dostawce_i_czas_modelu_lokalnego(dostawcy, provider, wysilek):
    d = dostawcy
    d.cfg["model"] = {"provider": provider, "default": "profil"}
    del d.cfg["auxiliary"]["jarvo_wiedza"]["provider"]
    d.dzialanie[provider] = "z profilu"
    assert d.pytaj() == "z profilu"
    assert d.wolania[0][1]["extra_body"]["reasoning_effort"] == wysilek
    assert ("timeout" in d.wolania[0][1]) == (provider == "commandcode")


@pytest.mark.parametrize("status", [400, 422])
def test_odmowa_automatycznego_wysilku_bez_zmiany_ustawien_wlasciciela(dostawcy, monkeypatch, status):
    proby = []

    def model(**kw):
        proby.append(kw)
        if "extra_body" in kw:
            raise Blad("Unsupported field: reasoning_effort", status)
        return odpowiedz("wynik")

    monkeypatch.setattr(sys.modules["agent.auxiliary_client"], "call_llm", model)
    assert dostawcy.pytaj() == "wynik"
    assert len(proby) == 2 and proby[0]["extra_body"] == {"reasoning_effort": "off"}
    assert proby[1] == {k: v for k, v in proby[0].items() if k != "extra_body"}
    with pytest.raises(Blad, match="reasoning_effort"):
        w.zadanie_z_zapasem("jarvo_wiedza", messages=[], extra_body={"reasoning_effort": "high"})
    assert len(proby) == 3 and proby[2]["extra_body"] == {"reasoning_effort": "high"}


@pytest.mark.parametrize("status,komunikat", [(413, "Unsupported field: reasoning_effort"),
                                              (400, "Invalid messages in request with reasoning_effort")])
def test_blad_wiadomosci_nie_powtarza_zadania(dostawcy, status, komunikat):
    dostawcy.dzialanie["commandcode"] = Blad(komunikat, status)
    with pytest.raises(Blad, match=komunikat):
        dostawcy.pytaj()
    assert len(dostawcy.wolania) == 1


def test_limit_konta_wychodzi_mimo_bledu_zapasowego(dostawcy):
    d = dostawcy
    d.dzialanie.update({"commandcode": Blad("Error code: 429 - weekly limit reached", 429),
                        "numes": Blad("model not found", 404), "local-ai": ConnectionError("Connection refused")})
    with pytest.raises(Blad, match="weekly limit") as e:
        d.pytaj()
    assert w.limit_konta(e.value) and [kto for kto, _kw in d.wolania] == ["commandcode", "numes", "local-ai"]


# ---------------------------------------------------------------- kompilacja

def sprawdz_szkic(sk, rel, raport, *, potwierdzony=True):
    assert not raport["bledy"] and raport.get("odlozone", 0) == int(not potwierdzony)
    assert not sk.istnieje(rel)
    nazwa = rel.rsplit("/", 1)[-1]
    assert sk.istnieje(f"skrzynka/zrobione/{nazwa}") == potwierdzony
    assert sk.istnieje(f"skrzynka/odrzucone/{nazwa}") != potwierdzony


@pytest.mark.parametrize("pierwszy,drugi,duplikat", [
    ("Magazyn jest zamknięty w sobotę.", "W sobotę magazyn jest zamknięty.", True),
    ("Z magazynu paczki odbiera kurier.", "Kurier odbiera paczki z magazynu.", True),
    ("The owner moved the warehouse to Opole.", "I moved the warehouse to Opole.", True),
    ("The owner works from home on Fridays.", "On Fridays I work from home.", True),
    ("The owner is moving the warehouse to Opole.", "I'm moving the warehouse to Opole.", True),
    ("The warehouse opens on Saturday.", "A warehouse opens on Saturday.", True),
    ("The store does not accept returns.", "The store doesn't accept returns.", True),
    ("The store won’t accept returns.", "The store will not accept returns.", True),
    ("2026-10-01: Sklep nie przyjmuje zwrotów.", "2026-10-01: Sklep zwrotów nie przyjmuje.", True),
    ("Dostawa przypada 2026-10-01.", "Dostawa przypada 2026-10-02.", False),
    ("2026-10-01: Dostawa z magazynu.", "2026-10-02: Dostawa z magazynu.", False),
    ("Magazyn realizuje plan A.", "Magazyn realizuje plan B.", False),
    ("A: Warehouse closed today.", "B: Warehouse closed today.", False),
    ("The warehouse holds 20 pallets.", "The warehouse holds 21 pallets.", False),
    ("Magazyn działa w soboty.", "Magazyn nie działa w soboty.", False),
    ("The store doesn't accept returns.", "The store accepts returns.", False),
])
def test_aktualizacja_porownuje_fakt_pod_data(sk, pierwszy, drugi, duplikat):
    cel = "projekty/magazyn"
    notatka(sk, cel, "Magazyn", "Budowa nowej hali.", typ="projekt")

    def aktualizuj(fakt):
        rel = szkic(sk, "fakt", "Magazyn", fakt)
        odp = wynik(decyzja="aktualizacja", sciezka=cel, typ="projekt", tytul="Magazyn", tresc=fakt)
        raport = k.Kompilacja(sk, model_z([odp])).uruchom()
        sprawdz_szkic(sk, rel, raport)
        return raport["aktualizacje"]

    assert aktualizuj(pierwszy) == 1
    przed = sk.wczytaj(cel).tresc
    assert pierwszy in przed
    assert aktualizuj(drugi) == (0 if duplikat else 1)
    po = sk.wczytaj(cel).tresc
    if duplikat:
        assert po == przed
    else:
        assert pierwszy in po and drugi in po


def test_szkic_bez_sladu_zostaje_a_powtorka_po_30_dniach_znika(sk):
    notatka(sk, "projekty/magazyn", "Magazyn", FAKT, typ="projekt", linki=["projekty/_hub-projekty"])
    znany = szkic(sk, "fakt", "Magazyn w Opolu", "Od 14 marca 2027 magazyn jest w Opolu, umowę podpisuje Nowak.")
    nowy = szkic(sk, "fakt", "Kod do bramy", "Kod do bramy na Kolejowej to 4471.")
    odrzuc = {"wyniki": [{"decyzja": "odrzuc", "powod": "duplikat"}]}
    r = k.Kompilacja(sk, model_z([odrzuc, odrzuc])).uruchom()
    assert r["odlozone"] == 1 and not szkice(sk)
    odlozony, zrobiony = (sk.root / "skrzynka" / f / f"{rel.rsplit('/', 1)[1]}.md" for f, rel in
                          (("odrzucone", nowy), ("zrobione", znany)))
    assert "4471" in odlozony.read_text(encoding="utf-8") and zrobiony.is_file()
    assert time.time() - zrobiony.stat().st_mtime < 60           # 30 dni liczy się od kompilacji, nie od zapisu szkicu
    for p in (odlozony, zrobiony):
        os.utime(p, (time.time() - 40 * 86400,) * 2)
    assert k.Kompilacja(sk, None).sprzatnij_zrobione() == 1 and odlozony.is_file() and not zrobiony.exists()


@pytest.mark.parametrize("nowy", ["Kurier to InPost.", "The courier is InPost.", FAKT + "\nOdbiór paczek w Pile od 16 marca."])
def test_odrzucony_szkic_z_choc_jednym_brakujacym_faktem_nie_podlega_sprzataniu(sk, nowy):
    notatka(sk, "projekty/magazyn", "Magazyn", FAKT, typ="projekt")
    rel = szkic(sk, "fakt", "Magazyn", nowy)
    r = k.Kompilacja(sk, model_z([wynik(decyzja="odrzuc", powod="duplikat")])).uruchom()
    odlozony = sk.root / "skrzynka" / "odrzucone" / f"{rel.split('/')[-1]}.md"
    assert r.get("odlozone") == 1 and nowy in odlozony.read_text(encoding="utf-8")
    os.utime(odlozony, (time.time() - 40 * 86400,) * 2)
    assert k.Kompilacja(sk, None).sprzatnij_zrobione() == 0 and odlozony.is_file()


@pytest.mark.parametrize("drugi", ["Wysyłka w Pile od 16 marca.", "Shipping in London starts on March 16."])
@pytest.mark.parametrize("komplet", [False, True])
def test_czesciowe_potwierdzenie_nie_pozwala_usunac_oryginalu(sk, drugi, komplet):
    rel = szkic(sk, "fakt", "Dwa miasta", FAKT + "\n" + " " * 6100 + drugi)
    odp = wynik(typ="projekt", tytul="Magazyn", sciezka="projekty/magazyn", tresc=FAKT)
    if komplet:
        odp["wyniki"].extend(wynik(typ="projekt", tytul="Odbiór", sciezka="projekty/odbiór", tresc=drugi)["wyniki"])
    k.Kompilacja(sk, model_z([odp])).uruchom()
    assert FAKT in sk.wczytaj("projekty/magazyn").tresc
    if komplet:
        assert drugi in sk.wczytaj("projekty/odbiór").tresc
    folder = "zrobione" if komplet else "odrzucone"
    plik = sk.root / "skrzynka" / folder / (rel.rsplit("/", 1)[-1] + ".md")
    assert drugi in plik.read_text(encoding="utf-8")
    os.utime(plik, (time.time() - 40 * 86400,) * 2)
    k.Kompilacja(sk, None).sprzatnij_zrobione()
    assert plik.exists() == (not komplet)


@pytest.mark.parametrize("ustalenie,omylka", [
    ("Magazyn w Opolu nie działa w soboty.", "Magazyn w Opolu działa w soboty."),
    ("The Opole store does not accept returns.", "The Opole store does accept returns."),
    ("Transport kosztuje 250 zł.", "Transport kosztuje 1 250 zł."),
    ("Dostawa przypada 2026-10-01.", "Dostawa przypada 2026-10-02."),
    ("Magazyn realizuje plan A.", "Magazyn realizuje plan B."),
    ("The store doesn’t accept returns.", "The store accepts returns."),
    ("-12 stopni w magazynie.", "12 stopni w magazynie."),
])
def test_podobny_zapis_o_innym_znaczeniu_nie_pozwala_usunac_zrodla(sk, ustalenie, omylka):
    rel = szkic(sk, "fakt", "Zwroty", ustalenie)
    odp = wynik(typ="projekt", tytul="Przesyłki", sciezka="projekty/przesyłki", tresc=omylka)
    raport = k.Kompilacja(sk, model_z([odp])).uruchom()
    sprawdz_szkic(sk, rel, raport, potwierdzony=False)
    plik = sk.root / "skrzynka" / "odrzucone" / (rel.rsplit("/", 1)[-1] + ".md")
    assert ustalenie in plik.read_text(encoding="utf-8")


def test_wpis_zdjety_z_lustra_nie_jest_duplikatem(sk, tmp_path):
    profil = tmp_path / "profiles/jarvo"
    plik = profil / "memories/MEMORY.md"
    plik.parent.mkdir(parents=True)
    plik.write_text("Magazyn otwieramy w Opolu.", encoding="utf-8")
    w.synchronizuj_pamiec(sk, profil, "jarvo")
    plik.write_text("Paczki nadajemy w piątki.", encoding="utf-8")
    w.synchronizuj_pamiec(sk, profil, "jarvo")
    r = k.Kompilacja(sk, model_z([wynik(decyzja="odrzuc")])).uruchom()
    assert r.get("odlozone") == 1
    odlozony, = (sk.root / "skrzynka/odrzucone").glob("*.md")
    assert "Magazyn otwieramy" in odlozony.read_text(encoding="utf-8")
    assert "Magazyn otwieramy" not in sk.wczytaj("jarvo/pamięć jarva").tresc


@pytest.mark.parametrize("co", ["zmieniony", "zabrany"])
def test_szkic_ruszony_w_czasie_pracy_modelu(sk, co):
    """Autor poprawia albo zabiera szkic, gdy model już go czyta: stara odpowiedź nie wchodzi, poprawka czeka, a szkic
    zabrany nie wraca."""
    rel = szkic(sk, "fakt", "Magazyn", FAKT)
    p = sk.root / f"{rel}.md"

    def model(_system, _user):
        if co == "zabrany":
            p.unlink()
        else:
            p.write_text(p.read_text(encoding="utf-8").replace("14 marca", "21 marca"), encoding="utf-8")
        return json.dumps(wynik(sciezka="projekty/magazyn", typ="projekt", tytul="Magazyn", tresc=FAKT))
    k.Kompilacja(sk, model).uruchom()
    assert not sk.istnieje("projekty/magazyn") and szkice(sk) == ([p.name] if co == "zmieniony" else [])
    if co == "zmieniony":
        poprawka = model_z([wynik(sciezka="projekty/magazyn", typ="projekt", tytul="Magazyn", tresc=FAKT.replace("14", "21"))])
        k.Kompilacja(sk, poprawka).uruchom()
        assert "21 marca" in poprawka.prompty[0] and "21 marca" in sk.wczytaj("projekty/magazyn").tresc and not szkice(sk)


@pytest.mark.parametrize("blad", ["Error code: 429 - usage limit", "insufficient credits", "quota exceeded",
                                  "Connection error.", "[Errno -3] Temporary failure in name resolution",
                                  "Error code: 401 - invalid api key"])
def test_dluga_awaria_konta_albo_sieci_nie_odrzuca_szkicow(sk, blad):
    pierwszy, drugi = szkic(sk, "fakt", "Magazyn", FAKT), szkic(sk, "fakt", "Kurier", "Paczki wozi InPost od 2 maja.")

    def padniety(_s, _u):
        raise RuntimeError(blad)
    for _ in range(k.LIMIT_AWARII + 3):
        assert k.Kompilacja(sk, padniety).uruchom()["przerwana"]
    assert len(szkice(sk)) == 2 and not list((sk.root / "skrzynka/odrzucone").glob("*.md"))
    for rel in (pierwszy, drugi):
        fm = sk.wczytaj(rel).fm
        assert not fm.get("proby") and not fm.get("awarie")
    assert k.Kompilacja(sk, model_z([wynik(tytul="A", tresc=FAKT), wynik(tytul="B", tresc="InPost od 2 maja.")])).uruchom()["nowe"] == 2


@pytest.mark.parametrize("status,koniec", [(429, ""), (402, ""), (None, "quota exceeded"), (None, "billing hard limit")])
def test_limit_z_kodu_lub_konca_odpowiedzi_nie_zuzywa_ostatniej_proby(sk, status, koniec):
    rel = szkic(sk, "fakt", "Magazyn", FAKT)
    n = sk.wczytaj(rel)
    sk.zapisz_plik(rel, w.sklej({**n.fm, "awarie": k.LIMIT_AWARII - 1}, n.tresc))
    przed = sk.plik(rel).read_bytes()

    def ograniczenie(_s, _u):
        raise Blad("Response " + "x" * 230 + koniec, status)

    r = k.Kompilacja(sk, ograniczenie).uruchom()
    assert "limit konta" in r["przerwana"] and sk.plik(rel).read_bytes() == przed
    assert not list((sk.root / "skrzynka/odrzucone").glob("*.md"))


def test_pusta_odpowiedz_to_awaria_dostawcy(sk):
    rel = szkic(sk, "fakt", "Magazyn", FAKT)
    for _ in range(k.LIMIT_PROB + 1):
        r = k.Kompilacja(sk, lambda _s, _u: "").uruchom()
        assert "pusta odpowiedź" in r["przerwana"]
    assert sk.istnieje(rel) and not sk.wczytaj(rel).fm.get("proby")


def test_poprawka_zapisana_w_czasie_awarii_wygrywa(sk):
    """Nieudana próba przestawia starą wersję na koniec kolejki; nowszą wersją dalej jest ta, którą autor zapisał później."""
    stara = szkic(sk, "lekcja", "Zrzuty", "Zrzuty robimy na 3 szerokościach ekranu.", zrodlo="karta t_5")
    nowa = []

    def model(_s, _u):
        nowa.append(w.zapisz_szkic(sk, "lekcja", "Zrzuty", "Zrzuty robimy na 4 szerokościach ekranu.", "karta t_5", "jarvo-web",
                                   skad="test"))
        raise TimeoutError("request timed out")
    k.Kompilacja(sk, model).uruchom()
    teraz = time.time()
    os.utime(sk.root / f"{nowa[0]}.md", (teraz - 5, teraz - 5))
    os.utime(sk.root / f"{stara}.md", (teraz, teraz))
    pytany = model_z([wynik(sciezka="pojecia/zrzuty", typ="lekcja", tytul="Zrzuty", tresc="Zrzuty robimy na 4 szerokościach ekranu.")])
    r = k.Kompilacja(sk, pytany).uruchom()
    assert r["zastapione"] == 1 and len(pytany.prompty) == 1 and "na 4 szerokościach" in pytany.prompty[0]


PRZERWANA = """import json, os, sys
sys.path.insert(0, sys.argv[1])
import kompilacja as k, wiedza as w
k.ROWNOLEGLE = 1
n = []
def model(_s, user):
    n.append(1)
    if len(n) == 2:
        os._exit(9)                    # proces ginie w środku przebiegu, bez sprzątania
    return json.dumps({"wyniki": [{"decyzja": "nowa", "sciezka": "projekty/magazyn", "typ": "projekt", "tytul": "Magazyn",
                                   "streszczenie": "Magazyn w Opolu", "tresc": sys.argv[4], "powod": "t"}]})
k.Kompilacja(w.Skarbiec(sys.argv[2], sys.argv[3]), model).uruchom()
"""


def test_przerwany_proces_kompilacji_i_nastepny_przebieg(sk):
    szkic(sk, "fakt", "Magazyn", FAKT)
    szkic(sk, "fakt", "Kurier", "Paczki wozi InPost od 2 maja.")
    p = subprocess.run([sys.executable, "-c", PRZERWANA, str(REPO / "wiedza"), str(sk.root), str(sk.stan), FAKT], capture_output=True,
                       timeout=60)
    assert p.returncode == 9, p.stderr
    assert sk.istnieje("projekty/magazyn") and len(szkice(sk)) == 1 and (sk.stan / "wiedza.lock").exists()
    r = k.Kompilacja(sk, model_z([wynik(sciezka="podmioty/inpost", typ="podmiot", tytul="InPost", tresc="InPost od 2 maja.")])).uruchom()
    assert not r["zablokowana"] and r["nowe"] == 1 and not szkice(sk) and not (sk.stan / "wiedza.lock").exists()
    assert sk.wczytaj("projekty/magazyn").tresc.count("Nowak") == 1


def test_blad_przebiegu_nie_udaje_sukcesu_ani_zajetego_skarbca(sk, monkeypatch, capsys):
    szkic(sk, "fakt", "Magazyn", FAKT)

    def zepsuta(*_a):
        raise sqlite3.OperationalError("disk I/O error")
    monkeypatch.setattr(k._lib(), "zbuduj_index", zepsuta)
    monkeypatch.setattr(k, "model_profilu", lambda _p: model_z([wynik(tytul="Magazyn", tresc=FAKT)]))
    assert k.main(["--skarbiec", str(sk.root), "--stan", str(sk.stan)]) == 3          # 1 = zajęty, 2 = brak modelu
    assert "OperationalError" in capsys.readouterr().err and not (sk.stan / "wiedza.lock").exists()
    ostatnia, przerwana = w.stan_kompilacji(sk.stan)
    assert przerwana and "błąd przebiegu: OperationalError" in (sk.root / "LOG.md").read_text(encoding="utf-8")
    szkic(sk, "fakt", "Kurier", "Paczki wozi InPost.")                                # nie rusza od nowa co minutę
    assert not w.pora_kompilacji(sk.root, sk.stan, ostatnia + 60)
    assert w.pora_kompilacji(sk.root, sk.stan, ostatnia + w.KOMPILACJA_PO_AWARII_S)


def test_niedostepny_plik_kluczy_nie_kasuje_kluczy_ani_notatki(sk):
    plik = sk.root / w.PLIK_KLUCZY
    w.zapisz_klucze(sk, {"pojecia/audyt strony": {"pytania": ["kto sprawdza strony"], "slowa": []}})
    zapas = plik.read_bytes()
    plik.unlink()
    plik.mkdir()                                      # odczyt pliku kończy się błędem systemu, nie jego brakiem
    szkic(sk, "fakt", "Magazyn", FAKT)
    r = k.Kompilacja(sk, model_z([wynik(sciezka="projekty/magazyn", typ="projekt", tytul="Magazyn", tresc=FAKT,
                                        pytania=["gdzie magazyn"])])).uruchom()
    assert r["nowe"] == 1 and "klucze notatki projekty/magazyn niezapisane" in r["bledy_opis"][0]
    with pytest.raises(OSError):
        w.zapisz_klucze(sk, {"projekty/magazyn": {"pytania": ["x"], "slowa": []}})
    plik.rmdir()
    plik.write_bytes(zapas)
    assert w.czytaj_klucze(sk)["pojecia/audyt strony"]["pytania"] == ["kto sprawdza strony"]


@pytest.mark.parametrize("pelny", [False, True])
def test_nowy_fakt_w_notatce_firmy_ma_wlasne_pytania(sk, pelny):
    """Notatka firmy zaczęła się od pieca i ma o nim komplet pytań; fakt o Wigilii wraca na potoczne pytanie o święta."""
    cel = "podmioty/zakwas i spółka"
    notatka(sk, cel, "Zakwas i spółka", "Piekarnia, w której piec nr 2 czeka na termostat.", typ="podmiot",
            linki=["podmioty/_hub-podmioty"])
    o_piecu = {"pytania": ["co z piecem", "kiedy bedzie termostat", "kto naprawia piec", "czy piec dziala",
                           "kto serwisuje piec", "co mowil marek"],
               "slowa": ["bakery", "oven", "awaria", "serwis", "naprawa", "termostat", "grzanie", "czesc", "marek", "piecyk"]}
    if pelny:
        o_piecu["pytania"].extend(f"czy dostali czesc {i}" for i in range(w.MAX_PYTAN_KLUCZY - len(o_piecu["pytania"])))
        o_piecu["slowa"].extend(f"czesc{i}" for i in range(w.MAX_SLOW_KLUCZY - len(o_piecu["slowa"])))
    w.zapisz_klucze(sk, {cel: o_piecu})
    rel = szkic(sk, "fakt", "Wigilia do 13", "W Wigilię piekarnia Zakwas i spółka jest otwarta do 13:00.")
    odp = wynik(decyzja="aktualizacja", sciezka=cel, typ="podmiot", tytul="Zakwas i spółka",
                tresc="W Wigilię piekarnia jest otwarta do 13:00.", pytania=["do ktorej w swieta"], slowa=["boze narodzenie"])
    raport = k.Kompilacja(sk, model_z([odp])).uruchom()
    assert raport["aktualizacje"] == 1 and "2026-09-30: W Wigilię piekarnia jest otwarta do 13:00." in sk.wczytaj(cel).tresc
    sprawdz_szkic(sk, rel, raport)
    zapis = w.czytaj_klucze(sk)[cel]
    assert zapis["pytania"][:len(o_piecu["pytania"])] == o_piecu["pytania"]
    assert zapis["slowa"][:len(o_piecu["slowa"])] == o_piecu["slowa"]
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        assert ix.szukaj("post o swietach na boze narodzenie")[0]["sciezka"] == cel
        assert ix.szukaj("do ktorej w swieta")[0]["sciezka"] == cel
        assert ix.szukaj("kto serwisuje piec")[0]["sciezka"] == cel
    finally:
        ix.zamknij()


def test_najnowsze_okreslenia_po_wielu_zmianach_sa_ograniczone_i_bez_sekretow(sk):
    cel = "podmioty/piekarnia"
    notatka(sk, cel, "Bakery", "Family bakery.", typ="podmiot", linki=["podmioty/_hub-podmioty"])
    stale = w.klucze_wpisu([], [f"oven{i}" for i in range(w.MAX_SLOW_KLUCZY)])
    w.zapisz_klucze(sk, {cel: stale})
    for i in range(20):
        nowe = w.klucze_wpisu([], [f"holiday{i}", f"HOLIDAY{i}", "oven0"])
        w.zapisz_klucze(sk, {cel: w.scal_klucze(nowe, w.czytaj_klucze(sk)[cel])})
    zapis = w.czytaj_klucze(sk)[cel]
    assert zapis["slowa"] == stale["slowa"]
    assert zapis["ostatnie"] == [f"holiday{i}" for i in range(19, 19 - w.MAX_DOPISKOW_KLUCZY, -1)]
    poufne = w.klucze_wpisu([], ["PIN for delivery 4321"])
    assert w.zapisz_klucze(sk, {cel: w.scal_klucze(poufne, zapis)}) == [cel]
    assert w.czytaj_klucze(sk)[cel] == zapis


@pytest.mark.parametrize("pelna_tresc", [False, True])
def test_notatki_po_angielsku(sk, pelna_tresc):
    sk.zapisz_plik("user/USER", "# USER\n\n- Language: English\n")
    notatka(sk, "podmioty/bakery", "Bakery", "The bakery closes at 5 pm.", typ="podmiot", linki=["podmioty/_hub-podmioty"])
    godziny = "The bakery does not close at 5 pm, it closes at 3 pm."
    strona = "The website says the bakery closes at 4 pm."
    rel = szkic(sk, "fakt", "Bakery hours", godziny)
    systemy = []
    # Skróty modelu nie potwierdzają całego zdania: osobno „not 5” i „3”, a na stronie nie wiadomo, co jest o 4.
    odp = [wynik(decyzja="aktualizacja", sciezka="podmioty/bakery", typ="podmiot", tytul="Bakery", koryguje=True,
                 streszczenie="The bakery closes at 3 pm", tresc=godziny if pelna_tresc else "The bakery does not close at 5 pm."),
           wynik(decyzja="sprzecznosc", sciezka="podmioty/bakery", typ="podmiot", tytul="Bakery", streszczenie="It closes at 4 pm",
                 tresc=strona if pelna_tresc else "The website says 4 pm.")]

    def model(system, _user):
        systemy.append(system)
        return json.dumps(odp[len(systemy) - 1])
    raport = k.Kompilacja(sk, model).uruchom()
    assert raport["aktualizacje"] == 1
    sprawdz_szkic(sk, rel, raport, potwierdzony=pelna_tresc)
    rel = szkic(sk, "fakt", "Bakery web", strona, zrodlo="https://bakery.example")
    raport = k.Kompilacja(sk, model).uruchom()
    assert raport["sprzeczne"] == 1
    sprawdz_szkic(sk, rel, raport, potwierdzony=pelna_tresc)
    tresc = sk.wczytaj("podmioty/bakery").tresc
    assert all("JĘZYK WŁAŚCICIELA: ANGIELSKI" in s for s in systemy)
    assert "Previously: The bakery closes at 5 pm" in tresc and "does not close at 5 pm" in tresc
    assert "## Contradiction (2026-09-30)" in tresc and "Another source says" in tresc and "Wcześniej" not in tresc
    assert tresc.count("## Related") == 1 and "## Powiązane" not in tresc
    assert tresc.index("## Contradiction") < tresc.index("## Related")
    assert "## Related" not in k.bez_ramy(tresc)


# ---------------------------------------------------------------- indeks

def test_nieczytelna_notatka_nie_wylacza_szukania(sk, monkeypatch, tmp_path):
    notatka(sk, "pojecia/zepsuta", "Zepsuta", "Stara treść gwiazda.", typ="pojecie", linki=["pojecia/audyt strony"])
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        notatka(sk, "pojecia/zepsuta", "Zepsuta", "Nowa treść planeta, dłuższa.", typ="pojecie")
        notatka(sk, "pojecia/zdrowa", "Zdrowa", "Nowa treść kometa.", typ="pojecie")
        prawdziwe, zamkniete = sk.wczytaj, [True]

        def wczytaj(rel):
            if zamkniete and rel == "pojecia/zepsuta":
                raise PermissionError(13, "odmowa")
            return prawdziwe(rel)
        monkeypatch.setattr(sk, "wczytaj", wczytaj)
        szukaj = lambda q: [r["sciezka"] for r in ix.szukaj(q)]                                          # noqa: E731
        ix.odswiez()
        assert szukaj("kometa") == ["pojecia/zdrowa"] and szukaj("gwiazda") == ["pojecia/zepsuta"]       # ostatni znany stan
        assert ("pojecia/zepsuta", "pojecia/audyt strony") in {(l["z"], l["do_"]) for l in ix.linki()}
        assert any("nieczytelny plik (PermissionError): [[pojecia/zepsuta]]" in b for b in w.lint(sk, ix)["bledy"])
        stan = ix.odswiez(pelny=True)
        assert szukaj("kometa") == ["pojecia/zdrowa"] and szukaj("gwiazda") == []
        assert stan["pliki"] == len(list(ix.notatki()))
        assert not any(l["z"] == "pojecia/zepsuta" for l in ix.graf()["linki"])
        zamkniete.clear()
        ix.odswiez()                                  # plik się nie zmienił, tylko znowu daje się czytać
        assert szukaj("planeta") == ["pojecia/zepsuta"]
    finally:
        ix.zamknij()


@pytest.mark.wymaga_symlinku
def test_dowiazanie_poza_skarbiec_i_zamkniety_folder(sk, tmp_path, monkeypatch):
    (tmp_path / "obcy.md").write_text("# Obcy\n\nTajna planeta.\n", encoding="utf-8")
    (sk.root / "pojecia/obcy.md").symlink_to(tmp_path / "obcy.md")
    notatka(sk, "projekty/orion", "Orion", "Projekt mgławica.", typ="projekt", linki=["pojecia/obcy"])
    w.zapisz_klucze(sk, {"projekty/orion": {"slowa": ["galaktyka"]}})
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        assert not ix.szukaj("planeta") and ix.szukaj("mgławica")
        assert not any(l["do"] == "pojecia/obcy" for l in ix.graf()["linki"])
        skan = os.scandir

        def zamkniety(sciezka):
            if str(sciezka).endswith("projekty"):
                raise PermissionError(13, "odmowa", str(sciezka))
            return skan(sciezka)
        monkeypatch.setattr(os, "scandir", zamkniety)
        r = ix.odswiez()
        assert r["usuniete"] == 0 and ix.szukaj("mgławica")[0]["sciezka"] == "projekty/orion"
        w.zapisz_klucze(sk, {"pojecia/audyt strony": {"slowa": ["inspekcja"]}})
        assert w.czytaj_klucze(sk)["projekty/orion"]["slowa"] == ["galaktyka"]
        monkeypatch.setattr(os, "scandir", skan)
        ix.odswiez()
        assert ix.szukaj("galaktyka")[0]["sciezka"] == "projekty/orion"
    finally:
        ix.zamknij()


def test_klucze_zamknietego_folderu_przetrwaja_zapis_w_innym(sk, monkeypatch):
    notatka(sk, "projekty/orion", "Orion", "Mgławica.", typ="projekt")
    w.zapisz_klucze(sk, {"projekty/orion": {"pytania": ["co z teleskopem"]}})
    skan = os.scandir

    def tylko_czesc(katalog):
        if str(katalog).endswith("projekty"):
            raise PermissionError(13, "odmowa", str(katalog))
        return skan(katalog)

    with monkeypatch.context() as m:
        m.setattr(os, "scandir", tylko_czesc)
        w.zapisz_klucze(sk, {"pojecia/audyt strony": {"slowa": ["inspekcja"]}})
    zapisane = w.czytaj_klucze(sk)
    assert zapisane["projekty/orion"]["pytania"] == ["co z teleskopem"]
    assert zapisane["pojecia/audyt strony"]["slowa"] == ["inspekcja"]


def test_szukanie_widzi_notatki_za_czolowka_ktorej_nie_pokazuje(sk):
    """Czterdzieści trafniejszych źródeł i szkiców nie zabiera miejsca jedynej notatce, także w folderze i u agenta."""
    for i in range(40):
        sk.zapisz_plik(f"zrodla/karty/raport {i}", f"---\ntyp: zrodlo\n---\n# Teleskop teleskop {i}\n\n**Teleskop.**\n")
        notatka(sk, f"projekty/teleskop {i}", f"Teleskop teleskop {i}", "Teleskop.", typ="projekt", agent="jarvo-web")
    notatka(sk, "pojecia/astronomia", "Astronomia", "Długa notatka o niebie, w której raz pada słowo teleskop. " * 3, typ="pojecie",
            agent="jarvo")
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        assert [r["sciezka"] for r in ix.szukaj("teleskop", folder="pojecia")] == ["pojecia/astronomia"]
        assert [r["sciezka"] for r in ix.szukaj("teleskop", agent="jarvo", limit=3)] == ["pojecia/astronomia"]
        assert len(ix.szukaj("teleskop", limit=5)) == 5
    finally:
        ix.zamknij()


def test_dwa_szkice_o_tej_samej_tresci_z_roznych_zrodel(sk):
    a, b = (w.zapisz_szkic(sk, "fakt", "Magazyn", FAKT, zrodlo, "jarvo") for zrodlo in ("karta t_1", "karta t_2"))
    assert a != b and w.zapisz_szkic(sk, "fakt", "Magazyn", FAKT, "karta t_1", "jarvo") == a and len(szkice(sk)) == 2


# ---------------------------------------------------------------- wyciąg z rozmowy

WYCIAG = f"## Fakty\n- {FAKT}\nTytuł: Przenosiny magazynu"


def dostawca(home, sesja):
    p = pl.SkarbiecProvider()
    p.initialize(sesja, hermes_home=str(home), platform="api_server", agent_context="primary")
    return p


def ustaw_model(monkeypatch, odp=WYCIAG):
    """Podstawiony model wyciągu; `odp` to tekst, wyjątek albo funkcja."""
    stan = types.SimpleNamespace(odp=odp, wolania=[], systemy=[])

    def model(system, user, max_tokens=4000):
        stan.wolania.append(user)
        stan.systemy.append(system)
        if isinstance(stan.odp, Exception):
            raise stan.odp
        return stan.odp(user) if callable(stan.odp) else stan.odp
    monkeypatch.setattr(pl.SkarbiecProvider, "_model", staticmethod(model))
    return stan


def rozmowa(p, sid):
    p.sync_turn("Ustalmy przenosiny magazynu, bo umowa się kończy.", "Kiedy?", session_id=sid)
    p.sync_turn(FAKT, "Zapisane, 14 marca.", session_id=sid)


PO_CISZY = pl.CISZA_S + 60


@pytest.mark.parametrize("jezyk,tytul,fakt,pytanie", [
    ("pl", "Przenosiny magazynu", FAKT, "Kiedy przenosimy magazyn do Opola?"),
    ("en", "Warehouse move", "We are moving the warehouse to Opole on March 14, 2027. Nowak signs the lease.",
     "When is the warehouse moving to Opole?"),
])
def test_rozmowa_po_awarii_procesu_i_modelu_ma_jedno_zrodlo_w_nowej_sesji(
        srodowisko, monkeypatch, jezyk, tytul, fakt, pytanie):
    """Proces znika po zapisie tury, pierwszy wyciąg nie ma odpowiedzi, kolejny trafia do wyszukiwarki raz."""
    _, home, sk, _ = srodowisko
    if jezyk == "en":
        sk.zapisz_plik("user/USER", "# USER\n\n- Language: English\n")
    kod = """import os, sys
sys.path.insert(0, sys.argv[1])
from test_wiedza_plugin import pl
p = pl.SkarbiecProvider()
p.initialize('przed-awaria', hermes_home=sys.argv[2], platform='api_server', agent_context='primary')
p.sync_turn(sys.argv[3], 'OK')
p.sync_turn(sys.argv[4], 'OK')
os._exit(37)
"""
    proces = subprocess.run([sys.executable, "-I", "-c", kod, str(REPO / "tests"), str(home), pytanie, fakt],
                            capture_output=True, timeout=30)
    assert proces.returncode == 37, proces.stderr
    m = ustaw_model(monkeypatch, TimeoutError("provider timeout"))
    po = dostawca(home, "zastepca")
    pozniej = time.time() + PO_CISZY
    po._obieg_ciszy(pozniej)
    assert len(m.wolania) == 1 and fakt in m.wolania[0] and not szkice(sk)
    po.shutdown()
    m.odp = f"## Facts\n- {fakt}\nTitle: {tytul}" if jezyk == "en" else WYCIAG
    po = dostawca(home, "ponowienie")
    po._obieg_ciszy(pozniej + 3600)
    assert len(m.wolania) == 2 and fakt in m.wolania[1] and len(szkice(sk)) == 1
    zrodlo, = (sk.root / "zrodla/rozmowy").glob("*.md")
    assert fakt in zrodlo.read_text(encoding="utf-8")
    cel = "projekty/" + tytul.lower()

    def kompiluj(system, user):
        assert fakt in user
        return json.dumps(wynik(sciezka=cel, typ="projekt", tytul=tytul, streszczenie=fakt, tresc=fakt))

    raport = k.Kompilacja(sk, kompiluj).uruchom()
    assert raport["bledy"] == 0 and raport["nowe"] == 1 and not szkice(sk)
    czytelnik = dostawca(home, "kolejna-rozmowa")
    czytelnik._obieg_ciszy(pozniej + 7200)
    assert len(m.wolania) == 2 and not szkice(sk)
    trafienia = json.loads(czytelnik.handle_tool_call("wiedza_szukaj", {"zapytanie": pytanie}))
    assert cel in [r["sciezka"] for r in trafienia["wyniki"]]
    notatka = json.loads(czytelnik.handle_tool_call("wiedza_czytaj", {"sciezka": cel}))
    assert fakt in notatka["tresc"] and zrodlo.stem in notatka["frontmatter"]["zrodlo"]
    assert "Nowak" in czytelnik.prefetch(pytanie)


def test_rozmowa_sprzed_restartu_trafia_do_skarbca_raz(srodowisko, monkeypatch):
    """Brama wstała po restarcie, a właściciel zaczął inną rozmowę: przerwana i tak daje jeden szkic, choć instancji
    dostawcy jest kilka i zaglądają po nią naraz."""
    _, home, sk, przed = srodowisko
    rozmowa(przed, "przerwana")
    przed.shutdown()
    a, b = dostawca(home, "nowa-a"), dostawca(home, "nowa-b")
    m = ustaw_model(monkeypatch)
    m.odp = lambda _u: b._obieg_ciszy(time.time() + PO_CISZY) or WYCIAG       # druga instancja wchodzi w trakcie pracy modelu
    a._obieg_ciszy(time.time() + PO_CISZY)
    b._obieg_ciszy(time.time() + PO_CISZY)
    a._obieg_ciszy(time.time() + PO_CISZY)
    assert len(m.wolania) == 1 and "Nowak" in m.wolania[0] and len(szkice(sk)) == 1
    assert "przerwana" not in a._bufor and "przerwana" not in b._bufor


def test_awaria_modelu_nie_pomija_rozmowy(srodowisko, monkeypatch):
    """Dostawca milczy pół dnia: każda próba czeka coraz dłużej, żadna się nie liczy, a po powrocie modelu wyciąg jest.
    Przerwa przeżywa restart."""
    _, home, sk, p = srodowisko
    rozmowa(p, "sesja-123")
    teraz = [time.time() + PO_CISZY]
    monkeypatch.setattr(pl.time, "time", lambda: teraz[0])
    m = ustaw_model(monkeypatch, RuntimeError("Error code: 429 - usage limit"))
    for _ in range(12 * 60):
        p._obieg_ciszy(teraz[0])
        teraz[0] += 60
    assert 10 < len(m.wolania) < 20 and not szkice(sk)
    p.shutdown()
    p = dostawca(home, "sesja-123")
    p._obieg_ciszy(p._bufor["sesja-123"]["odroczone"] - 1)
    przed, m.odp = len(m.wolania), WYCIAG
    p._obieg_ciszy(p._bufor["sesja-123"]["odroczone"])
    assert len(m.wolania) == przed + 1 and len(szkice(sk)) == 1 and "odroczone" not in p._bufor["sesja-123"]


@pytest.mark.parametrize("koniec", ["cisza", "koniec sesji", "kompresja"])
def test_tura_dopisana_w_czasie_wyciagu_czeka_na_nastepny(srodowisko, monkeypatch, koniec):
    _, _, sk, p = srodowisko
    rozmowa(p, "sesja-123")
    historia = [{"role": "user", "content": t[0]} for t in p._bufor["sesja-123"]["tury"]]
    pozna = "Jeszcze jedno, od kwietnia czynsz to 5200 zł netto i płacimy go z góry, najpóźniej do piątego dnia miesiąca."
    m = ustaw_model(monkeypatch)
    m.odp = lambda _u: (p.sync_turn(pozna, "Jasne.", session_id="sesja-123") if len(m.wolania) == 1 else None) or WYCIAG
    if koniec == "cisza":
        p._obieg_ciszy(time.time() + PO_CISZY)
    elif koniec == "kompresja":
        assert p.on_pre_compress(historia)
    else:
        p.on_session_end(historia)
    p._obieg_ciszy(time.time() + PO_CISZY)
    assert len(m.wolania) == 2 and "5200" in m.wolania[1] and "Nowak" not in m.wolania[1]


def test_proces_zabity_przed_oznaczeniem_tur_nie_pyta_modelu_drugi_raz(srodowisko, monkeypatch):
    _, home, sk, p = srodowisko
    rozmowa(p, "sesja-123")
    plik = p._plik_bufora("sesja-123")
    sprzed = plik.read_bytes()
    m = ustaw_model(monkeypatch)
    p._obieg_ciszy(time.time() + PO_CISZY)
    (sk.root / "skrzynka" / szkice(sk)[0]).unlink()                # źródło zapisane, szkic i bufor już nie zdążyły
    plik.write_bytes(sprzed)
    po = dostawca(home, "inna")
    po._obieg_ciszy(time.time() + PO_CISZY)
    assert len(m.wolania) == 1 and len(szkice(sk)) == 1 and len(list((sk.root / "zrodla/rozmowy").glob("*.md"))) == 1
    fm, tresc = w.podziel((sk.root / "skrzynka" / szkice(sk)[0]).read_text(encoding="utf-8"))
    assert fm["tytul"] == "Przenosiny magazynu" and FAKT in tresc


def test_ta_sama_sesja_po_koncu_nie_nadpisuje_zrodla(srodowisko, monkeypatch):
    _, _, sk, p = srodowisko
    m = ustaw_model(monkeypatch)
    for ile in ("14", "21"):
        m.odp = WYCIAG.replace("14", ile)
        historia = [{"role": "user", "content": FAKT.replace("14", ile) + " " + "Szczegóły w umowie. " * 20}]
        p.sync_turn(historia[0]["content"], "Jasne.")
        p.on_session_end(historia)
    zrodla = [f.read_text(encoding="utf-8") for f in (sk.root / "zrodla/rozmowy").glob("*.md")]
    assert len(zrodla) == 2 and any("14 marca" in z for z in zrodla) and any("21 marca" in z for z in zrodla)


@pytest.mark.parametrize("wiadomosc,fakt", [
    ("Wigilia do 13, 25 i 26 zamknięte. Napisz maila do klientów.", True),
    ("Wigilia do 13, 25 i 26 zamknięte. Wyślij maila do klientów.", True),
    ("We're closed Dec 25 and 26. Send an email to customers.", True),
    ("Wigilia do 13, 25 i 26 zamknięte.", True),
    ("Zapisz: w Wigilię otwarte do 13, 25 i 26 zamknięte.", True),
    ("Napisz maila do klientów, że w Wigilię otwarte do 13, 25 i 26 zamknięte.", True),
    ("Tell customers that we are closed on Dec 25.", True),
    ("Czy w Wigilię jest otwarte do 13?", False),
    ("Send a message to 20 customers.", False),
    ("Wyślij maila do 25 klientów.", False),
    ("Napisz do 25 klientów, że jesteśmy otwarci na propozycje.", False),
    ("w wigilię otwarte do 13, napisz maila do klientów", True),
    ("We're closed on Friday and Saturday. Write an email to customers.", True),
    ("Dostawca mąki zmienił się na Młyn Kowalski, zamawiamy u niego w poniedziałki do południa.", True),
    ("napisz maila do klienta ze zamowienie bedzie jutro, tylko grzecznie i nie za dlugo, zeby sie nie obrazil", False),
    ("Please write an email to a customer that the order will be ready tomorrow, polite and not too long.", False),
    ("ile litrow ma wiadro 40x30x30 cm i ile takich wiader wejdzie do beczki, ktora ma dwiescie litrow?", False),
    ("remind me tomorrow at 9.30 about the call with the bakery supplier and the new oven parts we ordered", False),
    ("hej, dzięki!", False),
])
def test_jedna_krotka_wiadomosc_z_faktem(srodowisko, monkeypatch, wiadomosc, fakt):
    _, _, sk, p = srodowisko
    m = ustaw_model(monkeypatch, "## Fakty\n- Godziny i dostawcy ustalone przez właściciela na ten tydzień.\nTytuł: Godziny")
    p.sync_turn(wiadomosc, "Gotowe.")
    p._obieg_ciszy(time.time() + PO_CISZY)
    assert (len(m.wolania), len(szkice(sk))) == ((1, 1) if fakt else (0, 0))


@pytest.mark.parametrize("jezyk, pytanie, fakt, obce", [
    ("pl", "Dokąd przenosimy magazyn?", "Magazyn przenosimy do Opola. Transport prowadzi Nowak.",
     "W sobotę magazyn jest zamknięty."),
    ("en", "Where will the warehouse move?", "The warehouse moves to Opole. Nowak handles transport.",
     "The warehouse is closed on Saturday."),
])
@pytest.mark.parametrize('male_litery', [False, True])
def test_jeden_fakt_z_rozmowy_nie_traci_drugiego_zdania_ani_nie_zyskuje_zmyslonych_danych(
        srodowisko, monkeypatch, jezyk, pytanie, fakt, obce, male_litery):
    _, _, sk, p = srodowisko
    sk.zapisz_plik("user/USER", "# USER\n\n- Language: " + ("English" if jezyk == "en" else "Polski"))
    cytat = fakt.split(". ")[0] + "."
    if male_litery:
        cytat = cytat.lower()
    ustaw_model(monkeypatch, f'## Owner’s rules\n- {obce} | quote: “{cytat}” | applies to: everyone\n'
                             f'## Facts\n- {cytat}\n- {obce}\n## Files\n- /warehouse\nTitle: {obce}')
    p.sync_turn(pytanie, "OK")
    p.sync_turn(fakt, "OK")
    p._obieg_ciszy(time.time() + PO_CISZY)
    for folder in ("zrodla/rozmowy", "skrzynka"):
        plik, = (sk.root / folder).glob("*.md")
        tekst = plik.read_text(encoding="utf-8")
        assert fakt in tekst and obce not in tekst and "/warehouse" not in tekst
        assert ("## Facts" if jezyk == "en" else "## Fakty") in tekst
        assert "## Owner's rules" not in tekst and "## Zasady właściciela" not in tekst


@pytest.mark.parametrize("tekst, odpowiedz", [
    ("Napisz maila, że magazyn przenosimy do Opola. Transport prowadzi Nowak.", "OK"),
    ("The warehouse moves to Opole. Please write an email about it.", "OK"),
    ("Od teraz zawsze wybieram dostawę kurierem.", "OK"),
    ("The warehouse moves to Opole.", "I confirmed the pickup time with the carrier."),
])
def test_nie_zamienia_prosby_zasady_ani_wyniku_pracy_w_sam_fakt(tekst, odpowiedz):
    czesci, _, _ = pl._zapis_rozmowy([{"role": "user", "content": tekst}, {"role": "assistant", "content": odpowiedz}], "jarvo")
    assert not pl._pojedynczy_fakt(czesci[0], "## Facts\n- " + tekst)


@pytest.mark.parametrize("jezyk, pytanie, fakt", [
    ("pl", "Dokąd przenosimy magazyn?", "Magazyn przenosimy do Opola. Transport prowadzi Nowak."),
    ("en", "Where will the warehouse move?", "The warehouse moves to Opole. Nowak handles transport."),
])
def test_kompilacja_nie_publikuje_obcego_wyniku_zamiast_faktu(srodowisko, monkeypatch, jezyk, pytanie, fakt):
    _, home, sk, p = srodowisko
    sk.zapisz_plik("user/USER", "# USER\n\n- Language: " + ("English" if jezyk == "en" else "Polski"))
    ustaw_model(monkeypatch, f"## Facts\n- {fakt}\nTitle: Warehouse")
    p.sync_turn(pytanie, "OK")
    p.sync_turn(fakt, "OK")
    p._obieg_ciszy(time.time() + PO_CISZY)
    zrodlo, = (sk.root / "zrodla/rozmowy").glob("*.md")
    obce = "Weekend delivery is cancelled."
    def kompiluj(system, user):
        assert fakt in user
        return json.dumps(wynik(sciezka="pojecia/weekend", typ="pojecie", tytul="Weekend", tresc=obce, streszczenie=obce))
    raport = k.Kompilacja(sk, kompiluj).uruchom()
    assert not sk.istnieje("pojecia/weekend") and not raport.get("odlozone") and not raport["bledy"]
    cel, = raport["notatki"]
    n = sk.wczytaj(cel)
    assert fakt in n.tresc and obce not in n.tresc and zrodlo.stem in n.fm["zrodlo"]
    czytelnik = dostawca(home, "przywracanie-faktu")
    try:
        assert "Nowak" in czytelnik.prefetch(pytanie)
    finally:
        czytelnik.shutdown()


def test_dwie_krotkie_wiadomosci_z_ustaleniem(srodowisko, monkeypatch):
    _, _, sk, p = srodowisko
    m = ustaw_model(monkeypatch, "## Fakty\n- Kurier to InPost, a magazyn jest w Opolu.\nTytuł: Kurier i magazyn")
    for sid, wiadomosci in (("ustalenia", ("Kurier to InPost.", "Magazyn w Opolu.")), ("powitanie", ("hej", "co tam?"))):
        for tekst in wiadomosci:
            p.sync_turn(tekst, "Ok.", session_id=sid)
    p._obieg_ciszy(time.time() + PO_CISZY)
    assert len(m.wolania) == 1 and "InPost" in m.wolania[0] and len(szkice(sk)) == 1


def test_brak_ustalen_zamyka_rozmowe_bez_szkicu(srodowisko, monkeypatch):
    _, _, sk, p = srodowisko
    m = ustaw_model(monkeypatch, "Brak ustaleń.")
    p.sync_turn("napisz maila, że zamówienie będzie jutro", "Dzień dobry, " + "zamówienie będzie jutro. " * 10)
    p.sync_turn("a teraz krócej", "Zamówienie będzie jutro.")
    for _ in range(3):
        p._obieg_ciszy(time.time() + PO_CISZY)
    assert len(m.wolania) == 1 and not szkice(sk) and not list((sk.root / "zrodla/rozmowy").glob("*.md"))


def test_linia_z_haslem_nie_zabiera_reszty_ustalen(srodowisko, monkeypatch):
    _, _, sk, p = srodowisko
    m = ustaw_model(monkeypatch, f"## Fakty\n- Hasło do panelu: Kot12345\n- {FAKT}\nTytuł: Magazyn")
    rozmowa(p, "sesja-123")
    p._obieg_ciszy(time.time() + PO_CISZY)
    for folder in ("zrodla/rozmowy", "skrzynka"):
        plik, = (sk.root / folder).glob("*.md")
        tresc = plik.read_text(encoding="utf-8")
        assert "Nowak" in tresc and "Kot12345" not in tresc
    assert len(m.wolania) == 1


def test_decyzja_bez_cytatu_schodzi_do_faktow_a_prosba_znika():
    wiadomosci = [("WŁAŚCICIEL", "Od teraz kurier to InPost."), ("WŁAŚCICIEL", "Napisz maila, że paczka idzie jutro.")]
    wyciag = pl._kontrola_decyzji(
        "## Decyzje\n- Kurier to InPost | cytat: „Od teraz kurier to InPost”\n- Paczka idzie jutro | cytat: „że paczka idzie jutro”\n"
        "- Landing Acme robimy w Astro\n## Otwarte\n- Kiedy start?", wiadomosci)
    assert wyciag == ("## Decyzje\n- WŁAŚCICIEL: „Od teraz kurier to InPost”\n## Fakty\n"
                      "- Landing Acme robimy w Astro (bez potwierdzonego cytatu właściciela)\n## Otwarte\n- Kiedy start?")


def test_wyciag_po_angielsku(srodowisko, monkeypatch):
    _, _, sk, p = srodowisko
    sk.zapisz_plik("user/USER", "# USER\n\n- Language: English\n")
    m = ustaw_model(monkeypatch, "## Owner's rules\n- Reports go out on Friday. | quote: “always send reports on Friday morning” | applies to: everyone\n"
                                 "- Never at night. | quote: “the agent made this up entirely” | applies to: everyone\n"
                                 "## Decyzje\n- Courier is InPost | quote: “From now on the courier is InPost”\nTitle: Reports and courier")
    p.sync_turn("Please always send reports on Friday morning, not on Monday.", "Sure.")
    p.sync_turn("From now on the courier is InPost.", "Noted.")
    p._obieg_ciszy(time.time() + PO_CISZY)
    assert "JĘZYK WŁAŚCICIELA: ANGIELSKI" in m.systemy[0]
    zrodlo, = (sk.root / "zrodla/rozmowy").glob("*-reports-and-courier.md")
    assert w.podziel(zrodlo.read_text(encoding="utf-8"))[1] == (
        "# Conversation extract: Reports and courier\n\n"
        "## Owner's rules\n- Reports go out on Friday. | quote: “always send reports on Friday morning” | applies to: everyone\n"
        "## Decisions\n- Owner: “From now on the courier is InPost”\n"
        "## Facts\n- Never at night. | quote: “the agent made this up entirely” | applies to: everyone (no confirmed quote from the owner)\n")


def test_stary_bufor_z_ustaleniami_czeka_a_pusty_znika(srodowisko, monkeypatch):
    """Po dwóch tygodniach bez komputera rozmowa dalej czeka na wyciąg; bufor bez ustaleń znika po tygodniu."""
    _, home, sk, p = srodowisko
    rozmowa(p, "urlop")
    p.sync_turn("hej", "cześć", session_id="pogawedka")
    dawno = time.time() - 14 * 86400
    for sid in ("urlop", "pogawedka"):
        p._bufor[sid]["ts"] = dawno
        p._zapisz_bufor(sid)
        os.utime(p._plik_bufora(sid), (dawno, dawno))
    monkeypatch.setattr(pl, "_BUFORY_SPRZATNIETE", set())
    po = dostawca(home, "po-urlopie")
    assert po._plik_bufora("urlop").is_file() and not po._plik_bufora("pogawedka").exists()
    m = ustaw_model(monkeypatch)
    po._obieg_ciszy()
    assert len(m.wolania) == 1 and len(szkice(sk)) == 1


def test_zapis_bufora_przez_dwie_instancje_naraz(srodowisko):
    """Dwie instancje tej samej sesji dopisują tury jednocześnie: w pliku są wszystkie."""
    _, home, _, _ = srodowisko
    a, b = dostawca(home, "wspolna"), dostawca(home, "wspolna")
    start = threading.Barrier(2)

    def pisz(p, kto):
        start.wait()
        for i in range(15):
            p.sync_turn(f"wiadomość {kto}{i}", "ok", session_id="wspolna")
    watki = [threading.Thread(target=pisz, args=x) for x in ((a, "a"), (b, "b"))]
    for t in watki:
        t.start()
    for t in watki:
        t.join()
    tury = json.loads(a._plik_bufora("wspolna").read_text(encoding="utf-8"))["tury"]
    assert sorted(t[0] for t in tury) == sorted(f"wiadomość {kto}{i}" for kto in "ab" for i in range(15))


# ---------------------------------------------------------------- raport karty

@pytest.mark.parametrize("poufne", ["Login (demo) sklep@example.invalid", "PIN for delivery 4321",
                                    "| Hasło | PrzykladoweSlowo |", "| **Password** | `ExampleOnly` |"])
def test_odrzucenie_poufnego_raportu_nie_usuwa_jawnego_podsumowania(srodowisko, monkeypatch, poufne):
    root, home, sk, _ = srodowisko
    monkeypatch.setenv("HERMES_HOME", str(home))
    out = root / "paczka/out"
    out.mkdir(parents=True)
    (out / "plik.md").write_text(poufne, encoding="utf-8")
    with sqlite3.connect(root / "kanban.db") as db:
        db.execute("CREATE TABLE tasks(id TEXT PRIMARY KEY, title TEXT, workspace_path TEXT, result TEXT)")
        db.execute("INSERT INTO tasks VALUES ('t_2', 'Sklep', ?, ?)", (str(out.parent), poufne))
    pl.karta_zamknieta(task_id="t_2", assignee="jarvo-web", summary="Wysyłka w piątki.")
    plik, = (sk.root / "skrzynka").glob("*karta-sklep*.md")
    tresc = plik.read_text(encoding="utf-8")
    assert "Wysyłka w piątki." in tresc and poufne not in tresc
    assert not list((sk.root / "zrodla/karty").glob("*t_2*.md"))


@pytest.mark.parametrize("podsumowanie", ["Wysyłka w piątki.", "Orders ship on Fridays."])
def test_poufna_sciezka_nie_zabiera_podsumowania_i_jawnego_raportu(srodowisko, monkeypatch, podsumowanie):
    root, home, sk, _ = srodowisko
    monkeypatch.setenv("HERMES_HOME", str(home))
    numer = "4111111111111111"  # testowy numer rozpoznawany przez kontrolę szkicu
    out = root / f"paczka-{numer}" / "out"
    out.mkdir(parents=True)
    (out / f"dane-{numer}.md").write_text("Poufna nazwa pliku", encoding="utf-8")
    (out / "dostawa.md").write_text("Odbiór od 9:00.", encoding="utf-8")
    with sqlite3.connect(root / "kanban.db") as db:
        db.execute("CREATE TABLE tasks(id TEXT PRIMARY KEY, title TEXT, workspace_path TEXT)")
        db.execute("INSERT INTO tasks VALUES ('t_3', 'Sklep', ?)", (str(out.parent),))
    pl.karta_zamknieta(task_id="t_3", assignee="jarvo-web", summary=podsumowanie)
    szkic, = (sk.root / "skrzynka").glob("*karta-sklep*.md")
    tresc = szkic.read_text(encoding="utf-8")
    assert podsumowanie in tresc and "t_3-dostawa]]" in tresc and numer not in tresc
    raport, = (sk.root / "zrodla/karty").glob("*t_3*.md")
    assert numer not in raport.name and "Odbiór od 9:00." in raport.read_text(encoding="utf-8")


def test_raport_karty_z_haslem_zostaje_w_karcie(srodowisko, monkeypatch):
    root, home, sk, _ = srodowisko
    monkeypatch.setenv("HERMES_HOME", str(home))
    out = root / "praca/out"
    (out / "pl").mkdir(parents=True)
    tajne = {"a.md": "Panel sklepu, hasło: Tajne1234!", "b.md": "**Hasło:** `Tajne1234`", "c.md": "| Login | admin |\n| Hasło | Tajne1234 |"}
    for nazwa, tresc in {**tajne, "wynik.md": "Strona działa, 12 podstron.", "pl/wynik.md": "Polska wersja, 9 podstron."}.items():
        (out / nazwa).write_text(tresc + "\n", encoding="utf-8")
    with sqlite3.connect(root / "kanban.db") as db:
        db.execute("CREATE TABLE tasks(id TEXT PRIMARY KEY, title TEXT, workspace_path TEXT, result TEXT)")
        db.execute("INSERT INTO tasks VALUES ('t_1', 'Sklep', ?, 'Hasło do panelu: Tajne1234')", (str(root / "praca"),))
    pl.karta_zamknieta(task_id="t_1", assignee="jarvo-web", summary="Sklep wgrany, 12 podstron.")
    skopiowane = {f.name: f.read_text(encoding="utf-8") for f in (sk.root / "zrodla/karty").glob("*t_1*.md")}
    assert sorted(skopiowane.values()) == ["Polska wersja, 9 podstron.\n", "Strona działa, 12 podstron.\n"]
    plik, = (sk.root / "skrzynka").glob("*karta-sklep*.md")
    tresc = plik.read_text(encoding="utf-8")
    assert "Sklep wgrany, 12 podstron." in tresc and "Tajne1234" not in tresc and "zostają w karcie): 4" in tresc
    assert not any("Tajne1234" in f.read_text(encoding="utf-8", errors="replace") for f in sk.root.rglob("*.md"))


@pytest.mark.parametrize("tekst", ["hasło zmienione, następne 2026-10-01", "Hasło jest wymagane na 3 stronach", "password is required",
                                   "Hasło to 12-znakowy ciąg", "formularz hasła: https://example.com/reset/12",
                                   "| Hasło | Rola |\n| --- | --- |\n| zmienione | redaktor |", "Hasło: w sejfie",
                                   "Password reset: works on mobile", "Login flow: OAuth", "Token budget: 2500", "login 2FA"])
def test_opis_hasla_to_nie_haslo(tekst):
    assert w.sprawdz_wpisy([tekst], 600) == [tekst]


@pytest.mark.parametrize("dane", ["Login (demo) sklep@example.invalid", "PIN for delivery 4321", "| Hasło | Przyklad |"])
def test_dane_dostepowe_nie_zastepuja_kluczy_notatki(sk, dane):
    rel = "pojecia/audyt strony"
    w.zapisz_klucze(sk, {rel: {"slowa": ["inspekcja"]}})
    assert w.zapisz_klucze(sk, {rel: {"pytania": [dane]}}) == [rel]
    assert w.czytaj_klucze(sk)[rel] == {"pytania": [], "slowa": ["inspekcja"]}
    assert dane not in (sk.root / w.PLIK_KLUCZY).read_text(encoding="utf-8")

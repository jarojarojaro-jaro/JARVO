"""Strażnik zgód: dokładne cele kasowania (klamry, całe drzewo), odczyt gita, granice zapisu w `bash -c` i maskowanie
wyników o dowolnej głębokości. Wartości kluczy są udawane i składane w kodzie."""
from __future__ import annotations

import json

import pytest
from test_zgody import akcja, bez_czlowieka, hak, sr, tryb_pracy, ustaw_tryb, z  # noqa: F401  (sr to fixture)

K = z._K
KLUCZ = "Udawany" + "K7m9" * 6                     # bez przedrostka znanego dostawcy: zna go tylko sejf
WZORZEC = "sk-" + "proj-" + "A1b2" * 10            # poznaje go sam wzorzec


# ------------------------------------------------------------------------------------------------ klamry jak w bashu

@pytest.mark.parametrize("wzor,wynik", [
    ("{01..3}", "01 02 03"), ("d{08..11}", "d08 d09 d10 d11"), ("{3..01}", "03 02 01"), ("{-01..1}", "-01 000 001"),
    ("{5..-05..5}", "005 000 -05"), ("{-1..01}", "-1 00 01"), ("{01..10..04}", "01 05 09"), ("{-0..1}", "0 1"),
    ("{8..11}", "8 9 10 11"), ("{+1..3}", "1 2 3"), ("{1..5..+2}", "1 3 5"), ("{+01..3}", "1 2 3"),
    ("{1..+03}", "1 2 3"), ("{+001..-1}", "1 0 -1"), ("{+1..03}", "01 02 03"), ("{+10..08}", "010 009 008"),
    ("{+-1..3}", "{+-1..3}"), ("{+a..c}", "{+a..c}"),
])
@pytest.mark.linux_only
@pytest.mark.wymaga_bash
def test_zakres_w_klamrach_jak_w_bashu(wzor, wynik):
    from conftest import uruchom_bash
    assert z._klamry(wzor) == wynik.split()
    assert uruchom_bash("-c", f"echo {wzor}").stdout.split() == wynik.split()


def test_kasowanie_ocenia_te_pliki_ktore_skasuje_powloka(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "auto")
    for kat, repo in (("zera", "02"), ("plus", "2")):
        (sr.poza / kat / repo / ".git").mkdir(parents=True)
    for kat, zakres, skasuje in (("zera", "{01..03}", True), ("zera", "{+1..03}", True), ("zera", "{1..3}", False),
                                 ("plus", "{+01..3}", True), ("plus", "{+1..3}", True), ("plus", "{3..5}", False)):
        w = hak("terminal", command=f"rm -rf {(sr.poza / kat).as_posix()}/{zakres}")
        assert (akcja(w) == "block" and "repozytorium git" in w["message"]) if skasuje else w is None, (kat, zakres, w)
    # kadry filmu to zwykłe sprzątanie, a zakres dłuższy, niż umiemy policzyć, nie udaje pustego
    assert hak("terminal", command="rm -f kadr{0001..0300}.png") is None
    w = hak("terminal", command="rm -rf kadr{1..5000}")
    assert akcja(w) == "block" and "nie da się ustalić" in w["message"]


# ------------------------------------------------------------------------------------------------ repozytorium w drzewie

def test_repozytorium_gleboko_i_za_wieloma_katalogami(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "auto")
    baza = sr.poza / "duzy"
    for i in range(3200):
        (baza / f"a{i}").mkdir(parents=True)
    assert hak("terminal", command=f"rm -rf {baza.as_posix()}") is None
    repo = baza / "a7/b/c/d/e/f/g/projekt"
    (repo / ".git").mkdir(parents=True)
    w = hak("terminal", command=f"rm -rf {baza.as_posix()}")
    assert akcja(w) == "block" and "repozytorium git" in w["message"] and "projekt" in w["message"]


def test_katalog_niesprawdzony_do_konca_nie_przechodzi(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "auto")
    (sr.poza / "duzy").mkdir()
    monkeypatch.setattr(z, "_SKAN_CZAS_S", -1.0)
    w = hak("terminal", command=f"rm -rf {(sr.poza / 'duzy').as_posix()}")
    assert akcja(w) == "block" and "za duży" in w["message"] and "po podkatalogu" in w["message"]


# ------------------------------------------------------------------------------------------------ odczyt gita

def test_git_z_opcja_uruchamiajaca_program_nie_jest_odczytem(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "projekt")
    for p in ("grep --open=sh TODO", "grep --open-files=sh TODO", "grep --op=sh TODO", "grep -Osh TODO",
              "grep -nOsh TODO", "diff --ext", "diff --out=plik", "log --output=plik"):
        assert akcja(hak("terminal", command=f"git {p}")) == "approve", p
    for p in ("grep -n TODO", "grep -eOK plik", "grep --only-matching TODO", "grep --exclude-standard TODO",
              "log --oneline -5", "log -SOPCJA", "diff --stat -- plik", "status"):
        assert hak("terminal", command=f"git {p}") is None, p


# ------------------------------------------------------------------------------------------------ zapis w bash -c

@pytest.mark.parametrize("owijka", ["bash -c '{}'", "sh -lc '{}'", "eval '{}'", "bash <<'EOF'\n{}\nEOF",
                                    "nice bash -c '{}'"])
def test_zapis_w_kodzie_powloki_ma_granice_zapisu_wprost(sr, monkeypatch, owijka):
    """Specjalista ma `bash -c` zatwierdzone z góry (298/2), więc kod w środku nie może wyjść poza jego katalogi."""
    ws = bez_czlowieka(sr, monkeypatch, "kanban")
    for polecenie in (f"echo x > {sr.poza.as_posix()}/cudzy.txt", f"echo x >> {sr.home.as_posix()}/config.yaml",
                      f"mkdir -p {sr.poza.as_posix()}/a"):
        wprost, w = hak("terminal", command=polecenie), hak("terminal", command=owijka.format(polecenie))
        assert akcja(wprost) == akcja(w) == "block", (polecenie, w)
    for polecenie in (f"mkdir -p {ws.as_posix()}/out && echo x > {ws.as_posix()}/out/a.txt", "ls -la 2>/dev/null | wc -l",
                      "npm test"):
        assert hak("terminal", command=owijka.format(polecenie)) is None, polecenie


# ------------------------------------------------------------------------------------------------ maskowanie

@pytest.fixture
def sejf(sr, monkeypatch):
    plik = sr.tmp / "sejf.env"
    plik.write_text(f"USLUGA_TOKEN={KLUCZ}\n", encoding="utf-8")
    monkeypatch.setattr(K, "_SEJF", [K.Sejf(zrodla=lambda: ([], [str(plik)]))])
    K._MASKOWANE.clear()
    return plik


def zagniezdzone(tresc, poziomow):
    for i in range(poziomow):
        tresc = {"a": tresc, "n": i} if i % 2 else [tresc, i]
    return tresc


@pytest.mark.parametrize("poziomow", [0, 3, 63, 64, 65, 200, 20_000])
def test_klucz_gleboko_w_wyniku_jest_ukryty_jak_na_wierzchu(sejf, poziomow):
    wynik = K.maskuj_wynik(zagniezdzone({"t": f"a {KLUCZ} b {WZORZEC}", "ok": True}, poziomow))
    for i in reversed(range(poziomow)):
        wynik = wynik["a"] if i % 2 else wynik[0]
    assert wynik["ok"] is True and "[klucz ukryty: USLUGA_TOKEN]" in wynik["t"]
    assert KLUCZ not in wynik["t"] and WZORZEC not in wynik["t"]


@pytest.mark.parametrize("poziomow", [100, 200_000])
def test_klucz_gleboko_w_tekscie_json(sejf, poziomow):
    tekst = "[" * poziomow + json.dumps({"t": f"a {KLUCZ} b {WZORZEC}"}) + "]" * poziomow
    nowy = K.hak_wyniku(tool_name="x", result=tekst)
    assert nowy and KLUCZ not in nowy and WZORZEC not in nowy and nowy.startswith("[" * 50)


def test_klucz_w_krotce_i_w_nazwie_pola(sejf):
    wspolny = {"t": KLUCZ}
    wynik = K.maskuj_wynik({"k": (KLUCZ, [KLUCZ]), KLUCZ: 1, f"{KLUCZ} ": 2, "w": [wspolny, wspolny], "b": b"\x00", "n": None})
    assert KLUCZ not in repr(wynik) and isinstance(wynik["k"], tuple) and wynik["b"] == b"\x00" and wynik["n"] is None
    assert len(wynik) == 6 and sorted(v for v in wynik.values() if isinstance(v, int)) == [1, 2]
    petla = [KLUCZ]
    petla.append(petla)
    assert KLUCZ not in K.maskuj_wynik(petla)[0]


@pytest.mark.parametrize("zawodzi", ["maskuj_wartosci", "maskuj_wzorce"])
def test_awaria_maskowania_nie_oddaje_oryginalu(sejf, monkeypatch, zawodzi):
    """Napis, którego nie dało się zamaskować, znika; liczby, budowa wyniku i zdrowe napisy zostają."""
    prawdziwa = getattr(K, zawodzi)

    def zepsuta(tekst, *a, **k):
        if "zepsuj" in tekst:
            raise RuntimeError("awaria")
        return prawdziwa(tekst, *a, **k)

    monkeypatch.setattr(K, zawodzi, zepsuta)
    tekst = f"zepsuj {KLUCZ} {WZORZEC}"
    for wynik in (tekst, json.dumps({"b": tekst}), json.dumps({"b": tekst, "o": "data:image/png;base64,AAAA"}),
                  {"a": [{"b": tekst}], "n": 1, "ok": "zdrowy"}, [tekst, 1]):
        po = K.maskuj_wynik(wynik)
        opis = json.dumps(po, ensure_ascii=False)
        assert KLUCZ not in opis and WZORZEC not in opis and K.UKRYTE_PO_AWARII in opis, wynik
        if isinstance(wynik, dict):
            assert po["n"] == 1 and po["ok"] == "zdrowy"
    assert K.middleware(args={}, next_call=lambda a: [tekst]) == [K.UKRYTE_PO_AWARII]


def test_nowy_klucz_w_sejfie_maskuje_takze_wynik_z_pamieci(sejf):
    nowy = "Drugi" + "Q4w8" * 6
    wynik = K.maskuj_wynik(f"{KLUCZ} {nowy}")
    assert nowy in wynik and K.maskuj_wynik(wynik) == wynik
    sejf.write_text(f"USLUGA_TOKEN={KLUCZ}\nDRUGI_TOKEN={nowy}\n", encoding="utf-8")
    assert nowy not in K.maskuj_wynik(wynik)

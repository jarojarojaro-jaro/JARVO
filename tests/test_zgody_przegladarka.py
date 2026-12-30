"""Zakup i usunięcie konta w kodzie przeglądarki (`browser_exec`), kasowanie za owijką zmieniającą katalog i tryb zgód,
którego chwilowo nie da się odczytać."""
import json
import os

import pytest
from test_zgody import akcja, hak, sr, ustaw_tryb, z  # noqa: F401  (sr to fixture)

PLATNE = [
    "js(\"[...document.querySelectorAll('button')].find(b => b.innerText.includes('Kup teraz')).click()\")",
    "# Zapłać\nclick_at_xy(640, 410)", "click_at_xy(*srodek('Kupuję i płacę'))",
    "js(\"document.querySelector('#placeOrder').click()\")", "js(\"document.forms.checkout.submit()\")",
    "js(\"document.querySelector('button[name=pay_now]').click()\")",
    "js(\"znajdz('Zap\\u0142a\\u0107').click()\")", "js(\"znajdz('Zap\\u{142}a\\u{107}').click()\")",
    "js(\"znajdz('Pay now').focus()\")\npress_key('Enter')",
    "cdp('Input.dispatchMouseEvent', type='mousePressed')  # Buy now",
    "js(\"fetch('/api/checkout', {method: 'POST', body: koszyk})\")",
    "js(\"fetch('https://sklep.example/api/payments', {method: 'POST', body: koszyk})\")",
    "fill_input('#cardNumber', '4242 4242 4242 4242 12/29')", "fill_input('#cardNumber', '4222 2222 2222 2')",
    "fill_input('#cardNumber', '4222222222222 12/29')", "fill_input('#cardNumber', '3056 930902 5904')",
    "fill_input('[autocomplete=cc-number]', '4242424242424242')",
    "fill_input('#cardNumber', '４２４２4242 4242 4242 4242４２')",
]
KONTO = ["js(\"znajdz('Usuń konto').click()\")", "js(\"document.querySelector('#deleteAccount').click()\")",
         "click_at_xy(*srodek('Delete your account permanently'))", "click_at_xy(*srodek('Usunąć moje konto?'))"]
ZWYKLE = [
    "new_tab('https://sklep.pl/kup/rower')\nwait_for_load()\nprint(js('document.body.innerText'))",
    "goto_url('https://sklep.pl/checkout/pay?id=1')\nclick_at_xy(20, 30)  # zgoda na ciasteczka",
    "print(js(\"[...document.querySelectorAll('.cena')].map(x => x.innerText + ' Kup teraz')\"))",
    "fill_input('#szukaj', 'jak zapłacić w Vinted')\npress_key('Enter')",
    "js(\"document.querySelector('.product-card').click()\")\nprint('5901234123457')",
    "js(\"document.querySelector('.product-card').click()\")\nprint('30569309025905', 1766873000000)",
    "js(\"fetch('/api/search', {method: 'POST', body: q})\")", "fill_input('#cardNumber', '１２３４５６７８９０１２３４５６')",
    "click_at_xy(*srodek('Załóż konto'))", "",
]


def skrypt(kod):
    return hak("browser_exec", code=kod, session="zadanie")


@pytest.mark.parametrize("tryb", ["auto", "projekt", "pytaj"])
def test_skrypt_pyta_o_zakup_i_usuniecie_konta(sr, monkeypatch, tryb):  # noqa: F811
    ustaw_tryb(monkeypatch, tryb)
    for kod in PLATNE + KONTO:
        w1, w2 = skrypt(kod), skrypt(kod)
        assert akcja(w1) == "approve" and w1["rule_key"] != w2["rule_key"], (kod, w1)      # „zawsze” nic nie zapamięta
        rodzaj = "usunięcie konta (" if kod in KONTO else "płatność albo zakup ("
        assert w1["message"].startswith(f"jarvo-zgody (tryb {tryb}): {rodzaj}skrypt przeglądarki "), w1
        assert "Zgoda = Twoje „tak”" in w1["message"]
    for kod in ZWYKLE:
        assert skrypt(kod) is None, (kod, skrypt(kod))


def test_numer_karty_ze_skryptu_nie_trafia_do_prosby(sr, monkeypatch):  # noqa: F811
    ustaw_tryb(monkeypatch, "auto")
    w = skrypt("fill_input('#cardNumber', '4242 4242 4242 4242')")
    assert "[numer]" in w["message"] and "4242" not in w["message"]


@pytest.mark.parametrize("zmienna,wartosc", [("HERMES_KANBAN_TASK", "t_1234abcd"), ("HERMES_CRON_SESSION", "1"),
                                             ("HERMES_DELEGATED_CHILD_CONTEXT", "1")])
def test_skrypt_bez_wlasciciela_nie_kupuje(sr, monkeypatch, zmienna, wartosc):  # noqa: F811
    monkeypatch.setenv(zmienna, wartosc)
    for kod in PLATNE + KONTO:
        w = skrypt(kod)
        assert akcja(w) == "block" and "bez kliknięć" in w["message"], (kod, w)
    for kod in ZWYKLE:
        assert skrypt(kod) is None, kod


def test_skrypt_pod_yolo_i_przy_platnosci_na_polecenie(sr, monkeypatch):  # noqa: F811
    ustaw_tryb(monkeypatch, "auto")
    monkeypatch.setattr(z, "_platnosc_na_polecenie", lambda: True)       # dotyczy Komputera i telefonu
    assert all(akcja(skrypt(k)) == "approve" for k in PLATNE + KONTO)
    monkeypatch.setattr(z, "_yolo", lambda: True)
    assert all(akcja(skrypt(k)) == "block" for k in PLATNE + KONTO) and skrypt(ZWYKLE[0]) is None


# ------------------------------------------------------------------------------------------------ katalog programu

KASUJE = [
    "env -CDOM rm -rf .ssh", "env -C DOM rm -rf .ssh", "env -iC DOM rm -rf .ssh", "env --chdir=DOM rm -rf .ssh",
    "env --chdir DOM rm -rf .ssh", "sudo -D DOM rm -rf .ssh", "sudo -nDDOM rm -rf .ssh", "sudo --chdir=DOM rm -rf .ssh",
    "sudo -u ja nice -n 5 env -C DOM rm -rf .ssh", "uv run --directory DOM rm -rf .ssh",
    "uv run --directory=DOM rm -rf .ssh", "uv --directory DOM run rm -rf .ssh", "poetry -C DOM run rm -rf .ssh",
    "poetry -CDOM run rm -rf .ssh", "cd DOM && env -C dev rm -rf projekt-a", 'env -C"$NIEZNANE" rm -rf build',
    'uv --directory="$NIEZNANE" run rm -rf ~', 'uv run --python="$NIEZNANE" rm -rf ~',
    'uv run "--python=$NIEZNANE" rm -rf ~/dev', 'pdm run --project="$NIEZNANE" rm -rf ~',
    'uv run --directory="$NIEZNANE" rm -rf build',
    "bash -s foo <<'EOF'\nrm -rf ~\nEOF", "sh -s foo bar <<<'rm -rf ~/dev'", "bash -es -- foo <<'EOF'\nrm -rf ~/dev\nEOF",
    "bash -o pipefail -s \"$NIEZNANE\" <<'EOF'\nrm -rf ~/dev\nEOF", "bash -euo pipefail -c 'rm -rf ~/dev'",
    "bash -c -- 'rm -rf ~/dev'",
    "python3 -c 'import subprocess; subprocess.run([\"rm\", \"-rf\", \"dev\"], cwd=\"DOM\")'",
    "python3 -c 'import os, shutil; os.chdir(\"DOM\"); shutil.rmtree(\"dev\")'",
]
SPRZATA = [
    "env -CPROJ rm -rf build", "env -C PROJ A=1 rm -rf dist", "env -C PROJ/src rm -rf __pycache__",
    "sudo -D PROJ rm -rf build", "uv run --directory PROJ rm -rf dist", "uv --directory PROJ run python -c 'print(1)'",
    "env A=1 make -C DOM test && rm -rf build", 'uv --directory="$NIEZNANE" run pytest -q',
    'uv run --directory="$NIEZNANE" rm -rf PROJ/build', 'uv run --python="$NIEZNANE" rm -rf build',
    "poetry -CPROJ run rm -rf dist", "bash -s foo <<'EOF'\nrm -rf PROJ/build\nEOF", "bash -s foo <<'EOF'\necho $1\nEOF",
    "bash PROJ/skrypt.sh foo <<'EOF'\nrm -rf ~\nEOF",
    "python3 -c 'import subprocess; subprocess.run([\"rm\", \"-rf\", \"build\"], cwd=\"PROJ\")'",
]


@pytest.mark.parametrize("polecenie,kasuje", [(p, True) for p in KASUJE] + [(p, False) for p in SPRZATA])
def test_kasowanie_liczone_od_katalogu_programu(sr, monkeypatch, polecenie, kasuje):  # noqa: F811
    ustaw_tryb(monkeypatch, "auto")
    for kat in (sr.dom / ".ssh", sr.dom / "dev" / "projekt-a" / ".git", sr.proj / ".git", sr.proj / "build"):
        kat.mkdir(parents=True)
    w = hak("terminal", command=polecenie.replace("DOM", sr.dom.as_posix()).replace("PROJ", sr.proj.as_posix()))
    assert (akcja(w) == "block" and "masowe kasowanie" in w["message"]) if kasuje else w is None, (polecenie, w)


# ------------------------------------------------------------------------------------------------ tryb i lista z pliku

def _nieczytelny(monkeypatch, plik):
    """Plik jest, ale odczyt się nie udaje (blokada innego procesu, prawa, dysk)."""
    stare = type(plik).read_text

    def read_text(self, *a, **kw):
        if self == plik:
            raise PermissionError(13, "zajęty")
        return stare(self, *a, **kw)
    monkeypatch.setattr(type(plik), "read_text", read_text)
    return lambda: monkeypatch.setattr(type(plik), "read_text", stare)


def test_blad_odczytu_trybu_nie_wylacza_pytan(sr, monkeypatch):  # noqa: F811
    monkeypatch.setattr(z, "DOMYSLNY_TRYB", "auto")
    plik = z.sciezka_stanu(sr.home)
    assert z.tryb_zgod() == ("auto", "domyślny")
    plik.parent.mkdir(parents=True)
    plik.write_text(json.dumps({"tryb": "projekt"}), encoding="utf-8")
    napraw = _nieczytelny(monkeypatch, plik)
    assert z.tryb_zgod()[0] == "pytaj"                    # nie wiadomo, co ustawił właściciel
    assert akcja(hak("write_file", path=str(sr.proj / "x.txt"), content="x")) == "approve"
    napraw()
    assert z.tryb_zgod()[0] == "projekt"                  # błędu nie pamięta
    plik.write_text(json.dumps({"tryb": "auto", "zmieniono": "x"}), encoding="utf-8")
    napraw = _nieczytelny(monkeypatch, plik)
    assert z.tryb_zgod()[0] == "projekt"                  # ostatni znany
    napraw()
    assert z.tryb_zgod()[0] == "auto"
    plik.write_text('{"tryb": "pro', encoding="utf-8")
    assert z.tryb_zgod()[0] == "auto"                     # urwany zapis: też ostatni znany
    z._STAN_CACHE.clear()
    assert z.tryb_zgod()[0] == "pytaj"
    plik.unlink()
    assert z.tryb_zgod() == ("auto", "domyślny")


@pytest.mark.skipif(os.name == "nt", reason="dowiązanie do samego siebie")
def test_blad_inny_niz_brak_pliku_to_nie_domyslny_tryb(sr, monkeypatch):  # noqa: F811
    monkeypatch.setattr(z, "DOMYSLNY_TRYB", "auto")
    plik = z.sciezka_stanu(sr.home)
    plik.parent.mkdir(parents=True)
    plik.symlink_to(plik)
    assert z.tryb_zgod()[0] == "pytaj"


@pytest.mark.parametrize("dane", [{}, [], {"tryb": "pytajj"}, {"tryb": None}, {"tryb": "pelny"}])
def test_bledny_tryb_w_poprawnym_json_nie_zezwala_na_prace(sr, monkeypatch, dane):  # noqa: F811
    monkeypatch.setattr(z, "DOMYSLNY_TRYB", "auto")
    plik = z.sciezka_stanu(sr.home)
    plik.parent.mkdir(parents=True)
    plik.write_text('{"tryb":"projekt"}', encoding="utf-8")
    assert z.tryb_zgod()[0] == "projekt"
    plik.write_text(json.dumps(dane), encoding="utf-8")
    assert z.tryb_zgod()[0] == "projekt"
    z._STAN_CACHE.clear()
    assert akcja(hak("write_file", path=str(sr.proj / "x.txt"), content="x")) == "approve"
    plik.write_text('{"tryb":"auto"}', encoding="utf-8")
    assert z.tryb_zgod()[0] == "auto"


def test_lista_prywatnych_numerow_po_bledzie_odczytu(sr, monkeypatch):  # noqa: F811
    plik = sr.dane / "lista.json"
    a = "a" * 64
    plik.write_text(json.dumps({"sha256_9": [a]}), encoding="utf-8")
    monkeypatch.setattr(z, "_NUMERY_CACHE", {})
    napraw = _nieczytelny(monkeypatch, plik)
    z._lista_z_pliku(plik, "sha256_9")
    napraw()
    assert z._lista_z_pliku(plik, "sha256_9") == {a}    # bez zmiany pliku czyta od nowa
    plik.write_text(json.dumps({"sha256_9": [a, "b" * 64]}), encoding="utf-8")
    _nieczytelny(monkeypatch, plik)
    assert z._lista_z_pliku(plik, "sha256_9") == {a}

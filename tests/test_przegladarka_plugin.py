"""Wtyczka jarvo-przegladarka (komputer/przegladarka_plugin): narzędzie browser_vault_new_login (nowe konto agenta
z hasłem, które tworzy i trzyma sejf Hermesa; kanał browser_vault 1.0.8 z przypięciem sesji, odczytem kontrolnym
i zdjęciem stempli; hasło nigdy w wyniku ani w dzienniku)."""
from __future__ import annotations

import contextlib
import json
import os
import re
import sys
import types

import pytest
import yaml

from conftest import REPO, load_script

W = load_script("komputer/przegladarka_plugin/__init__.py", "jarvo_przegladarka_plugin")

ORIGIN = "https://www.drivendata.org"


class AtrapaSejfu:
    """agent.vault_store.get_vault_store(): wpisy w pamięci, `blad` = sejf zablokowany albo niedostępny."""

    def __init__(self, blad: Exception | None = None):
        self.wpisy, self.blad = {}, blad

    def add_item(self, kind, label, secret, origin=None):
        if self.blad:
            raise self.blad
        uchwyt = f"vault_{len(self.wpisy) + 1:012d}"
        self.wpisy[uchwyt] = {"kind": kind, "label": label, "origin": origin, **secret}
        return types.SimpleNamespace(id=uchwyt)

    def remove_item(self, item_id):
        return self.wpisy.pop(item_id, None) is not None


class AtrapaStrony:
    """Strona rejestracji: widoczne pola z inspekcji Hermesa i wpis tylko przez sekretny kanał (gniazdo nadzorcy)."""

    def __init__(self, pola, origin=ORIGIN):
        self.pola, self.origin, self.wartosci, self.zwykle, self.sekretne = pola, origin, {}, [], []

    def eval_js(self, tid, wyrazenie):                       # kanał zwykły: tylko inspekcja, nigdy sekret
        self.zwykle.append(wyrazenie)
        return {"success": True, "result": json.dumps(self.pola)}

    def eval_js_secret(self, tid, wyrazenie):
        self.sekretne.append(wyrazenie)
        wpisy = json.loads(wyrazenie.split("FILL:", 1)[1])
        typy = {p["index"]: p["type"] for p in self.pola}
        for w in wpisy:
            if typy.get(w["index"]) == "password":
                self.wartosci[w["index"]] = w["value"]
        return {"success": True, "result": json.dumps({"filled": len(self.wartosci)})}


def _pole(index, typ, nazwa=""):
    return {"index": index, "type": typ, "name": nazwa, "label": "", "autocomplete": "", "formIndex": 0}


@pytest.fixture()
def hermes(monkeypatch):
    """Atrapa modułów Hermesa 1.0.8, których używa narzędzie: sejf, klasyfikator pól, redakcja i plumbing browser_vault."""
    stan = types.SimpleNamespace(sejf=AtrapaSejfu(), strona=None, redakcja=[], ogrodzenie=0,
                                 przypiecia=0, zdjete_stemple=[], odczyty=[], odmowa_kanalu=None,
                                 wynik_odczytu=None)

    class LoginControl(types.SimpleNamespace):
        @classmethod
        def from_dict(cls, r):
            return cls(index=int(r["index"]), type=str(r.get("type") or ""))

    def scrub(text, secret):
        for v in secret.values():
            text = text.replace(v, "[REDACTED]")
        return text

    def ogrodzenie(tid, fn):
        stan.ogrodzenie += 1
        return fn()

    @contextlib.contextmanager
    def przypiecie(tid, page):
        stan.przypiecia += 1
        yield stan.odmowa_kanalu

    @contextlib.contextmanager
    def stemple(tid, nonce):
        try:
            yield
        finally:
            stan.zdjete_stemple.append(nonce)

    def read_back(tid, fills, nonce, page_origin):
        stan.odczyty.append((tid, len(fills), nonce, page_origin))
        return stan.wynik_odczytu if stan.wynik_odczytu is not None else {"success": True, "landed": len(fills)}

    bv = types.SimpleNamespace(
        _focus_bound_origin=lambda tid, origin, kind: None,
        _current_page_check=lambda tid: types.SimpleNamespace(origin=stan.strona.origin, session="s1", page=None)
        if stan.strona else None,
        _unreadable_page_refusal=lambda tid, msg: {"success": False, "error_type": "brak_strony", "error": msg},
        _pinned_page_session=przypiecie,
        _stamps_removed=stemple,
        _read_back=read_back,
        _eval_js=lambda tid, e: stan.strona.eval_js(tid, e),
        _eval_js_secret=lambda tid, e: stan.strona.eval_js_secret(tid, e),
        _parse_json_result=lambda raw: json.loads(raw) if isinstance(raw, str) else raw,
        _fenced_page_op=ogrodzenie, _check_vault_available=lambda: True)
    moduly = {
        "tools": types.SimpleNamespace(browser_vault_tool=bv), "tools.browser_vault_tool": bv,
        "agent": types.SimpleNamespace(),
        "agent.vault_store": types.SimpleNamespace(get_vault_store=lambda: stan.sejf, scrub_secret_from_text=scrub),
        "agent.redact": types.SimpleNamespace(register_vault_redaction_value=stan.redakcja.append),
        "agent.vault_login_classifier": types.SimpleNamespace(
            LoginControl=LoginControl, build_inspection_js=lambda nonce: f"INSPECT:{nonce}",
            build_fill_js=lambda fills, expected_origin, nonce="": "FILL:" + json.dumps(fills)),
    }
    for nazwa, modul in moduly.items():
        monkeypatch.setitem(sys.modules, nazwa, modul)
    return stan


def _wywolaj(stan, caplog, **args):
    with caplog.at_level("DEBUG"):
        return json.loads(W.obsluz_nowe_konto(args, task_id="t1"))


def test_nowe_konto_zapisuje_haslo_dla_originu_i_wypelnia_oba_pola(hermes, caplog):
    hermes.strona = AtrapaStrony([_pole(0, "email", "email"), _pole(1, "password", "password"),
                                  _pole(2, "password", "password2"), _pole(3, "text", "username")])
    wynik = _wywolaj(hermes, caplog, identifier="agentjarvo@gmail.com", label="DrivenData")
    (uchwyt, wpis), = hermes.sejf.wpisy.items()
    haslo = wpis["password"]
    assert wynik == {"success": True, "handle": uchwyt, "origin": ORIGIN, "identifier": "agentjarvo@gmail.com",
                     "wypelnione_pola": 2, "next": W.DALEJ}
    assert wpis == {"kind": "login", "label": "DrivenData", "origin": ORIGIN, "identifier_type": "email",
                    "identifier": "agentjarvo@gmail.com", "password": haslo}
    assert hermes.strona.wartosci == {1: haslo, 2: haslo}                # hasło i powtórzenie, pola tekstowe nie
    assert hermes.redakcja == [haslo] and hermes.ogrodzenie == 1
    assert hermes.przypiecia == 1 and len(hermes.zdjete_stemple) == 1 and len(hermes.odczyty) == 1
    assert len(haslo) == W.DLUGOSC and re.search(r"[a-z]", haslo) and re.search(r"[A-Z]", haslo) \
        and re.search(r"\d", haslo) and any(z in W.SYMBOLE for z in haslo)
    # hasło tylko w sejfie i w sekretnym kanale: nie w wyniku, nie w zwykłym eval, nie w dzienniku
    assert haslo not in json.dumps(wynik) and not any(haslo in e for e in hermes.strona.zwykle)
    assert haslo in hermes.strona.sekretne[0] and haslo not in caplog.text


def test_nowe_konto_bez_pola_hasla_nic_nie_zapisuje(hermes, caplog):
    hermes.strona = AtrapaStrony([_pole(0, "email", "email"), _pole(1, "text", "username")])
    wynik = _wywolaj(hermes, caplog, identifier="agentjarvo")
    assert wynik["success"] is False and wynik["error_type"] == "brak_pola_hasla" and ORIGIN in wynik["error"]
    assert hermes.sejf.wpisy == {} and hermes.strona.sekretne == [] and hermes.redakcja == []
    assert len(hermes.zdjete_stemple) == 1


def test_nowe_konto_sejf_zablokowany_bez_hasla_w_bledzie(hermes, caplog, monkeypatch):
    hermes.strona = AtrapaStrony([_pole(0, "password")])
    przechwycone = []
    prawdziwe = W.nowe_haslo
    monkeypatch.setattr(W, "nowe_haslo", lambda *a: przechwycone.append(prawdziwe(*a)) or przechwycone[-1])
    hermes.sejf.blad = RuntimeError("vault file could not be decrypted (key mismatch or corruption)")
    wynik = _wywolaj(hermes, caplog, identifier="agentjarvo@gmail.com")
    assert wynik["success"] is False and wynik["error_type"] == "sejf_niedostepny" and "decrypted" in wynik["error"]
    assert hermes.strona.sekretne == [] and przechwycone[0] not in json.dumps(wynik)


def test_nowe_konto_blad_wpisu_usuwa_wpis_i_nie_pokazuje_hasla(hermes, caplog):
    hermes.strona = AtrapaStrony([_pole(0, "password")])

    def wyciek(tid, wyrazenie):                              # błąd kanału z treścią wyrażenia (z hasłem) w tekście
        raise RuntimeError(f"CDP zerwane przy {wyrazenie}")
    hermes.strona.eval_js_secret = wyciek
    wynik = _wywolaj(hermes, caplog, identifier="agentjarvo@gmail.com", dlugosc=16, znaki=False)
    assert wynik["success"] is False and "usunięto" in wynik["error"] and "[REDACTED]" in wynik["error"]
    assert hermes.sejf.wpisy == {} and len(hermes.redakcja) == 1 and len(hermes.zdjete_stemple) == 1
    haslo = hermes.redakcja[0]
    assert len(haslo) == 16 and haslo.isalnum() and haslo not in json.dumps(wynik) and haslo not in caplog.text


def test_nowe_konto_odrzucenie_odczytu_usuwa_wpis_i_przesuniecie_karty_odmawia(hermes, caplog):
    hermes.strona = AtrapaStrony([_pole(0, "password")])
    hermes.wynik_odczytu = {"success": False, "error_type": "fill_reverted", "error": "The page did not keep the value"}
    wynik = _wywolaj(hermes, caplog, identifier="+48 600 100 200")
    assert wynik["success"] is False and wynik["error_type"] == "fill_reverted" and "usunięto" in wynik["error"]
    assert hermes.sejf.wpisy == {} and len(hermes.zdjete_stemple) == 1
    hermes.odmowa_kanalu = {"success": False, "error_type": "supervisor_required", "error": "The browser moved"}
    wynik2 = _wywolaj(hermes, caplog, identifier="agentjarvo@gmail.com")
    assert wynik2["success"] is False and wynik2["error_type"] == "supervisor_required"


def test_nowe_konto_bez_identyfikatora_i_bez_strony(hermes, caplog):
    assert _wywolaj(hermes, caplog, identifier=" ")["error_type"] == "brak_identyfikatora"
    assert _wywolaj(hermes, caplog, identifier="agentjarvo")["error_type"] == "brak_strony"
    assert hermes.sejf.wpisy == {}


def test_nowe_haslo_dlugosc_w_granicach():
    assert len(W.nowe_haslo(4)) == W.DLUGOSC_MIN and len(W.nowe_haslo(500)) == W.DLUGOSC_MAX
    assert len({W.nowe_haslo() for _ in range(50)}) == 50


def test_rejestracja_tylko_narzedzia_bez_haka_starych_browser(hermes):
    zapisane = {}
    ctx = types.SimpleNamespace(register_hook=lambda nazwa, f: zapisane.setdefault("hook", nazwa),
                                register_tool=lambda **kw: zapisane.update(kw))
    W.register(ctx)
    assert "hook" not in zapisane and zapisane["name"] == W.NOWE_KONTO
    assert zapisane["toolset"] == "browser" and zapisane["check_fn"]() is True
    assert zapisane["schema"]["parameters"]["required"] == ["identifier"]
    assert "browser_vault_fill" not in zapisane["schema"]["description"] and "browser_vault" in zapisane["schema"]["description"]
    manifest = yaml.safe_load((REPO / "komputer" / "przegladarka_plugin" / "plugin.yaml").read_text(encoding="utf-8"))
    assert manifest["provides_tools"] == [W.NOWE_KONTO] and "provides_hooks" not in manifest


HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")


@pytest.mark.skipif(not HERMES_SRC, reason="ustaw JARVO_TEST_HERMES_SRC, aby sprawdzić narzędzie z prawdziwym sejfem "
                                          "i klasyfikatorem Hermesa")
def test_nowe_konto_z_prawdziwym_sejfem_hermesa(monkeypatch, tmp_path, caplog):
    """Prawdziwy VaultStore, skrypty inspekcji i wpisu Hermesa 1.0.8 i redakcja; strona to atrapa gniazda nadzorcy.
    Potem zwykłe browser_vault(action='fill') z uchwytem wpisuje to samo hasło (logowanie po rejestracji)."""
    przed = set(sys.modules)
    monkeypatch.syspath_prepend(HERMES_SRC)
    pytest.importorskip("cryptography")                       # sejf Hermesa szyfruje Fernetem (JARVO_HERMES_PYTHON)
    try:
        from agent import redact, vault_store
        from tools import browser_vault_tool as bv
        sejf = vault_store.VaultStore(base_dir=tmp_path / "vault")
        monkeypatch.setattr(vault_store, "get_vault_store", lambda: sejf)
        pola = [_pole(0, "email", "email"), _pole(1, "password", "password"), _pole(2, "password", "confirm")]
        wpisane = []

        def sekretny(tid, wyrazenie):
            m = re.search(r"const fills = (\[.*?\]);", wyrazenie)
            assert m and json.dumps(ORIGIN) in wyrazenie
            wpisy = json.loads(m.group(1))
            # Hermes przekazuje pola zarówno do zapisu, jak i do późniejszego sprawdzenia ich wartości.
            if "landed" in wyrazenie:
                zgodne = sum(wpisane[-1].get(w["index"]) == w["value"] for w in wpisy)
                return {"success": True, "result": json.dumps({"landed": zgodne, "reverted": len(wpisy) - zgodne})}
            wpisane.append({w["index"]: w["value"] for w in wpisy})
            return {"success": True, "result": json.dumps({"filled": len(wpisane[-1])})}
        strona = getattr(bv, "_CheckedPage")(origin=ORIGIN, session="s1", page=None)
        monkeypatch.setattr(bv, "_focus_bound_origin", lambda tid, origin, kind: strona)
        monkeypatch.setattr(bv, "_current_page_check", lambda tid: strona)
        monkeypatch.setattr(bv, "_holds_checked_session", lambda tid, checked: True)
        monkeypatch.setattr(bv, "_page_backend", lambda tid: None)
        monkeypatch.setattr(bv, "_typing_channel", lambda tid: None)
        monkeypatch.setattr(bv, "_eval_js", lambda tid, e: {"success": True, "result": json.dumps(pola)})
        monkeypatch.setattr(bv, "_eval_js_secret", sekretny)
        monkeypatch.setattr(bv, "_fenced_page_op", lambda tid, fn: fn())
        with caplog.at_level("DEBUG"):
            wynik = json.loads(W.obsluz_nowe_konto({"identifier": "agentjarvo@gmail.com"}, task_id="t1"))
        assert wynik.get("success"), wynik.get("error_type")
        meta = sejf.get_meta(wynik["handle"])
        haslo = sejf.resolve_secret(wynik["handle"])["password"]
        assert wynik["success"] and wynik["wypelnione_pola"] == 2 and wpisane == [{1: haslo, 2: haslo}]
        assert (meta.kind, meta.origin, meta.identifier, meta.identifier_type, meta.label) == \
            ("login", ORIGIN, "agentjarvo@gmail.com", "email", "www.drivendata.org")
        assert haslo not in json.dumps(wynik) and haslo not in caplog.text
        assert haslo.encode() not in (tmp_path / "vault" / "vault.json.enc").read_bytes()
        assert haslo not in redact.redact_registered_vault_values(f"echo {haslo}")
        logowanie = json.loads(bv.browser_vault_fill(wynik["handle"], task_id="t1"))
        assert logowanie["success"] and logowanie["identifier_filled"] and logowanie["filled_fields"] == 2
        assert wpisane[-1] == {0: meta.identifier, 1: haslo}
    finally:
        for nazwa in set(sys.modules) - przed:
            sys.modules.pop(nazwa, None)

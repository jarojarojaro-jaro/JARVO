#!/usr/bin/env python3
"""Config profilu z nowej budowy floty, bez utraty wyborów właściciela.

    python profile_model.py <config.yaml z buildu> <katalog profilu>   # po `hermes profile install|update`

`hermes profile update --force-config` podmienia cały config.yaml, więc ginął adres własnego dostawcy (`base_url`)
i każdy zapis zrobiony między odczytem a podmianą (np. mózg podłączony w panelu, gdy flota właśnie się wdraża).
Dlatego Hermes aktualizuje profil bez podmiany configu, a config z budowy zakłada ten skrypt: obecny plik czyta
i zastępuje pod jednym zamkiem `config.yaml.lock`, tym samym, który biorą Hermes i panel (fleetlib.zamek_configu).

Z obecnego configu zostają:
- zgody właściciela (`command_allowlist`, `hooks_auto_accept`, uprawnienia wtyczek w `plugins.entries`): dokładnie
  te ścieżki, które Hermes przenosi przy `--force-config`; zgody z budowy nie są zgodami właściciela,
- cała sekcja `model`, gdy ktoś ją zmienił (strona Models, `/model`, `hermes config set`), czyli gdy różni się od
  tej, którą flota ustawiła poprzednio (.jarvo-fleet-model.json). Model nietknięty przez człowieka idzie za flotą
  (np. po zmianie JARVO_MODEL_PROVIDER).
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fleetlib  # noqa: E402

load, dump = fleetlib.rt_yaml()

MARK = ".jarvo-fleet-model.json"
WLASNY_DOSTAWCA = ("base_url", "api_key", "api_mode")       # pola sekcji `model`, których flota nie ustawia
_BRAK = object()


def model_of(cfg) -> dict | None:
    m = (cfg or {}).get("model")
    return {k: m[k] for k in ("provider", "default") if k in m} if isinstance(m, dict) else None


def recalibrate(prof: Path, model_id: str | None) -> None:
    """SOUL profilu dostaje kalibrację pod model wybrany w panelu (shared/calibration/, jak w buildzie)."""
    soul_path = prof / "SOUL.md"
    if not model_id or not soul_path.exists():
        return
    try:  # kalibracja to dodatek: jej błąd nie może zatrzymać instalacji profilu
        new = fleetlib.recalibrate_soul(soul_path.read_text(encoding="utf-8"), model_id)
        if new is not None:
            soul_path.write_text(new, encoding="utf-8", newline="\n")
            print(f"  kalibracja SOUL pod {model_id}: {fleetlib.model_family(model_id)}")
    except Exception as exc:  # noqa: BLE001
        print(f"  ! kalibracja SOUL pominięta: {exc}")


def _wez(cfg, sciezka: tuple):
    for k in sciezka:
        if not isinstance(cfg, dict) or k not in cfg:
            return _BRAK
        cfg = cfg[k]
    return cfg


def _sciezki_zgod(cfg) -> set[tuple]:
    """Jak hermes_cli/profiles_initialization.py `_consent_paths`; stare bramki `allow_*` (także w `llm`) po nazwie."""
    out = {("hooks_auto_accept",), ("HERMES_ACCEPT_HOOKS",), ("command_allowlist",)}
    wpisy = _wez(cfg, ("plugins", "entries"))
    for id_, wpis in wpisy.items() if isinstance(wpisy, dict) else ():
        baza = ("plugins", "entries", id_)
        if isinstance(wpis, dict):
            out |= {(*baza, k) for k in wpis if k in ("granted_capabilities", "capabilities_consent")
                    or str(k).startswith("allow_")}
            if isinstance(wpis.get("llm"), dict):
                out |= {(*baza, "llm", k) for k in wpis["llm"] if str(k).startswith("allow_")}
    return out


def _przenies_zgody(obecny, nowy) -> None:
    for sciezka in sorted(_sciezki_zgod(obecny) | _sciezki_zgod(nowy), key=str):
        zgoda, (*rodzice, ostatni) = _wez(obecny, sciezka), sciezka
        if zgoda is _BRAK:
            wezel = _wez(nowy, tuple(rodzice))
            if isinstance(wezel, dict):
                wezel.pop(ostatni, None)
            continue
        wezel = nowy
        for k in rodzice:
            if not isinstance(wezel.get(k), dict):
                wezel[k] = {}
            wezel = wezel[k]
        wezel[ostatni] = zgoda


def _wybor_wlasciciela(obecny, z_budowy: dict | None, ostatni_floty: dict | None) -> bool:
    """Czy sekcja `model` obecnego configu to wybór człowieka, a nie model poprzedniej budowy."""
    model = model_of(obecny)
    if not model:
        return False
    if any(obecny["model"].get(k) for k in WLASNY_DOSTAWCA):
        return True
    return ostatni_floty is not None and model != ostatni_floty and model != z_budowy


def config_profilu(zrodlo: Path, prof: Path, klucze: dict | None = None, ustaw=None) -> None:
    """Config `zrodlo` w profilu `prof` (zasady w docstringu modułu). `ustaw(config, klucze)` dopisuje w tym samym
    zapisie klucze zależne od instalacji, więc nikt nie zobaczy configu bez nich."""
    nowy = load(zrodlo)
    if not isinstance(nowy, dict):
        return
    cel = prof / "config.yaml"
    model_floty = model_of(nowy)
    wybrany = None
    with fleetlib.zamek_configu(cel):
        try:
            ostatni_floty = json.loads((prof / MARK).read_text(encoding="utf-8"))
        except (FileNotFoundError, ValueError):
            ostatni_floty = None
        obecny = load(cel)
        if isinstance(obecny, dict):
            _przenies_zgody(obecny, nowy)
            if _wybor_wlasciciela(obecny, model_floty, ostatni_floty):
                wybrany = model_of(obecny)
                nowy["model"] = obecny["model"]
        if ustaw is not None and klucze:
            ustaw(nowy, klucze)
        dump(nowy, cel)
        if model_floty is not None and model_floty != ostatni_floty:
            from jarvo import przenosne
            przenosne.zapisz_atomowo(prof / MARK, json.dumps(model_floty))
    if wybrany:
        print(f"  model wybrany przez właściciela zostaje: {wybrany.get('provider')} / {wybrany.get('default')}")
        recalibrate(prof, wybrany.get("default"))


def main(argv: list[str]) -> int:
    config_profilu(Path(argv[0]), Path(argv[1]))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

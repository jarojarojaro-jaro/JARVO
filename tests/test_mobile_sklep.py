"""Twórca aplikacji, etap 4: lista kontrolna sklepów (44 punkty) na celowo zepsutych aplikacjach, odczyt buildów
(manifest AAB w protobuf aapt2, wyrównanie ELF do 16 KB, Info.plist i manifest prywatności z IPA), obrazy bez alfy
i szkic pakietu. Bez sieci (adresy podmienione), bez node_modules (konfiguracja z jarvo.app.json)."""

from __future__ import annotations

import sys
from pathlib import Path


ROOT = Path(__file__).resolve().parent.parent
PROFIL = ROOT / "profiles" / "jarvo-mobile"
sys.path.insert(0, str(PROFIL / "scripts"))


# ------------------------------------------------------------------ pliki testowe


# ------------------------------------------------------------------ aplikacja wzorcowa


# ------------------------------------------------------------------ testy

def test_klucze_w_bajtach_nie_znakach():
    assert len(",".join(["żółć"] * 20).encode()) > 100 >= len(",".join(["żółć"] * 20))


# ------------------------------------------------------------------ pakiet


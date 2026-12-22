"""Przeglądarki i wyszukiwarka natywnie (docs/NATYWNIE.md E5: F02, F03, F04): audit.py i brand_extract.py Weba
zamiast skryptów bash, search_fanout.py Sherlocka z wyszukiwarką „najlepszą dostępną” (I14) i pamięć HTTP oraz
nagranie HAR Łowcy. Narzędzia npm, Node i dembrandt to atrapy (tests/atrapy.py), bez sieci i bez przeglądarki.
"""

from __future__ import annotations

import subprocess
import sys
from pathlib import Path


# atrapa node: rozpoznaje skrypt po nazwie (a11y.cjs, screenshots.cjs, bin paczek npm) i pisze to, co prawdziwy


# ------------------------------------------------------------------ Web: audit.py

# ------------------------------------------------------------------ Web: brand_extract.py

# atrapa Google Chrome: z --remote-debugging-port=0 zapisuje DevToolsActivePort w --user-data-dir (jak Chrome) i czeka
# na zakończenie; argumenty startu dopisuje do LOG_NODE


# ------------------------------------------------------------------ Sherlock: search_fanout.py


# ------------------------------------------------------------------ Łowca: pamięć HTTP i nagranie HAR

def test_lowca_pamiec_w_danych_jarva(tmp_path, monkeypatch):
    skrypty = Path(__file__).resolve().parent.parent / "profiles" / "jarvo-lowca" / "scripts"

    def pamiec():
        # CACHE jest ustalane przy imporcie, więc każdy wariant uruchamiamy osobno.
        return Path(subprocess.check_output([sys.executable, "-B", "-c", "import lowca_lib; print(lowca_lib.CACHE)"],
                                            cwd=skrypty, text=True).strip())

    monkeypatch.delenv("LOWCA_CACHE", raising=False)
    monkeypatch.setenv("JARVO_DATA_DIR", str(tmp_path / "dane" / "jarvo"))
    assert pamiec() == tmp_path / "dane" / "jarvo" / "cache" / "lowca"
    monkeypatch.setenv("LOWCA_CACHE", str(tmp_path / "c"))
    assert pamiec() == tmp_path / "c"
    monkeypatch.delenv("LOWCA_CACHE")
    monkeypatch.delenv("JARVO_DATA_DIR")
    assert pamiec().parts[-2:] == (".cache", "jarvo-lowca")



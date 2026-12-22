"""Wspólny skill odczyt-ekranu: ocr.py (Indra OCR, zapas Tesseract), obraz i przypisanie we flocie.

Natywnie (docs/NATYWNIE.md E05, E10, B13): obraz dla Indry przez np.fromfile + cv2.imdecode (polskie znaki w ścieżce
na Windows), Tesseract z obrazem na wejściu i TSV przez `-c tessedit_create_tsv=1`, strony PDF przez pypdfium2 zamiast
Ghostscriptu, programy pełną ścieżką i bez okna konsoli. Testy z prawdziwym silnikiem biegną tam, gdzie jest venv OCR
z modelami (JARVO_OCR_PYTHON, INDRA_OCR_MODEL_DIR: obraz Jarva albo środowisko procesów instalacji natywnej).
"""

from __future__ import annotations

import re
from pathlib import Path

import yaml

REPO = Path(__file__).resolve().parent.parent
SKILL = REPO / "shared" / "skills" / "odczyt-ekranu"

AGENCI = ("jarvo", "jarvo-sherlock", "jarvo-web", "jarvo-studio", "jarvo-wideo", "jarvo-ads",
          "jarvo-mobile", "jarvo-lowca")


# ------------------------------------------------------------------ szukanie napisu


# ------------------------------------------------------------------ silniki i wybór


# ------------------------------------------------------------------ lock, flota, dokumenty

def test_lock_ocr_przypina_indre_bez_huggingface_hub():
    lock = (REPO / "infra" / "python" / "requirements-ocr.txt").read_text(encoding="utf-8")
    pins = re.findall(r"^([a-z0-9-]+)==(\S+)(?: ;[^\\]*)? \\\n((?:    --hash=sha256:[0-9a-f]{64}(?: \\)?\n?)+)", lock, re.M)
    names = {n: v for n, v, _h in pins}
    assert len(pins) == len(re.findall(r"^[a-z0-9-]+==", lock, re.M))
    assert names["indra-ocr"] == "0.3.2" and names["onnxruntime"] == "1.31.0"
    assert {"numpy", "opencv-python-headless", "pypdfium2"} <= set(names)
    assert not {"huggingface-hub", "hf-xet", "httpx2", "requests", "fsspec", "tqdm"} & set(names)
    assert "d55ad2be54c45df80e977626bcf0d64cf6df7aa20eecf608f90669c90057eed2" in lock


def test_skill_u_kazdego_agenta_z_narzedziem_i_wpisem():
    lock = yaml.safe_load((REPO / "vendor" / "skills.lock.yaml").read_text(encoding="utf-8"))
    for agent in AGENCI:
        assert {"source": "jarvo", "path": "shared/skills/odczyt-ekranu", "dest": "pliki/odczyt-ekranu"} in lock["agents"][agent]
        tb = yaml.safe_load((REPO / "profiles" / agent / "toolbox.yaml").read_text(encoding="utf-8"))
        assert "indra-ocr" in {t["name"] for t in tb["tools"]}
        assert "odczyt-ekranu" in (REPO / "profiles" / agent / "CHANGELOG.md").read_text(encoding="utf-8")
    meta = yaml.safe_load((SKILL / "SKILL.md").read_text(encoding="utf-8").split("---")[1])
    assert meta["name"] == "odczyt-ekranu" and len(meta["description"]) <= 60
    assert "jarvo skrypt ocr" in (SKILL / "SKILL.md").read_text(encoding="utf-8")
    zr = yaml.safe_load((REPO / "vendor" / "zrodla.yaml").read_text(encoding="utf-8"))["zrodla"]
    assert zr["indra"]["status"] == "uzywane" and "OpenRAIL" in zr["indra-ocr-modele"]["notatka"]


# ------------------------------------------------------------------ z prawdziwym silnikiem (venv OCR)


# ------------------------------------------------------------------ natywnie: programy, Tesseract, obrazy i PDF



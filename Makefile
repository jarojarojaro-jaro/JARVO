# Skróty do pracy z repo floty Jarvo.
PY ?= python3
HERMES_SRC ?=
# polecenia działają na tym repo, nie na zainstalowanej wersji
export JARVO_REPO := $(CURDIR)

.PHONY: help dev-deps validate test build models pins zrodla hq-demo new-agent

help:
	@echo "make dev-deps           zależności do testów i walidacji (pytest, pyyaml, shellcheck)"
	@echo "make validate           walidacja repo (fleet, profile, skille, evals, sekrety, docs)"
	@echo "make test               testy (pytest): walidatory, patrol, raporty, skrypty"
	@echo "make build HERMES_SRC=… build dystrybucji do build/ (wymaga drzewa Hermesa)"
	@echo "make models             czy modele z fleet.yaml istnieją u wybranego dostawcy"
	@echo "make pins               czy piny npm i Pythona istnieją i pasują do Node/Pythona (wiek tylko informacyjnie)"
	@echo "make zrodla             nowości w repo, z których bierzemy (vendor/zrodla.yaml), do przeglądu"
	@echo "make hq-demo            Jarvo HQ w trybie demo (symulowana flota) do build/hq-demo"
	@echo "make new-agent NAME=jarvo-x TITLE='…'   szkielet nowego agenta"

dev-deps:
	$(PY) -m pip install -r requirements-dev.txt

validate:
	jarvo skrypt validate

test:
	$(PY) -m pytest -q tests

build:
	jarvo skrypt build --hermes-src $(HERMES_SRC)

models:
	jarvo skrypt check-models

pins:
	jarvo skrypt check-pins

zrodla:
	jarvo skrypt zrodla sprawdz

hq-demo:
	jarvo skrypt hqbuild --demo build/hq-demo
	@echo "Otwórz: cd build/hq-demo && python3 -m http.server 8000  →  http://127.0.0.1:8000"

new-agent:
	jarvo skrypt new-agent --name $(NAME) --title "$(TITLE)"

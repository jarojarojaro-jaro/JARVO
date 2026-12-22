"""Sprzątanie po kartach kanbana (Linux).

Hermes uruchamia pracownika karty w `systemd-run --user --scope` o nazwie
`hermes-worker-kanban-<karta>-run-<przebieg>.scope`. Scope kończy się dopiero z ostatnim procesem, więc serwer,
przeglądarka albo `node` puszczone przez agenta w tle przeżywały kartę (podgląd `http.server` działał 16 h po
końcu karty). Nadzorca co kilka minut woła `sprzataj()`: zatrzymuje scope przebiegu, który baza kanbana zna jako
zakończony (`task_runs.ended_at`) dawniej niż `ZAPAS` sekund. Trwającego przebiegu (bez `ended_at`) i karty, której
nie ma w żadnej bazie, nie dotyka; scope bez numeru przebiegu (`run-missing`) tylko po karcie done/archived.

Zadanie odwołane przez właściciela (`jarvo flota stop`, `odwolaj`): wpis w `<dane>/jarvo/state/odwolane-zadania.json`
i natychmiastowe zatrzymanie wszystkich scope'ów zadania (`zatrzymaj_karte`: SIGTERM, po chwili SIGKILL), także
trwającego przebiegu. 8.12 odwołany zakup dawał kolejne przebiegi, a „stop” zostawiał pracujące procesy.

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/sprzatanie_kart.rs, wiązanie z Pythonem:
rust/jarvo-py/src/sprzatanie_kart.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.sprzatanie_kart import (WZOR_SCOPE, ZAPAS, STANY_ZAMKNIETE, KARTA, PLIK_ODWOLANYCH,  # noqa: F401
                                          CZAS_NA_KONIEC, _systemctl, bazy_kanbana, koniec_przebiegu, odwolane,
                                          scope_kart, scope_karty, sprzataj, zapisz_odwolanie, zatrzymaj_karte)

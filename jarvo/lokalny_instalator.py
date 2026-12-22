"""Instalacja lokalnego modelu jednym kliknięciem (jarvo local-ai zainstaluj, panel Jarva): re-eksport z modułu
natywnego jarvo_rdzen. Logika: rust/jarvo-logika-instalacji/src/lokalny_instalator.rs, wiązanie z Pythonem:
rust/jarvo-py/src/lokalny_instalator.rs, budowa modułu: rust/README.md.
"""
from __future__ import annotations

import os  # noqa: F401
import shutil  # noqa: F401
import subprocess  # noqa: F401
import urllib.error  # noqa: F401
import urllib.parse  # noqa: F401
import urllib.request  # noqa: F401
from pathlib import Path  # noqa: F401

from . import local_ai, manifest, modele, pobieracz, przenosne, sciezki, srodowisko, venvy  # noqa: F401
from .mlx_serwer import KROK_PREFILLU as KROK_PREFILLU_MLX  # noqa: F401
from .sciezki import Uklad  # noqa: F401
from .jarvo_rdzen.lokalny_instalator import (ADRES, COOLDOWN_SAMONAPRAWY_S, HF_HOST, HF_ODPOWIEDZ_MAKS,  # noqa: F401
                                             HOST, KATALOG_MODELI, KOD_SMART_APP_CONTROL,
                                             KOMUNIKAT_SMART_APP_CONTROL_EN, KOMUNIKAT_SMART_APP_CONTROL_PL,
                                             KONTEKST_MIN, LIMIT_PROBY_ODPOWIEDZI_S, LIMIT_STOPU_SERWERA, OKNA,
                                             PLIK_USLUGI, PORT, PORT_MLX, VENV_MLX, WERSJA_LLAMA, WERSJA_MLX_LM,
                                             WOLNE_ZMIERZONE_MIN_GB, ZAJETE_MAKS_GB, BladInstalacjiLokalnej, SpecHF,
                                             Sprzet, _BEZ_PROXY_OPENER, _BLAD_PAMIECI_LOG_RE, _FLAGI_OKNA,
                                             _FLAGI_OKNA_MLX, _GGUF_POLA, _GGUF_SKALARY, _HF_GIT_OID_RE,
                                             _HF_KWANT_ARG_RE, _HF_KWANT_RE, _HF_MLX_PLIKI_ROZSZ,
                                             _HF_MLX_POMIN_NAZWY, _HF_MOE_RE, _HF_NAZWA_RE, _HF_NIE_MODEL,
                                             _HF_PODZIAL_RE, _HF_REW_RE, _HF_SHA256_RE, _KOLEJNOSC_MODELI,
                                             _MLX_KWANT_RE, _RANGA_KV, _TYPY_KV, _TYPY_KV_MLX, _TylkoHFHttps,
                                             _UDZIAL_KV, _aktywny_log_mlx, _apple_wired_limit_mb,
                                             _bezpieczna_sciezka_hf, _blad_za_malo_pamieci, _config_jest_mlx,
                                             _czy_plik_wspierajacy_mlx, _czy_stare_polecenie_mlx, _czy_stary_modul_mlx,
                                             _czekaj_na_serwer, _czytaj_log_od, _dopasuj_wariant_hf, _fa_wlaczone,
                                             _format_gb, _format_rozmiar, _git_blob_sha1, _katalog_hf_mlx,
                                             _krotka_nazwa_gpu, _kv_kwant_dozwolony, _kwant_mlx_etykieta,
                                             _mniejsze_modele,
                                             _model_miesci_sie, _model_mlx_gotowy, _mtime_bezpiecznie,
                                             _nadzorca_pilnuje_llamy, _nazwa_jednostki_systemd, _pamiec_naszego_serwera,
                                             _plan_hf_mlx, _pobierz_git_blob_hf, _pobierz_json_hf,
                                             _podmien_uruchamiacz_mlx, _port_wolny, _prefill_step_z_argv,
                                             _procesy_na_porcie, _przelicz_okno_mlx, _ram_gb, _rekord_pliku_hf,
                                             _rozmiar_modelu_z_argv, _rozmiar_pliku, _scal_katalog,
                                             _uruchom_proces_w_tle, _uruchom_systemd, _url_pliku_hf,
                                             _wersja_sterownika, _wykonaj_cicho, _wykryj_inne_gpu, _wykryj_nvidia,
                                             _waliduj_czlon_hf, _wymaga_przeliczenia_mlx, _wybierz_mmproj,
                                             _zachowac_dobrane_mlx, _zainstaluj_mlx, _zakoncz_proces,
                                             _zapewnij_narzedzie_manifestu, _zapewnij_venv_mlx, _znajdz_binarke_w,
                                             _znajdz_gotowy_python_mlx, _znajdz_program_narzedzia, _znacznik_mlx,
                                             bez_flag_okna, bez_flag_okna_mlx, bity_kwantyzacji,
                                             blad_inteligentnej_kontroli, blad_pamieci_w_logach, czy_moe, czy_repo_mlx,
                                             dobierz_model, grupuj_pliki_hf, grupuj_pliki_mlx, kandydaci_okna,
                                             kandydaci_okna_mlx, kv_z_argv, kv_z_argv_mlx, limit_gpu_apple,
                                             limit_startu_s, metadane_gguf, metadane_mlx, migawka_logow_serwera, mlx_czyta,
                                             nastepny_lzejszy_kandydat, nastepny_lzejszy_kandydat_mlx,
                                             obniz_kandydata_w_stanie, ocen_kwantyzacje_hf, ocen_kwantyzacje_mlx,
                                             okno_z_argv, pamiec_kv_gib, parametry_modelu, parametry_ogolne,
                                             parsuj_link_hf, plan_hf, plan_instalacji, pobierz_config_hf,
                                             pobierz_drzewo_hf, pobierz_meta_repo_hf, pobierz_model_mlx, pod_nadzorca,
                                             podpowiedz_gguf_dla_mlx, polecenie_serwera, polecenie_serwera_mlx,
                                             przerwij_czytanie_mlx, przygotuj_usluge, samonapraw_serwer,
                                             sciezka_logu_serwera, sciezka_serwera_mlx, sciezka_stanu_uslugi,
                                             sprawdz_hf, sprawdz_odpowiedz_serwera, tresc_jednostki_systemd, ub_z_argv,
                                             uruchom_z_doborem_okna, uruchom_z_doborem_okna_mlx, uruchom_zainstalowany,
                                             usluga_nadzorcy_gotowa, vram_dla_modelu, wczytaj_stan_uslugi,
                                             wybierz_pakiety_llama, wybierz_wolny_port, wybor_kwantyzacji,
                                             wykryj_blad_pamieci_w_tekscie, wykryj_kwantyzacje, wykryj_sprzet,
                                             zainstaluj, zapisz_stan_uslugi, zapas_obliczen_apple,
                                             zatrzymaj_poprzedni_serwer)

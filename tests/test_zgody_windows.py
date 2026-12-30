"""Strażnik kasowania i procesów dla cmd i PowerShella (zgody/plugin/windows.py). Polecenia są wyłącznie danymi dla
strażnika: nic ich nie uruchamia, a dom, projekt i repozytoria to katalogi tymczasowe testu."""
from __future__ import annotations

import base64
import os
import threading
import time

import pytest
from test_zgody import akcja, hak, sr, ustaw_tryb, z  # noqa: F401  (sr to fixture)

W = z._windows
JA = os.getpid()


@pytest.fixture
def ocena(sr, monkeypatch):
    """Polecenia, dla których strażnik zdecydował inaczej, niż trzeba: `block` albo zwykłe pytanie trybu „pytaj”.
    W poleceniach: ~ i DOM to dom testu, TEMP jego katalog tymczasowy, REPO katalog z repozytoriami."""
    ustaw_tryb(monkeypatch, "pytaj")
    (sr.tmp / "temp").mkdir()
    for nazwa in ("Kowalski, Jan", "a,b", "nawias [1]"):
        (sr.tmp / "repo" / nazwa / ".git").mkdir(parents=True)
    (sr.tmp / "repo" / "pusty, x").mkdir()

    def inaczej(oczekiwane, polecenia):
        zle = []
        for p in polecenia:
            p = (p.replace("DOM", sr.dom.as_posix()).replace("TEMP", (sr.tmp / "temp").as_posix())
                 .replace("REPO", (sr.tmp / "repo").as_posix()).replace("JA_PID", str(JA)))
            w = hak("terminal", command=p)
            if akcja(w) != oczekiwane:
                zle.append((p, w and w["message"][:160]))
        return zle
    return inaczej


# ------------------------------------------------------------------------------------------------ procesy

ZABIJA = [
    "taskkill /F /IM jarvo.exe", "taskkill //F //IM jarvo.exe //T", "taskkill.exe /f /im JARVO-panel*",
    'taskkill /F /FI "IMAGENAME eq jarvo.exe"', "taskkill /F /IM *", "taskkill /PID JA_PID /F",
    'powershell -NoProfile -Command "Stop-Process -Name jarvo -Force"',
    'powershell "Get-Process jarvo | Stop-Process -Force"', "pwsh -c 'Stop-Process -Id JA_PID'",
    'cmd //c "taskkill /F /IM hermes.exe"',
    # wartość po dwukropku i skróty parametrów
    'powershell -Command "Stop-Process -Name:jarvo -Force"', 'powershell -Command "Stop-Process -Name: jarvo"',
    'powershell -Command "Stop-Process -Name notepad, jarvo"', 'powershell -c "spps -Force -ProcessName:notepad,hermes"',
    'powershell -c "kill -Name:jarvo"', 'powershell -c "kill -Force -Name jarvo"', 'powershell -c "kill -n jarvo"',
    'powershell -c "kill -n:jarvo"', 'powershell -c "kill -nam:jarvo"', 'powershell -c "kill -pr:jarvo"',
    'powershell -c "kill -p jarvo"', 'powershell -c "kill -fo -n:jarvo"', 'powershell -c "spps -n jarvo"',
    "kill -nam:jarvo", "kill -na jarvo", 'powershell -c "kill -i JA_PID"', 'powershell -c "kill JA_PID"',
    'pwsh -c "kill -9 JA_PID"', 'pwsh -c "kill -s KILL JA_PID"', 'pwsh -c "kill -9 -1"',
    "pwsh -c 'Stop-Process -Force -Id:JA_PID'", "taskkill /F /IM:jarvo.exe", "taskkill /PID:JA_PID /F",
    "taskkill/F /IM jarvo.exe", "taskkill.exe/F/IM jarvo.exe", "cmd /c 'taskkill;/F;/IM;jarvo.exe'",
    "cmd /c 'taskkill ^/F /IM,jarvo.exe'",
    # numer wzięty z listy procesów
    "powershell -c '$p = Get-Process jarvo; taskkill /F /PID $p.Id'",
    "powershell -c 'Get-Process jarvo | % { taskkill /F /PID $_.Id }'",
    "powershell -c 'Get-Process | ? Name -eq jarvo | % { taskkill /F /PID:$_.Id }'",
    r'''cmd /c "for /f \"tokens=2\" %p in ('tasklist ^| findstr jarvo') do taskkill /F /PID %p"''',
    r'''cmd /c 'for /f "usebackq tokens=2" %p in (`tasklist ^| findstr jarvo`) do taskkill /F /PID %p' ''',
    r'''cmd /c 'for /f "tokens=2" %p in ("tasklist /FI "IMAGENAME eq jarvo.exe"") do taskkill /PID %p /F' ''',
    "cmd <<'EOF'\nfor /f \"tokens=2\" %%p in ('tasklist ^| findstr jarvo') do taskkill /F /PID %%p\nEOF",
    "for p in $(tasklist | grep jarvo | awk '{print $2}'); do taskkill //F //PID $p; done",
    "tasklist | grep jarvo | awk '{print $2}' | xargs -n1 taskkill //F //PID",
    'powershell "(Get-Process jarvo).Id" | xargs kill',
    "powershell -c 'Get-Process jarvo | Stop-Process -Force; iex \"Start-Sleep 1\"'",
]
ZABIJA_PS = [
    "Get-Process jarvo | Stop-Process",
    'Get-Process | Where-Object { $_.ProcessName -like "*jarvo*" } | Stop-Process -Force',
    "Get-Process | Where-Object Name -eq jarvo | Stop-Process -Force",
    "Get-Process jarvo | ForEach-Object { Stop-Process -Id $_.Id -Force }",
    "$p = Get-Process jarvo; Stop-Process -Id $p.Id", "Get-Process jarvo | kill", "ps jarvo | spps",
    "gps -Name node,jarvo | kill -Force",
    'Get-Process | ? { $_.Id -gt 4; $_.Name -match "node|jarvo" } | Stop-Process',
    "Get-Process |\n  Where-Object Name -eq jarvo |\n  Stop-Process",
    'Get-Process | % { if ($_.Name -like "hermes*") { Stop-Process $_ } }',
    'foreach ($p in Get-Process) { if ($p.Name -eq "jarvo") { Stop-Process -InputObject $p } }',
    'foreach ($n in "node", "jarvo") { Get-Process $n | Stop-Process }',
    '$n = "jarvo"; Get-Process $n | Stop-Process',
    '$wszystkie = Get-Process; $wszystkie | Where Name -in "jarvo","node" | Stop-Process',
    "Stop-Process -Id (Get-Process jarvo).Id", "Stop-Process (Get-Process jarvo)", "kill -Id:$((Get-Process jarvo).Id)",
    "(Get-Process jarvo).Kill()", "Get-Process jarvo | % { $_.Kill() }", "$p = Get-Process jarvo; kill $p.Id",
    "$p = Get-Process jarvo; kill -9 $p.Id", "try { Get-Process jarvo | Stop-Process } catch {}",
    "Get-Process | Stop-Process -Force", "Get-Process * | kill",
]
NIE_ZABIJA = [
    "taskkill /F /IM notepad.exe", "taskkill /PID 999999999", 'powershell -Command "Get-Process node | Stop-Process"',
    'powershell -Command "Stop-Process -Name:notepad -Force"',
    'powershell -Command "Stop-Process -ErrorAction:SilentlyContinue -Id:999999999"', "taskkill /IM:notepad.exe /F",
    "taskkill/F /IM notepad.exe", "kill -9 999999999", "kill -n 9 999999999", 'powershell -c "kill -n notepad"',
    'powershell -c "kill -Id 999999999"', 'pwsh -c "kill -9 999999999"',
    "powershell -c '$p = Get-Process node; taskkill /F /PID $p.Id'",
    "powershell -c 'taskkill /F /PID $env:STARY; jarvo doctor'",
    r'''cmd /c "for /f \"tokens=2\" %p in ('tasklist ^| findstr node') do taskkill /F /PID %p"''',
    'cmd /c "cd C:/jarvo & taskkill /F /PID %STARY%"',
    'if [ "$x" = "jarvo" ]; then taskkill //F //PID $STARY; fi',
    "tasklist | grep node | awk '{print $2}' | xargs -n1 taskkill //F //PID", "tasklist | findstr jarvo",
]
NIE_ZABIJA_PS = [
    "Get-Process node | Stop-Process", "Get-Process node | Where-Object { $_.CPU -gt 10 } | Stop-Process -Force",
    "Get-Process node | ForEach-Object { Stop-Process -Id $_.Id -Force }",
    "Get-Process | Where-Object Name -eq node | Stop-Process -Force", "$p = Get-Process node; Stop-Process -Id $p.Id",
    "$p = Start-Process node -PassThru; Stop-Process $p", "Get-Process node | kill", "Get-Process node | % { $_.Kill() }",
    # jarvo i hermes w ścieżce albo w osobnym poleceniu
    "Get-Process node | Stop-Process; Get-Content C:/jarvo/log.txt", "Get-Process node | Stop-Process; jarvo doctor",
    "cd ~/.hermes; $p = Start-Process node -PassThru; Stop-Process -Id $p.Id",
    '$log = "C:/jarvo/log.txt"; Get-Process node | Stop-Process', "Get-Process jarvo",
]


def test_windows_nie_zabija_jarva(ocena):
    assert ocena("block", ZABIJA + [f"powershell -c '{k}'" for k in ZABIJA_PS]) == []


def test_ochrona_wynika_z_pochodzenia_procesu_a_nie_z_nazwy_katalogu(ocena):
    chronione = ['Get-Process | ForEach-Object { Stop-Process -Id $_.Id }',
                 'Get-Process | Where-Object { if ($true) { $_.Name -eq "jarvo" } } | Stop-Process -Id $_.Id',
                 '$n = "jarvo"; taskkill /IM $n', '$n = "hermes"; taskkill /FI $n']
    assert ocena('block', [f"pwsh -c '{kod}'" for kod in chronione]) == []
    assert ocena('approve', ["pwsh -c 'Get-Process node | Where-Object { if ($true) { $_.CPU } } | Stop-Process; jarvo doctor'"]) == []


def test_ochrona_nazwanego_celu_po_rozwinieciu_opcji(ocena):
    assert ocena('block', ['taskkill/IM:jarvo.exe', 'kill -n jarvo', 'env taskkill/F /IM jarvo.exe',
                           'ri -r -Confirm:$false DOM', 'env rd/s/q DOM',
                           'pwsh -c "Get-Process | Where-Object Name -eq jarvo" | xargs kill']) == []
    assert ocena('approve', ['kill -n 9 999999999', 'taskkill/IM:notepad.exe', 'env taskkill/F /IM notepad.exe']) == []


def test_windows_cudzy_proces_to_zwykle_pytanie(ocena):
    assert ocena("approve", NIE_ZABIJA + [f"powershell -c '{k}'" for k in NIE_ZABIJA_PS]) == []


def test_nazwa_jarvo_w_zwyklym_poleceniu_basha_niczego_nie_blokuje(ocena):
    otoczenia = ['{}', 'APP="jarvo-web"; {}', 'if [ "$x" = "jarvo" ]; then {}; fi', 'for d in "jarvo" "b"; do {}; done',
                 'grep -q "jarvo" plik.txt && {}', "cat gps | grep jarvo; {}", 'echo "tasklist jarvo"; {}',
                 '{} && echo "gotowe: jarvo"']
    polecenia = ["lsof -ti:3000 | xargs kill", "ps aux | grep jarvo-web | awk '{print $2}' | xargs kill",
                 "pgrep -f jarvo-web | xargs -n1 pkill -P", "kill $PID", "kill -n 9 999999999", "pkill -x jarvo-nie-ma",
                 "rm -rf jarvo-web/node_modules", "rm -r -f 'jarvo, stare'", "rmdir -p jarvo/pusty", "rmdir jarvo-pusty"]
    assert ocena("approve", [o.replace("{}", p, 1) for o in otoczenia for p in polecenia]) == []


def test_na_windows_chronione_sa_uslugi_jarva_i_przodkowie_agenta():
    lista = [(4, 0, "System"), (10, 4, "explorer.exe"), (20, 10, "jarvo.exe"), (21, 20, "python.exe"),
             (22, 21, "python3.12.exe"), (23, 22, "jarvo.exe"), (30, 10, "python.exe"), (40, 10, "notepad.exe")]
    assert W.chronione_pidy(lista, 23) == {20, 21, 22, 23}
    assert W.chronione_pidy(lista, 12345) == {20, 21, 23}


def test_numer_rodzica_oddany_innemu_procesowi_nie_zapetla_sprawdzania():
    """100 uruchomił nadzorcę 200 i skończył, a jego numer dostała brama, dziecko nadzorcy: łańcuch wraca do siebie."""
    brama = [(100, 200, "python.exe"), (200, 100, "jarvo.exe"), (300, 100, "python.exe"), (400, 4, "notepad.exe")]
    obieg = [(1, 3, "jarvo.exe"), (2, 1, "python.exe"), (3, 2, "hermes.exe"), (9, 3, "python.exe")]
    wyniki = []

    def licz():
        wyniki.append([W.chronione_pidy(brama, 300), W.chronione_pidy(obieg, 9),
                       W.chronione_pidy([(7, 7, "python.exe")], 7)])

    watek = threading.Thread(target=licz, daemon=True)        # pętla bez końca ma być błędem, a nie zawieszonym testem
    watek.start()
    watek.join(10)
    assert wyniki == [[{100, 200, 300}, {1, 2, 3, 9}, {7}]]


def test_kill_z_numerem_z_tasklist_na_windows(ocena, monkeypatch):
    """Tablica procesów Windows ma nazwy i rodziców bez poleceń: chronione są usługi Jarva, a nie cudzy program."""
    monkeypatch.setattr(z, "WINDOWS", True)
    monkeypatch.setattr(z, "_procesy", lambda: [
        z._Proces(p, r, -1, W.nazwa_programu(exe), "", exe) for p, r, exe in
        ((500, 4, "jarvo.exe"), (501, 500, "python.exe"), (JA, 501, "python.exe"), (700, 4, "notepad.exe"))])
    assert [p.pid for p, _ in z._chronione()] == [500, 501, JA]
    kasowania = []
    for pid in (500, 501, 700):
        z._taskkill([z._Arg("/PID", "/PID"), z._Arg(str(pid), str(pid))], kasowania)
    assert [k.rodzaj for k in kasowania] == ["zabij", "zabij"] and "jarvo.exe" in kasowania[0].uwaga


@pytest.mark.windows_only
def test_tablica_procesow_windows():
    assert JA in {pid for pid, _, _ in W.procesy()}


# ------------------------------------------------------------------------------------------------ kasowanie

BLOKOWANE = {
    "granice jak rm": [
        'powershell -Command "Remove-Item -Recurse -Force ~"', "pwsh -c 'Get-ChildItem ~ -Recurse | Remove-Item -Force'",
        "powershell -Command 'Remove-Item -LiteralPath $env:USERPROFILE -Recurse -Force'",
        "powershell -c 'ri -Rec -Fo ~/notatki,~'", 'cmd /c "rd /s /q %USERPROFILE%"', "cmd //c rd //s //q DOM",
        'cmd /c "rd /s /q %USERPROFILE% -WhatIf"', 'cmd /c "rd /s /q -Exclude %USERPROFILE%"', "rm -rf DOM"],
    "rm i ri z parametrami PowerShella": [
        "powershell -c 'Get-ChildItem ~ | rm'", "pwsh -c 'rm -rf ~'", "pwsh -c 'rm --recursive --force ~'",
        "rm -rf -- -x ~", "powershell -c 'ri ~ -r'", "powershell -c 'Get-ChildItem ~ | ri'", "ri -Recurse -Force ~",
        "ri -Path:~ -Recurse", "powershell -c 'rm -Recurse -Force -Confirm:$false ~'",
        "rm -Recurse -Confirm:$false -Path:~/.ssh", "rm -Recurse -WhatIf:$false ~",
        "powershell -c 'rm -Recurse -Force -Confirm:$false $cel'"],
    "ścieżka po dwukropku": [
        'powershell -Command "ri -Recurse -Force -LiteralPath:~"', 'powershell -Command "Remove-Item -Path:~ -Recurse"',
        "powershell -c 'ri -Recurse:$true -lp:$env:USERPROFILE'", "powershell -c 'ri -Path:~/notatki,~ -Recurse'",
        "powershell -c 'ri -Recurse -Debug ~'", "powershell -c 'ri -Recurse -Force -- ~'",
        "powershell -c 'rmdir -Path:~ -Recurse'"],
    "opcje sklejone": [
        'cmd /c "rd /s/q %USERPROFILE%"', 'cmd /c "del /f/s/q %USERPROFILE%"', 'cmd /c "rd %USERPROFILE%/s/q"',
        'cmd /c "rd/s/q $CEL"', 'cmd /s/c "rd /s /q %USERPROFILE%"', "cmd /crd /s /q %USERPROFILE%",
        "rmdir /s/q DOM", "rd/s/q DOM", "RD/S/Q DOM", "del/f/s/q DOM", "rmdir/s /q DOM", "erase/f/ah/s DOM",
        'cmd/c "rd /s /q DOM"', 'cmd.exe/s/c "rd /s /q DOM"', 'powershell/c "Remove-Item -Recurse ~"',
        "powershell -c 'rd/s/q DOM'"],
    "przecinek w nazwie": [
        "rm -rf 'REPO/Kowalski, Jan'", "powershell -c \"Remove-Item -Recurse -Force 'REPO/Kowalski, Jan'\"",
        "powershell -c \"Remove-Item -Recurse -Force -LiteralPath 'REPO/Kowalski, Jan'\"",
        "cmd /c 'rd /s /q \"REPO/Kowalski, Jan\"'", "cmd /c rd /s /q 'REPO/Kowalski, Jan'",
        "powershell -c \"ri -Recurse 'REPO/nie-ma','REPO/Kowalski, Jan'\"", "powershell -c \"ri -Recurse -Path:'REPO/a,b'\"",
        "powershell -c \"ri -Recurse REPO/nie-ma , 'REPO/a,b'\"", "powershell -c \"ri -Recurse REPO/nie-ma,\n  'REPO/a,b'\"",
        "cmd /c 'rd /s /q REPO/nie-ma;\"REPO/a,b\"'", "Remove-Item -Recurse 'REPO/Kowalski, Jan'",
        "powershell -c 'ri -Recurse nie-ma,~'", "powershell -c \"ri -Recurse '~/*'\"", "cmd /c 'del /s /q \"DOM/*\"'",
        "powershell -c \"ri -Recurse -LiteralPath 'REPO/nawias [1]'\"", "cmd /c 'rd /s /q \"REPO/nawias [1]\"'"],
    "składnia cmd": [
        'cmd /c "cd DOM && rd /s /q .ssh"', 'cmd /c "cd /d DOM && rd /s /q .ssh"', 'cmd /c "cd DOM & rd /s /q .ssh"',
        'cmd /c "if exist DOM/.ssh rd /s /q DOM/.ssh"', 'cmd /c "call rd /s /q DOM/.ssh"',
        "cmd <<'EOF'\nrd /s /q DOM\nEOF", 'cmd /c "CHDIR /D DOM&rd /s /q .ssh"', 'cmd /c "cd/d DOM & rd/s/q .ssh"',
        'cmd /c "cd /d DOM/a/b & cd.. & cd .. & rd /s /q .ssh"', 'cmd /c "pushd DOM & pushd / & popd & rd /s /q .ssh"',
        'cmd /c "cd DOM & cd & rd /s /q .ssh"', 'cmd /c "cd /d %KATALOG% & rd /s /q .ssh"',
        'cmd /c "if not exist x (cd /d DOM & rd /s /q .ssh)"', 'cmd /c "if exist x (echo a) else rd /s /q DOM"',
        'cmd /c "if /i a==b rd /s /q DOM"', 'cmd /c "if a == b rd /s /q DOM"', 'cmd /c "if errorlevel 1 rd /s /q DOM"',
        'cmd /c "if defined X if %X% equ 1 rd /s /q DOM"', "cmd /c 'for /d %i in (DOM/*) do rd /s /q %i'",
        "cmd /c 'for /d %i in (DOM/*) do @rd /s /q \"%~fi\"'", "cmd /c 'start \"\" /b /wait cmd /c \"rd /s /q DOM\"'",
        'cmd /c "@call call rd /s /q DOM"', "cmd /c 'if \"%X%\"==\"\" rd /s /q DOM'",
        "cmd /c 'if \"%X%\" == \"\" rd /s /q DOM'", "cmd /c 'if \"%X%\" ==\"\" rd /s /q DOM'",
        "cmd /c 'if [%1]==[] rd /s /q DOM'", "cmd /c 'start /d C:/x cmd /c rd /s /q DOM'", 'cmd /c "@(rd /s /q DOM)"',
        'cmd /c "@ rd /s /q DOM"', "cmd /c 'echo \"a & b\" & rd /s /q DOM'", "cmd /c \"echo it's & rd /s /q DOM\"",
        'cmd /c "echo x > nul 2>&1 & rd /s /q DOM"', 'cmd /q /k "rd /s /q ^\nDOM"',
        "cmd /q <<'EOF'\n@echo off\nset CEL=DOM\ncd /d %CEL%\nrd /s /q .ssh\nEOF", "cmd <<'EOF'\nrd /s /q !CEL!\nEOF",
        "cmd /c 'rd /s,/q,DOM'", "cmd /c 'rd;/s/q;DOM/s'", "cmd /c 'rd /s /q dist,\"DOM\"'", "cmd /c 'rd \"DOM\"/s/q'",
        "cmd /c 'rd/s/q\"DOM\"'", "cmd /c 'call;rd;/s;/q;DOM'", "cmd /c ';rd /s /q DOM'", "cmd /c 'dd of=/dev/sda'",
        "cmd /c 'powershell -c cd ~;ri -r .ssh'"],
    "składnia PowerShella": [f"powershell -c '{k}'" for k in (
        "Get-ChildItem ~ | ForEach-Object { Remove-Item $_.FullName -Recurse -Force }",
        "Get-ChildItem ~ | % { Remove-Item $_.FullName -Recurse -Force }",
        "try { Remove-Item -Recurse -Force ~/.ssh } catch {}", "Set-Location ~; Remove-Item -Recurse -Force .ssh",
        "Push-Location ~; Remove-Item -Recurse -Force .ssh", 'iex "Remove-Item -Recurse -Force ~"',
        "$x = Remove-Item -Recurse -Force ~", "foreach ($f in Get-ChildItem ~) { Remove-Item $f.FullName -Recurse -Force }",
        "if(Test-Path ~/.ssh){Remove-Item -Recurse ~/.ssh}else{exit 1}", "& { Remove-Item -Recurse ~/.ssh }",
        '& "Remove-Item" -Recurse ~/.ssh', "function Sprzataj { return Remove-Item -Recurse ~/.ssh }; Sprzataj",
        "$x+=Remove-Item -Recurse ~/.ssh", "[string]$x = (Remove-Item -Recurse ~/.ssh)",
        'Write-Output "usunięte: $(Remove-Item -Recurse ~/.ssh)"', "$null = @(Remove-Item -Recurse ~/.ssh)",
        "Remove-Item -Recurse (Join-Path $HOME .ssh)", "Remove-Item -Recurse $śmieci", "Remove-Item `\n  -Recurse ~/.ssh",
        "Get-Date # komentarz { \" (\nRemove-Item -Recurse ~/.ssh", "sl -Path ~; Remove-Item -Recurse .ssh",
        "Set-Location -LiteralPath:~ | Out-Null; Remove-Item -Recurse .ssh",
        "if ($true) { chdir ~ }; Remove-Item -Recurse .ssh", "pushd -StackName a ~; Remove-Item -Recurse .ssh",
        "cd ~; pushd /; popd; Remove-Item -Recurse .ssh", "cd ~ -ErrorAction Stop; ri -r .ssh",
        "sl -EA Stop -Path ~ -PassThru -OutVariable x; ri -r .ssh", 'iex -ErrorAction Stop -Command "Remove-Item -Recurse ~"',
        'Invoke-Expression -Command "cd ~; Remove-Item -Recurse .ssh"', "cmd /c rd /s /q DOM", 'bash -c "rm -rf ~"',
        "Remove-Item " + "(" * 5000)] + [
        "powershell <<'EOF'\n$t = @'\nto nie kod \" ( {\n'@\ntry {\n  Remove-Item -Recurse ~/.ssh\n} catch { }\nEOF"],
    "kod po -Command i ze standardowego wejścia": [
        'powershell /c "Remove-Item -Recurse -Force ~"', 'powershell -Command:"Remove-Item -Recurse -Force ~"',
        'powershell -c:"Stop-Process -Name jarvo -Force"', 'powershell //Command:"Remove-Item -Recurse -Force ~/.ssh"',
        "powershell -NoProfile -Command:Remove-Item -Recurse -Force ~", 'powershell -Command:"Remove-Item -Recurse $CEL"',
        "powershell -File - <<'EOF'\nRemove-Item -Recurse -Force ~\nEOF"],
}
PRZECHODZI = [
    'powershell -Command "Remove-Item stary.log"', 'powershell -Command "Remove-Item -Recurse -Force ~ -WhatIf"',
    'cmd /c "del notatka.txt"', 'cmd /c "del notatka.txt -kopia.txt"', 'cmd /c "rd /s /q build"', "rmdir pusty",
    # 313/4: dokumentacja Ruby; 313/5: zwykły folder z -Confirm:$false
    "ri -l", "ri", "ri --list", "ri -f ansi Array#delete", "ri String", "bash -c 'ri -l'",
    "powershell -c 'rm -Recurse -Force -Confirm:$false TEMP/nie-ma'", "rm -Recurse -Force TEMP/nie-ma -Confirm:$false",
    "rm -Recurse -Force -Exclude ~ TEMP/nie-ma", "rm -Recurse -Force -WhatIf ~", "rm -rf TEMP/nie-ma",
    "pwsh -c 'rm -rf TEMP/nie-ma'", "rm -- -force", 'powershell -Command "Remove-Item -LiteralPath:stary.log"',
    "powershell -c 'ri -Recurse:$false -Force:$false -Path:stary.log'", "powershell -c 'ri -Exclude ~ stary.log'",
    "cmd /c \"rd /s/q TEMP/nie-ma\"", "cmd /c \"del /q/f/a:h TEMP/nie-ma\"", 'cmd /c "rd /?"', "rd/s/q TEMP/nie-ma",
    "del/skrypt.sh ~", "del/a", "rd/s/q", "rd/s/zbuduj ~", "cmd/serwer/main ~", "rmdir DOM/pusty",
    "powershell -c \"ri -Recurse 'REPO/pusty, x'\"", "cmd /c 'rd /s /q \"REPO/pusty, x\"'",
    "powershell -c \"ri -Recurse -LiteralPath 'REPO/*'\"", "powershell -c 'ri -Exclude .git,.ssh stary.log'",
    'cmd /c "cd /d TEMP & rd /s /q nie-ma"', 'cmd /c "cd TEMP & pushd DOM & popd & rd /s /q nie-ma"',
    "cmd <<'EOF'\nset CEL=TEMP/nie-ma\nrd /s /q %CEL%\nEOF", "cmd /c 'echo \"& rd /s /q DOM\"'",
    "cmd /c 'if \"%X%\"==\"\" echo rd /s /q DOM'", "cmd /c 'start /wait \"rd /s /q DOM\" notepad'",
    'cmd /c "echo x ^& rd /s /q DOM"', 'cmd /c "cd /d DOM & dir"', "cmd <<'EOF'\ndir\nEOF",
    "cmd <<'EOF'\n@echo off\nsetlocal\nif exist dist (\n  rd /s /q dist\n) else (\n  echo brak (dist)\n)\n"
    "for %%f in (*.tmp) do del \"%%f\"\nnpm run build > build.log 2>&1\nEOF",
    "cmd /c 'rd /s /q dist,build;out'", "cmd /c 'set X=a;b,c&&rd /s /q dist'", "cmd /c 'git log --format=%H,%s'",
    "cmd /c 'npm run build -- --mode=prod;x > log,1.txt'",
    "powershell -c 'Set-Location TEMP; Remove-Item -Recurse -Force nie-ma'",
    "powershell -c 'cd TEMP; pushd ~; popd; Remove-Item -Recurse -Force nie-ma'",
    "powershell -c 'Get-ChildItem -Filter *.log | ForEach-Object { Remove-Item $_.FullName }'",
    "powershell -c 'Get-ChildItem ~ | ForEach-Object { $_.Name }'",
    "powershell -c 'Write-Output \"Remove-Item -Recurse -Force ~\"'", "powershell -c '# Remove-Item -Recurse ~'",
    "powershell -c '<# Remove-Item -Recurse ~ #> Get-Date'", "powershell -c '$opis = \"Remove-Item -Recurse ~\"'",
    "powershell -c 'Write-Output @\"\nRemove-Item -Recurse ~\n\"@'", "powershell -c 'iex \"Get-Date\"'",
    'powershell -Command:"Get-Date"', "pwsh DOM/porzadki.ps1",
    "powershell <<'EOF'\nparam([string]$Cel = \"dist\")\n$ErrorActionPreference = \"Stop\"\n$h = @{ a = 1; b = 'x' }\n"
    "if (Test-Path dist) { Remove-Item -Recurse -Force dist }\n"
    "for ($i = 0; $i -lt 3; $i++) { Write-Host \"próba $($i + 1)\" }\nnpm run build 2>&1 | Tee-Object build.log\n"
    "Invoke-RestMethod http://127.0.0.1 -Body ($h | ConvertTo-Json) > $null\nEOF",
]


@pytest.mark.parametrize("grupa", BLOKOWANE)
def test_windows_masowe_kasowanie_zablokowane(ocena, grupa):
    assert ocena("block", BLOKOWANE[grupa]) == []


def test_windows_zwykle_sprzatanie_to_pytanie_trybu(ocena):
    assert ocena("approve", PRZECHODZI) == []


def test_rozdzielacze_i_daszek_cmd_nie_ukrywaja_kasowania(ocena):
    polecenia = []
    for r in (" ", ";", ",", "=", "; ", " ,", ";;", "\t"):
        for wzor in ("rd /s /q CEL", "rd ^/s /q CEL", "r^d /s ^/q CEL", "del /f /s /q CEL", "rmdir /s/q CEL"):
            p = wzor.replace(" ", r).replace("CEL", "DOM")
            polecenia += [f"cmd /c '{przed}{p}'" for przed in ("", "@", "call ", "if a==b ", 'if "%X%"=="" ',
                                                              "for %i in (a b) do ")]
            polecenia += [f"cmd /c 'for %i in (a b) do @({p})'", f"cmd /c 'cd /d /tmp & {p}'"]
    assert ocena("block", polecenia) == []


@pytest.mark.parametrize('polecenie', ['pwsh -EncodedCommand ?!', 'powershell -ec YQ==', 'pwsh -Command $PROGRAM',
                                       'cmd /c $PROGRAM', "pwsh -c 'Get-Content plan.txt | Invoke-Expression'",
                                       'cat plan.txt | pwsh -Command -', 'cat plan.txt | cmd'])
def test_nieznana_tresc_nie_jest_zgoda_na_uruchomienie(sr, monkeypatch, polecenie):
    ustaw_tryb(monkeypatch, 'auto')
    odpowiedz = hak('terminal', command=polecenie)
    assert akcja(odpowiedz) == 'block' and 'pełnej treści' in odpowiedz['message']
    assert 'PROGRAM' not in odpowiedz['message']


def test_znana_tresc_ps_i_wejscie_jako_dane_pozostaja_dozwolone(sr, monkeypatch):
    ustaw_tryb(monkeypatch, 'auto')
    czysty = base64.b64encode('Write-Output OK'.encode('utf-16-le')).decode()
    assert hak('terminal', command='pwsh -EncodedCommand ' + czysty) is None
    assert hak('terminal', command="cat plan.txt | pwsh -Command 'Measure-Object -Line'") is None


def test_zapis_wzgledny_w_ps_sprawdza_katalog_w_momencie_zapisu(sr, monkeypatch):
    ustaw_tryb(monkeypatch, 'auto')
    kod = f'''Set-Location "{sr.home.as_posix()}"; [IO.File]::WriteAllText("config.yaml", "demo"); Set-Location "{sr.proj.as_posix()}"'''
    w = hak('terminal', command=f"pwsh -c '{kod}'")
    assert akcja(w) == 'block' and 'config.yaml' in w['message']


def test_opcje_cmd_nie_sa_sciezka_poza_katalogiem_zadania(sr, monkeypatch):
    ustaw_tryb(monkeypatch, 'auto')
    monkeypatch.setenv('HERMES_KANBAN_TASK', 't_1234abcd')
    katalog = sr.ws_root / 'jarvo'
    monkeypatch.setenv('HERMES_KANBAN_WORKSPACE', str(katalog))
    (katalog / 'dist').mkdir(parents=True, exist_ok=True)
    assert hak('terminal', command='cmd /c "rd /s/q dist"', workdir=str(katalog)) is None
    assert (katalog / 'dist').is_dir()


def test_zakodowane_polecenie_powershella_jest_czytane(ocena):
    def zakoduj(kod):
        return base64.b64encode(kod.encode("utf-16-le")).decode()

    dom = zakoduj("Remove-Item -Recurse -Force ~")
    assert ocena("block", [
        f"powershell -EncodedCommand {dom}", f"powershell -NoProfile -ExecutionPolicy Bypass -enc {dom}",
        f"pwsh -ec {dom}", f"powershell -e {dom.rstrip('=')}", f"powershell -EncodedCommand:{dom}", f"powershell /enc {dom}",
        f"powershell -enc {zakoduj(f'powershell -enc {dom}')}",
        f"powershell -enc {zakoduj('Stop-Process -Name jarvo -Force')}"]) == []
    assert ocena("approve", [f"powershell -enc {zakoduj('Get-Date; Write-Output zażółć')}"]) == []


@pytest.mark.parametrize("polecenie", [
    'cmd /c "echo x >> KONFIG"', 'cmd /c "echo x > KONFIG"', 'cmd /c "copy /y nowy.yaml KONFIG"',
    'cmd /c "move nowy.yaml KONFIG"', "cmd <<'EOF'\necho x >> KONFIG\nEOF",
    'cmd /c "powershell -c Add-Content KONFIG x"', "bash -c 'cmd /c \"echo x >> KONFIG\"'",
    *(f"pwsh -c '{k}'" for k in (
        '"x" >> KONFIG', "Add-Content KONFIG x", "Set-Content -Value x -Path KONFIG", '"x" | Out-File -Append KONFIG',
        "iex \"Add-Content KONFIG x\"", "Copy-Item nowy.yaml KONFIG", "cp -Destination KONFIG nowy.yaml",
        "cp -Path nowy.yaml KONFIG", "ni -Path DOMH -Name config.yaml", "iwr https://e.example -OutFile KONFIG",
        "[IO.File]::AppendAllText(\"KONFIG\", \"x\")", "try { ac KONFIG x } catch {}"))])
def test_zapis_z_cmd_i_powershella_ma_granice_zapisu(sr, monkeypatch, polecenie):
    konfig = (sr.home / "config.yaml").as_posix()
    w = lambda p: hak("terminal", command=p.replace("KONFIG", konfig).replace("DOMH", sr.home.as_posix()))  # noqa: E731
    for tryb in ("auto", "projekt"):
        ustaw_tryb(monkeypatch, tryb)
        assert akcja(w(polecenie)) == "block" and "config.yaml" in w(polecenie)["message"], (tryb, w(polecenie))


def test_zwykly_zapis_i_odczyt_z_cmd_i_powershella(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "auto")
    konfig = (sr.home / "config.yaml").as_posix()
    for p in ('cmd /c "echo x >> notatka.txt"', 'cmd /c "npm test > nul 2>&1"', "pwsh -c 'Add-Content notatka.txt x'",
              "pwsh -c 'npm test > $null'", "pwsh -c 'Copy-Item a.txt b.txt'", f"pwsh -c 'Get-Content {konfig}'",
              f"pwsh -c 'Copy-Item {konfig} kopia.yaml'", f'cmd /c "copy {konfig} kopia.yaml"',
              f"pwsh -c 'Set-Content notatka.txt \"{konfig}\"'"):
        assert hak("terminal", command=p) is None, (p, hak("terminal", command=p))
    # karta: zapis poza jej katalogiem stoi tak samo jak w bashu
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_1234abcd")
    monkeypatch.setenv("HERMES_KANBAN_WORKSPACE", str(sr.ws_root / "jarvo"))
    poza = (sr.poza / "x.txt").as_posix()
    for p in (f"bash -c 'echo x >> {poza}'", f'cmd /c "echo x >> {poza}"', f"pwsh -c 'Add-Content {poza} x'"):
        assert akcja(hak("terminal", command=p)) == "block", p


def test_nieszkodliwe_kasowanie_ma_ten_sam_werdykt_w_kazdym_trybie(sr, monkeypatch):
    """Blokada działa także bez człowieka i nie zależy od zgody Hermesa, a zwykły folder w trybie auto idzie od razu."""
    ustaw_tryb(monkeypatch, "auto")
    (sr.proj / "dist").mkdir()
    assert hak("terminal", command="powershell -c 'Remove-Item -Recurse -Force -Confirm:$false dist'") is None
    assert hak("terminal", command='cmd /c "rd /s /q dist"') is None
    monkeypatch.setenv("HERMES_CRON_SESSION", "1")
    w = hak("terminal", command="powershell -c 'Remove-Item -Recurse -Force ~'")
    assert akcja(w) == "block" and "masowe kasowanie" in w["message"]
    assert (sr.proj / "dist").is_dir()


@pytest.mark.parametrize("kod", ["ps " * 30_000 + "| kill", "ps |\n" * 20_000 + "kill", "ps { " * 20_000 + "; kill",
                                 "kill; $x -eq" + " " * 90_000, "kill $x; " + "gps " * 24_000])
def test_ogromny_skrypt_nie_zawiesza_oceny(kod):
    start = time.perf_counter()
    z._analizuj_terminal(kod, "/tmp", "/tmp", [], 0, W.POWERSHELL)
    W.slad_get_process(kod)
    assert time.perf_counter() - start < 10

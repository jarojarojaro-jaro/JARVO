# Jarvo natywnie: instalacja jednym poleceniem na Windows 10/11 (docs/NATYWNIE.md, L01 i c3).
#
#   irm https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.ps1 | iex
#
# Bez administratora, bez WSL, bez Dockera i bez restartu. Skrypt zna tylko dwa pliki dla architektury komputera:
# uv i Pythona 3.13 (python-build-standalone). Adresy i sumy sha256 sa wpisane ponizej, te same co
# w vendor/natywne.lock.json (tests/test_natywne_cli.py pilnuje zgodnosci). Kroki:
#   1. korzen: $env:JARVO_ROOT (wzgledny albo z ~ liczony od biezacego katalogu, pelny wraca do zmiennej) albo
#      %LOCALAPPDATA%\Jarvo; katalog programu ma sciezke ASCII (przy polskich znakach
#      krotka nazwa 8.3 korzenia, jak jarvo/sciezki.py),
#   2. uv i Python do <root>\program\narzedzia\<nazwa>\<wersja>: suma przed rozpakowaniem (SHA-256 z .NET), tar.exe
#      dla tar.gz, ZipFile z .NET dla zip; znacznik .jarvo-suma jak w jarvo/pobieracz.py, wiec instalator
#      w Pythonie niczego nie pobiera drugi raz,
#   3. kod Jarva: ref ($env:JARVO_REF albo galaz stabilna) -> SHA przez API GitHuba, archiwum tego commitu do
#      <root>\program\app\<sha12> (nowa wersja obok starej), rozpakowane Pythonem z kroku 2 (nazwy plikow w UTF-8;
#      tar.exe czyta je w stronie kodowej systemu i psul polskie litery w nazwach notatek skarbca),
#   4. python -I -X utf8 <app>\jarvo\start.py instaluj: dalej instalator w Pythonie (jarvo/instalator.py), juz bez
#      JARVO_TOKEN w otoczeniu (klucz byl potrzebny tylko do pobrania kodu).
# Drugie uruchomienie niczego nie psuje: sprawdzone pliki zostaja, gotowe kroki sa pomijane.
#
# Zmienne (opcjonalne): JARVO_ROOT, JARVO_REF (galaz, tag albo pelny SHA), JARVO_TOKEN (klucz do prywatnej kopii
# repo: idzie tylko w naglowku do api.github.com, nigdy na ekran), JARVO_NO_AUTOSTART=1, JARVO_WEB_LOKALNIE=1,
# JARVO_BEZ_PATH=1 (polecenie jarvo tylko w <root>\bin, PATH uzytkownika bez zmian: proby),
# JARVO_JEZYK=pl albo en (inaczej jezyk Windows),
# JARVO_DRY_RUN=1 (tylko plan, bez pobierania i zapisu; JARVO_FAKE_ARCH udaje wtedy architekture).
# Ten sam skrypt pod krotszym adresem: install.ps1 z katalogu glownego repo przekazuje tutaj (stare linki).
#
# Plik tylko ASCII i bez BOM: Windows PowerShell 5.1 czyta skrypt bez BOM w stronie kodowej ANSI, a `irm | iex`
# zostawia BOM w tekscie. Calosc dziala w bloku `& { }`: funkcje i ustawienia (ErrorActionPreference) nie zostaja
# w sesji uzytkownika po `irm | iex`.

& {
  $ErrorActionPreference = 'Stop'
  $ProgressPreference = 'SilentlyContinue'      # pasek Invoke-WebRequest spowalnia pobieranie kilkukrotnie
  try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
  } catch {
    Write-Verbose "TLS 1.2: $_"
  }

  $JarvoRepo = 'jarojarojaro-jaro/JARVO'
  $JarvoNaSucho = $env:JARVO_DRY_RUN -eq '1'
  # vendor/natywne.lock.json: uv 0.14.0 i python313 3.13.17+20261021. Windows ARM64: uv natywny, Python x64
  # w emulacji (decyzja I27: cryptography 50 nie ma kola win_arm64).
  $JarvoPliki = @(
    @{ platforma = 'windows-x64'; nazwa = 'uv'; katalog = '0.14.0'; format = 'zip'; poziom = 0; rozmiar = 15809813
       url = 'https://github.com/astral-sh/uv/releases/download/0.14.0/uv-x86_64-pc-windows-msvc.zip'
       sha256 = '4599e5fcab7f4eb1c1524c2ead0a95f825971b5d32015cdc22477193b4b7e27f' }
    @{ platforma = 'windows-x64'; nazwa = 'python313'; katalog = '3.13.17'; format = 'tar.gz'; poziom = 1; rozmiar = 21986637
       url = 'https://github.com/astral-sh/python-build-standalone/releases/download/20261021/cpython-3.13.17%2B20261021-x86_64-pc-windows-msvc-install_only_stripped.tar.gz'
       sha256 = '56cde3b1a1dcc36576753cb408ee0c3568d211baafa0eee40423adc147c480f2' }
    @{ platforma = 'windows-arm64'; nazwa = 'uv'; katalog = '0.14.0'; format = 'zip'; poziom = 0; rozmiar = 16033577
       url = 'https://github.com/astral-sh/uv/releases/download/0.14.0/uv-aarch64-pc-windows-msvc.zip'
       sha256 = '8499027486706f43a068b484e8ff22cc2eafe84d9207da46de848832544ff404' }
    @{ platforma = 'windows-arm64'; nazwa = 'python313'; katalog = '3.13.17'; format = 'tar.gz'; poziom = 1; rozmiar = 21986637
       url = 'https://github.com/astral-sh/python-build-standalone/releases/download/20261021/cpython-3.13.17%2B20261021-x86_64-pc-windows-msvc-install_only_stripped.tar.gz'
       sha256 = '56cde3b1a1dcc36576753cb408ee0c3568d211baafa0eee40423adc147c480f2' }
  )

  # Jezyk komputera, jak w jarvo/angielski.py: JARVO_JEZYK=pl|en albo jezyk Windows uzytkownika.
  # Kazdy tekst dla czlowieka to para: po polsku, po angielsku.
  function JarvoTekst([string]$Pl, [string]$En) {
    $jezyk = ([string]$env:JARVO_JEZYK).Trim()
    if (@('pl', 'en') -notcontains $jezyk) { $jezyk = [Globalization.CultureInfo]::CurrentUICulture.TwoLetterISOLanguageName }
    if ($jezyk -eq 'pl' -or -not $En) { return $Pl }
    return $En
  }

  function JarvoKrok([string]$Pl, [string]$En) { Write-Host "[jarvo] $(JarvoTekst $Pl $En)" }
  function JarvoPlan([string]$Pl, [string]$En) {
    Write-Host "  ($(JarvoTekst 'na sucho' 'dry run')) $(JarvoTekst $Pl $En)" -ForegroundColor DarkGray
  }
  function JarvoBlad([string]$Pl, [string]$En) { throw "JARVO: $(JarvoTekst $Pl $En)" }

  # Program spoza PowerShella. W Windows PowerShell 5.1 wiersz na stderr przy przekierowaniu staje sie bledem,
  # a przy ErrorActionPreference=Stop przerywa skrypt (curl.exe pisze tam pasek postepu): decyduje kod wyjscia.
  # Wywolanie bez przechwycenia, wiec program pisze wprost do konsoli (pasek, kolory, polskie znaki).
  function JarvoProgram([string]$Plik, [string[]]$Argumenty, [string]$Blad, [int[]]$Dozwolone = @(0)) {
    $stary = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
      & $Plik @Argumenty
      $kod = $LASTEXITCODE
    } finally {
      $ErrorActionPreference = $stary
    }
    if ($Dozwolone -notcontains $kod) { JarvoBlad "$Blad (kod $kod)" "$Blad (code $kod)" }
  }

  function JarvoSuma([string]$Plik) {
    # SHA-256 wprost z .NET: Get-FileHash jest w module Microsoft.PowerShell.Utility, ktorego PowerShell nie laduje
    # przy okrojonym PSModulePath (np. w procesie z wyczyszczonym srodowiskiem)
    $strumien = [System.IO.File]::OpenRead($Plik)
    try {
      $sha = [System.Security.Cryptography.SHA256]::Create()
      try { $bajty = $sha.ComputeHash($strumien) } finally { $sha.Dispose() }
    } finally {
      $strumien.Dispose()
    }
    return (-join ($bajty | ForEach-Object { $_.ToString('x2') }))
  }

  function JarvoArchitektura {
    if ($JarvoNaSucho -and $env:JARVO_FAKE_ARCH) { return [string]$env:JARVO_FAKE_ARCH }
    try {
      # wartosc systemowa = architektura procesora, takze z procesu x64 w emulacji na ARM64
      $klucz = 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
      $a = (Get-ItemProperty -LiteralPath $klucz -Name PROCESSOR_ARCHITECTURE -ErrorAction Stop).PROCESSOR_ARCHITECTURE
      if ($a) { return [string]$a }
    } catch {
      Write-Verbose "architektura z rejestru: $_"
    }
    if ($env:PROCESSOR_ARCHITEW6432) { return [string]$env:PROCESSOR_ARCHITEW6432 }
    return [string]$env:PROCESSOR_ARCHITECTURE
  }

  function JarvoPlatforma([string]$Architektura) {
    switch ($Architektura.ToUpperInvariant()) {
      'AMD64' { return 'windows-x64' }
      'ARM64' { return 'windows-arm64' }
    }
    JarvoBlad "Jarvo potrzebuje 64-bitowego Windowsa 10 albo 11 (x64 albo ARM64), a ten komputer ma architekture '$Architektura'." `
      "Jarvo needs 64-bit Windows 10 or 11 (x64 or ARM64), but this computer is '$Architektura'."
  }

  # JARVO_ROOT wzgledny albo z ~ liczymy od biezacego katalogu PowerShella (GetFullPath liczylby od katalogu procesu
  # .NET, ktory po cd w PowerShellu jest inny), a pelna sciezka wraca do $env:JARVO_ROOT: instalator w Pythonie,
  # jarvo.cmd (--korzen) i autostart dostaja ten sam korzen
  # stara instalacja z WSL w tym katalogu: dysk dystrybucji w wsl\ albo polecenie jarvo.cmd wolajace wsl.exe
  function JarvoStaryKatalog([string]$Korzen) {
    if (Test-Path -LiteralPath (Join-Path $Korzen 'wsl')) { return $true }
    $cmd = Join-Path $Korzen 'bin\jarvo.cmd'
    return (Test-Path -LiteralPath $cmd) -and -not ((Get-Content -LiteralPath $cmd -Raw) -match 'Jarvo natywnie')
  }

  function JarvoKorzen {
    $r = $env:JARVO_ROOT
    if (-not $r) {
      if (-not $env:LOCALAPPDATA) {
        JarvoBlad 'brak zmiennej LOCALAPPDATA: ustaw JARVO_ROOT na katalog instalacji.' `
          'the LOCALAPPDATA variable is missing: set JARVO_ROOT to the installation folder.'
      }
      $domyslny = [IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'Jarvo'))
      # stara instalacja z WSL zajmuje domyslny katalog: wersja natywna obok, w Jarvo-natywnie (uprawnienia starego
      # katalogu i dysku WSL bez zmian)
      $obok = $domyslny + '-natywnie'
      if ((Test-Path -LiteralPath (Join-Path $obok 'program')) -or (JarvoStaryKatalog $domyslny)) {
        $env:JARVO_ROOT = $obok
        return $obok
      }
      return $domyslny
    }
    try {
      $pelna = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($r)
    } catch {
      $pelna = ''
    }
    if ($pelna -notmatch '^([A-Za-z]:\\|\\\\[^\\])') {
      JarvoBlad "JARVO_ROOT='$r' to nie sciezka katalogu na dysku: podaj pelna sciezke (np. D:\Jarvo) i uruchom polecenie ponownie." `
        "JARVO_ROOT='$r' is not a folder on a disk: give the full path (e.g. D:\Jarvo) and run the command again."
    }
    $pelna = [IO.Path]::GetFullPath($pelna).TrimEnd('\')
    if ($pelna -match '^[A-Za-z]:$') { $pelna += '\' }
    $env:JARVO_ROOT = $pelna
    return $pelna
  }

  # <program> jak w jarvo/sciezki.py: sciezka ASCII (espeak-ng, OpenCV i Tesseract maja waskie API sciezek)
  function JarvoKatalogProgramu([string]$Korzen) {
    $p = Join-Path $Korzen 'program'
    if ($p -notmatch '[^\x00-\x7F]') { return $p }
    if ($JarvoNaSucho) { return $p }
    New-Item -ItemType Directory -Force -Path $Korzen | Out-Null
    $krotki = (New-Object -ComObject Scripting.FileSystemObject).GetFolder($Korzen).ShortPath
    $p = Join-Path $krotki 'program'
    if ($p -match '[^\x00-\x7F]') {
      JarvoBlad "sciezka $Korzen ma znaki spoza ASCII, a system nie podal krotkiej nazwy. Ustaw JARVO_ROOT na katalog z samymi literami ASCII (np. C:\Jarvo) i uruchom polecenie ponownie." `
        "the path $Korzen has non-ASCII characters and the system gave no short name. Set JARVO_ROOT to a folder with ASCII letters only (e.g. C:\Jarvo) and run the command again."
    }
    return $p
  }

  # Pobranie z suma sprawdzana przed uzyciem; plik juz obecny z dobra suma = bez sieci
  function JarvoPobierz([string]$Url, [string]$Cel, [string]$Sha256) {
    if ((Test-Path -LiteralPath $Cel) -and ((JarvoSuma $Cel) -eq $Sha256)) { return }
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $Cel) | Out-Null
    $czesc = "$Cel.czesc"
    Remove-Item -LiteralPath $czesc -Force -ErrorAction SilentlyContinue
    JarvoSciagnij $Url $czesc
    $suma = JarvoSuma $czesc
    if ($suma -ne $Sha256) {
      Remove-Item -LiteralPath $czesc -Force
      JarvoBlad ("suma sha256 pliku $Url sie nie zgadza (jest $($suma.Substring(0, 12))..., ma byc " +
                 "$($Sha256.Substring(0, 12))...). Plik usuniety, niczego nie uruchomilem.") `
        ("the sha256 checksum of $Url doesn't match (it is $($suma.Substring(0, 12))..., it should be " +
         "$($Sha256.Substring(0, 12))...). The file was deleted, nothing was run.")
    }
    Move-Item -LiteralPath $czesc -Destination $Cel -Force
  }

  # curl.exe (Windows 10 1803+) z paskiem postepu; bez niego Invoke-WebRequest. Serwer, ktory przyjal polaczenie
  # i zamilkl, nie wstrzyma instalacji: koniec po minucie bez ani jednego bajtu
  function JarvoSciagnij([string]$Url, [string]$Cel) {
    $curl = Join-Path $env:SystemRoot 'System32\curl.exe'
    if (Test-Path -LiteralPath $curl) {
      JarvoProgram $curl @('-fL', '--connect-timeout', '30', '--speed-limit', '1', '--speed-time', '60', '--retry', '3', '--retry-delay', '2', '--progress-bar', '-o', $Cel, $Url) (JarvoTekst "nie udalo sie pobrac $Url (siec?). Uruchom polecenie ponownie" "couldn't download $Url (network?). Run the command again")
    } else {
      Invoke-WebRequest -UseBasicParsing -TimeoutSec 120 -Uri $Url -OutFile $Cel
    }
  }

  function JarvoGotoweNarzedzie($Wpis, [string]$Cel) {
    $program = if ($Wpis.nazwa -eq 'python313') { 'python.exe' } else { 'uv.exe' }
    $znacznik = Join-Path $Cel '.jarvo-suma'
    return (Test-Path -LiteralPath (Join-Path $Cel $program) -PathType Leaf) -and `
      (Test-Path -LiteralPath $znacznik -PathType Leaf) -and ([IO.File]::ReadAllText($znacznik).Trim() -eq $Wpis.sha256)
  }

  function JarvoKatalogNarzedzia([string]$Program, $Wpis) {
    $baza = Join-Path $Program ("narzedzia\{0}\{1}" -f $Wpis.nazwa, $Wpis.katalog)
    if (JarvoGotoweNarzedzie $Wpis $baza) { return $baza }
    $wariant = Join-Path $Program ("narzedzia\{0}\r{1}" -f $Wpis.nazwa, $Wpis.sha256.Substring(0, 12))
    if ((Test-Path -LiteralPath $baza) -or (JarvoGotoweNarzedzie $Wpis $wariant)) { return $wariant }
    return $baza
  }

  # Narzedzie do <program>\narzedzia\<nazwa>\<wersja>: rozpakowanie do <wersja>.new, znacznik z suma, zmiana nazwy
  function JarvoNarzedzie($Wpis, [string]$Cel, [string]$Pobrane) {
    if (JarvoGotoweNarzedzie $Wpis $Cel) {
      JarvoKrok "$($Wpis.nazwa) $($Wpis.katalog): juz jest" "$($Wpis.nazwa) $($Wpis.katalog): already there"
      return
    }
    $plik = $Wpis.url.Substring($Wpis.url.LastIndexOf('/') + 1)
    $archiwum = Join-Path $Pobrane ('{0}-{1}' -f $Wpis.sha256.Substring(0, 16), $plik)
    if ($JarvoNaSucho) {
      JarvoPlan "pobierz $($Wpis.url)" "download $($Wpis.url)"
      JarvoPlan "  sha256 $($Wpis.sha256) -> $archiwum"
      JarvoPlan "  rozpakuj ($($Wpis.format), poziom $($Wpis.poziom)) -> $Cel" `
        "  unpack ($($Wpis.format), level $($Wpis.poziom)) -> $Cel"
      return
    }
    $opis = "$($Wpis.nazwa) $($Wpis.katalog) ($([math]::Round($Wpis.rozmiar / 1MB)) MB)"
    JarvoKrok "pobieram $opis" "downloading $opis"
    JarvoPobierz $Wpis.url $archiwum $Wpis.sha256
    $nowy = Join-Path (Split-Path -Parent $Cel) ([IO.Path]::GetRandomFileName())
    New-Item -ItemType Directory -Force -Path $nowy | Out-Null
    if ($Wpis.format -eq 'zip') {
      # ZIP wprost z .NET: Expand-Archive to funkcja modulu z PSModulePath, a Windows PowerShell 5.1 uruchomiony
      # przez inny program (cmd, Python, edytor) z sesji PowerShella 7 dziedziczy jej sciezke modulow, dostaje
      # modul Archive siodemki i konczy sie bledem "Cannot find an overload for ExtractToDirectory"
      [void][System.Reflection.Assembly]::LoadWithPartialName('System.IO.Compression.FileSystem')
      [System.IO.Compression.ZipFile]::ExtractToDirectory($archiwum, $nowy)
    } else {
      $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
      JarvoProgram $tar @('-xzf', $archiwum, '-C', $nowy, "--strip-components=$($Wpis.poziom)") (JarvoTekst "nie udalo sie rozpakowac $archiwum" "couldn't unpack $archiwum")
    }
    [IO.File]::WriteAllText((Join-Path $nowy '.jarvo-suma'), "$($Wpis.sha256)`n")
    if (-not (JarvoGotoweNarzedzie $Wpis $nowy)) {
      JarvoBlad "Brak programu w $archiwum." "Missing program in $archiwum."
    }
    $stary = $null
    if (Test-Path -LiteralPath $Cel) {
      $stary = "$Cel.stary-$PID"
      if (Test-Path -LiteralPath $stary) { JarvoBlad "Katalog kopii zajety: $stary" "Backup directory in use: $stary" }
      Move-Item -LiteralPath $Cel -Destination $stary -ErrorAction Stop
    }
    try { Move-Item -LiteralPath $nowy -Destination $Cel -ErrorAction Stop }
    catch {
      if ($stary -and -not (Test-Path -LiteralPath $Cel)) { Move-Item -LiteralPath $stary -Destination $Cel }
      throw
    }
    JarvoKrok "$($Wpis.nazwa) $($Wpis.katalog): $Cel"
  }

  function JarvoNaglowki {
    $h = @{ 'User-Agent' = 'jarvo-instalator' }
    if ($env:JARVO_TOKEN) { $h['Authorization'] = 'Bearer ' + $env:JARVO_TOKEN }
    return $h
  }

  function JarvoUkryty {
    if ($env:JARVO_TOKEN) { return " (Authorization: Bearer <$(JarvoTekst 'ukryty' 'hidden')>)" }
    return ''
  }

  # ref -> pelny SHA (Accept: application/vnd.github.sha zwraca sam SHA, bez JSON)
  function JarvoWersja([string]$Ref) {
    if ($Ref -match '^[0-9a-fA-F]{40}$') { return $Ref.ToLowerInvariant() }
    $adres = "https://api.github.com/repos/$JarvoRepo/commits/$Ref"
    if ($JarvoNaSucho) {
      JarvoPlan "GET $adres$(JarvoUkryty)"
      return $null
    }
    $h = JarvoNaglowki
    $h['Accept'] = 'application/vnd.github.sha'
    try {
      $odp = Invoke-WebRequest -UseBasicParsing -TimeoutSec 120 -Uri $adres -Headers $h
    } catch {
      JarvoBlad "nie znalazlem wersji '$Ref' w $JarvoRepo ($($_.Exception.Message)). Prywatna kopia repo: ustaw JARVO_TOKEN." `
        "couldn't find version '$Ref' in $JarvoRepo ($($_.Exception.Message)). Private copy of the repo: set JARVO_TOKEN."
    }
    $tresc = $odp.Content
    if ($tresc -is [byte[]]) { $tresc = [Text.Encoding]::ASCII.GetString($tresc) }
    $sha = ([string]$tresc).Trim().ToLowerInvariant()
    if ($sha -notmatch '^[0-9a-f]{40}$') {
      JarvoBlad "API GitHuba nie podalo SHA dla '$Ref'." "the GitHub API gave no SHA for '$Ref'."
    }
    return $sha
  }

  # Archiwum kodu z commitu $Sha. Prywatna kopia: API przekierowuje na jednorazowy adres codeload, a .NET nie
  # przenosi naglowka Authorization na inny adres po przekierowaniu, wiec klucz trafia tylko do api.github.com.
  function JarvoAdresKodu([string]$Sha) {
    if ($env:JARVO_TOKEN) { return "https://api.github.com/repos/$JarvoRepo/tarball/$Sha" }
    return "https://codeload.github.com/$JarvoRepo/tar.gz/$Sha"
  }

  # Archiwum tar.gz kodu do $Cel bez katalogu z archiwum (poziom 1), Pythonem z kroku 2: tarfile czyta nazwy plikow
  # jako UTF-8 i pilnuje sciezek (filtr "data", jak jarvo/pobieracz.py przy `jarvo update`). tar.exe z Windows czyta
  # nazwy z naglowka tar w stronie kodowej systemu: notatki wiedza\bledy\*.md z polskimi literami w nazwie trafialy
  # na dysk ze znieksztalcona nazwa, a swiezy skarbiec mial martwe linki (lint w `jarvo doctor`).
  # Kod Pythona bez cudzyslowow: Windows PowerShell 5.1 nie zabezpiecza ich w argumentach programow.
  function JarvoRozpakujKod([string]$Python, [string]$Archiwum, [string]$Cel) {
    $kod = 'import sys, tarfile; t = tarfile.open(sys.argv[1]); m = [x for x in t.getmembers() if ''/'' in x.name]; [setattr(x, ''name'', x.name.split(''/'', 1)[1]) for x in m]; t.extractall(sys.argv[2], members=m, filter=''data''); t.close()'
    JarvoProgram $Python @('-I', '-X', 'utf8', '-c', $kod, $Archiwum, $Cel) (JarvoTekst 'nie udalo sie rozpakowac kodu Jarva' 'couldn''t unpack Jarvo''s code')
  }

  # Kod Jarva z commitu $Sha do $Cel (bez .git); .jarvo-wersja = pelny SHA dla instalatora i `jarvo --wersja`,
  # .jarvo-ref = ref z JARVO_REF (albo stabilna): `jarvo update` sprawdza potem ten sam ref (jarvo/aktualizacja.py)
  function JarvoKod([string]$Sha, [string]$Cel, [string]$Pobrane, [string]$Python, [string]$Ref) {
    $archiwum = Join-Path $Pobrane "jarvo-$Sha.tar.gz"
    $adres = JarvoAdresKodu $Sha
    if ($JarvoNaSucho) {
      $naglowek = JarvoUkryty
      JarvoPlan "pobierz $adres$naglowek" "download $adres$naglowek"
      JarvoPlan "  rozpakuj (tar.gz, poziom 1) -> $Cel" "  unpack (tar.gz, level 1) -> $Cel"
      return
    }
    if (Test-Path -LiteralPath (Join-Path $Cel 'jarvo\start.py')) {
      JarvoKrok "kod Jarva $($Sha.Substring(0, 12)): juz jest" "Jarvo code $($Sha.Substring(0, 12)): already there"
      return
    }
    JarvoKrok "pobieram kod Jarva $($Sha.Substring(0, 12))" "downloading Jarvo code $($Sha.Substring(0, 12))"
    New-Item -ItemType Directory -Force -Path $Pobrane | Out-Null
    Remove-Item -LiteralPath $archiwum -Force -ErrorAction SilentlyContinue
    if ($env:JARVO_TOKEN) {
      Invoke-WebRequest -UseBasicParsing -TimeoutSec 120 -Uri $adres -Headers (JarvoNaglowki) -OutFile $archiwum
    } else {
      JarvoSciagnij $adres $archiwum
    }
    $nowy = "$Cel.new"
    if (Test-Path -LiteralPath $nowy) { Remove-Item -LiteralPath $nowy -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $nowy | Out-Null
    JarvoRozpakujKod $Python $archiwum $nowy
    if (-not (Test-Path -LiteralPath (Join-Path $nowy 'jarvo\start.py'))) {
      JarvoBlad "archiwum $adres nie ma jarvo\start.py (zly ref? ustaw JARVO_REF)." `
        "the archive $adres has no jarvo\start.py (wrong ref? set JARVO_REF)."
    }
    [IO.File]::WriteAllText((Join-Path $nowy '.jarvo-wersja'), "$Sha`n")
    if ($Ref) { [IO.File]::WriteAllText((Join-Path $nowy '.jarvo-ref'), "$Ref`n") }
    # niepelny katalog po przerwanej probie (bez jarvo\start.py): Move-Item wsunalby nowy do srodka
    if (Test-Path -LiteralPath $Cel) { Remove-Item -LiteralPath $Cel -Recurse -Force }
    Move-Item -LiteralPath $nowy -Destination $Cel
    Remove-Item -LiteralPath $archiwum -Force -ErrorAction SilentlyContinue
  }

  # Instalator w Pythonie bez JARVO_TOKEN: klucz byl potrzebny tylko do pobrania kodu, a z otoczenia instalatora
  # przeszedlby do gita, uv, npm i serwisu Jarva. W sesji uzytkownika (irm | iex) klucz wraca po zakonczeniu.
  function JarvoUruchomInstalator([string]$Python, [string[]]$Argumenty) {
    $klucz = $env:JARVO_TOKEN
    Remove-Item -LiteralPath 'Env:JARVO_TOKEN' -ErrorAction SilentlyContinue
    try {
      JarvoProgram $Python $Argumenty (JarvoTekst 'instalator Jarva zakonczyl sie bledem (opis wyzej)' 'Jarvo''s installer ended with an error (described above)')
    } finally {
      if ($klucz) { $env:JARVO_TOKEN = $klucz }
    }
  }

  function JarvoInstaluj {
    JarvoKrok 'Jarvo natywnie: instalacja bez WSL i bez Dockera' 'Jarvo native: installing without WSL or Docker'
    $platforma = JarvoPlatforma (JarvoArchitektura)
    $korzen = JarvoKorzen
    $program = JarvoKatalogProgramu $korzen
    $pobrane = Join-Path $korzen 'cache\pobrane'
    JarvoKrok "platforma $platforma, katalog $korzen" "platform $platforma, folder $korzen"
    $python = $null
    foreach ($wpis in @($JarvoPliki | Where-Object { $_.platforma -eq $platforma })) {
      $cel = JarvoKatalogNarzedzia $program $wpis
      JarvoNarzedzie $wpis $cel $pobrane
      if ($wpis.nazwa -eq 'python313') { $python = Join-Path $cel 'python.exe' }
    }
    $ref = $env:JARVO_REF
    if (-not $ref) { $ref = 'stabilna' }
    $sha = JarvoWersja $ref
    if (-not $sha) { $sha = 'SHA-z-' + ($ref -replace '[^\w.-]', '_') }     # tylko na sucho: SHA zna dopiero API
    $app = Join-Path $program ('app\' + $sha.Substring(0, [math]::Min(12, $sha.Length)))
    JarvoKod $sha $app $pobrane $python $ref
    $argumenty = @('-I', '-X', 'utf8', (Join-Path $app 'jarvo\start.py'), 'instaluj')
    if ($env:JARVO_NO_AUTOSTART -eq '1') { $argumenty += '--bez-autostartu' }
    if ($env:JARVO_WEB_LOKALNIE -eq '1') { $argumenty += '--web-lokalnie' }
    if ($env:JARVO_BEZ_PATH -eq '1') { $argumenty += '--bez-path' }
    if ($JarvoNaSucho) {
      JarvoPlan ("$python " + ($argumenty -join ' '))
      return
    }
    JarvoUruchomInstalator $python $argumenty
    $bin = Join-Path $korzen 'bin'
    if ($env:JARVO_BEZ_PATH -eq '1') {
      JarvoKrok "Gotowe. Polecenie: $bin\jarvo.cmd (PATH bez zmian: JARVO_BEZ_PATH=1), np. $bin\jarvo.cmd panel." `
        "Done. Command: $bin\jarvo.cmd (PATH unchanged: JARVO_BEZ_PATH=1), e.g. $bin\jarvo.cmd panel."
      return
    }
    if (-not (@($env:Path -split ';') -contains $bin)) { $env:Path = "$env:Path;$bin" }   # to okno tez
    JarvoKrok ('Gotowe. Polecenie jarvo dziala w tym oknie i w kazdym nowym (Windows Terminal: po zamknieciu ' +
               'wszystkich jego okien): jarvo (rozmowa w terminalu), jarvo panel, jarvo status, jarvo doctor.') `
      ('Done. The jarvo command works in this window and in every new one (Windows Terminal: after closing all its ' +
       'windows): jarvo (chat in the terminal), jarvo panel, jarvo status, jarvo doctor.')
  }

  JarvoInstaluj
}

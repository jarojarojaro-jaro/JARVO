# Jarvo natywnie: instalacja jednym poleceniem na Windows 10/11 (docs/NATYWNIE.md, L01 i c3).
#
#   irm https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.ps1 | iex
#
# Bez administratora, bez WSL, bez Dockera i bez restartu. Skrypt zna tylko dwa pliki dla architektury komputera:
# uv i Pythona 3.13 (python-build-standalone). Adresy i sumy sha256 sa wpisane ponizej, te same co
# w vendor/natywne.lock.json (tests/test_natywne_cli.py pilnuje zgodnosci). Kroki:
#   1. korzen: $env:JARVO_ROOT (wzgledny albo z ~ liczony od biezacego katalogu, pelny wraca do zmiennej) albo
#      %LOCALAPPDATA%\Jarvo; katalog programu ma sciezke ASCII (przy polskich znakach
#      krotka nazwa 8.3 korzenia, jak rust/jarvo-fundament/src/sciezki.rs),
#   2. uv i Python do <root>\program\narzedzia\<nazwa>\<wersja>: suma przed rozpakowaniem (SHA-256 z .NET), tar.exe
#      dla tar.gz, ZipFile z .NET dla zip; znacznik .jarvo-suma jak w rust/jarvo-logika-instalacji/src/pobieracz.rs, wiec instalator
#      w Pythonie niczego nie pobiera drugi raz,
#   3. kod Jarva: ref ($env:JARVO_REF albo galaz stabilna) -> SHA przez API GitHuba, archiwum tego commitu do
#      <root>\program\app\<sha12> (nowa wersja obok starej), rozpakowane Pythonem z kroku 2 (nazwy plikow w UTF-8;
#      tar.exe czyta je w stronie kodowej systemu i psul polskie litery w nazwach notatek skarbca), potem modul
#      natywny jarvo_rdzen tego kodu: python <app>\scripts\rdzen.py zapewnij (wydanie GitHuba z suma),
#   4. python -I -X utf8 <app>\jarvo\start.py instaluj: dalej instalator w Pythonie (rust/jarvo-logika-instalacji/src/instalator.rs), juz bez
#      JARVO_TOKEN w otoczeniu (klucz byl potrzebny tylko do pobrania kodu).
# Drugie uruchomienie niczego nie psuje: sprawdzone pliki zostaja, gotowe kroki sa pomijane.
#
# Zmienne (opcjonalne): JARVO_ROOT, JARVO_REF (galaz, tag albo pelny SHA), JARVO_TOKEN (klucz do prywatnej kopii
# repo: idzie tylko w naglowku do api.github.com, nigdy na ekran), JARVO_NO_AUTOSTART=1, JARVO_WEB_LOKALNIE=1,
# JARVO_BEZ_PATH=1 (polecenie jarvo tylko w <root>\bin, PATH uzytkownika bez zmian: proby),
# JARVO_LEKKA=1 i JARVO_DODATKI (jak w install.sh), JARVO_EKRAN=0 (bez zywego ekranu),
# JARVO_DRY_RUN=1 (tylko plan, bez pobierania i zapisu; JARVO_FAKE_ARCH udaje wtedy architekture).
# W oknie konsoli skrypt pokazuje robota i jedna zywa linie postepu, a szczegoly pisze do <root>\logi\instalacja.log;
# potem oddaje ekran instalatorowi zmienna JARVO_EKRAN (rust/jarvo-logika-instalacji/src/ekran.rs). Przy
# przekierowaniu, w CI, w ISE i przy NO_COLOR: zwykly tekst linia po linii, zawsze po polsku (czyta go CI).
# Ekran i bledy mowia jezykiem Windows: polski albo, przy kazdym innym, angielski.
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

  function JarvoKrok([string]$Tekst) {
    if ($JarvoEkran.wlaczony) { JarvoDziennik $Tekst } else { Write-Host "[jarvo] $Tekst" }
  }
  function JarvoPlan([string]$Tekst) { Write-Host "  (na sucho) $Tekst" -ForegroundColor DarkGray }
  function JarvoBlad([string]$Pl, [string]$En) { throw "JARVO: $(if ($JarvoEkran.jezyk -eq 'en') { $En } else { $Pl })" }

  # ---------------------------------------------------------------- zywy ekran
  # Robot, napis i czasy te same co w rust/jarvo-logika-instalacji/src/ekran.rs (pilnuje tests/test_natywne_cli.py).
  $JarvoCzasLekka = 310
  $JarvoCzasPelna = 460
  $JarvoRobot = @'
................kk....
...............kggk...
...............kggk...
...kkkkkkkkkkkkksk....
..kwwwwwwwwwwwwwwwk...
.kwwwwwwwwwwwwwwwwwk..
krwwbbbbbbbbbbbbbwwrk.
rrwwbbbbbbbbbbbbbwwrr.
rrwwbbggbbggbbbbbwwrr.
rrwwbbggbbbbggbbbwwrr.
rrwwbbggbbggbbbbbwwrr.
rrwwbbbbbbbbbbbbbwwrr.
krwwwwwwwwwwwwwwwwsrk.
.kwsssssssssssssssk...
..kkkkrrrbbbrrrkkkk...
...krrrrrbbbrrrrrk....
..krrkrrrbbbrggkrrk...
..kddkrrrbbbrrrkddk...
..kwwkdddbbbdddkwwk...
...kkknnnnnnnnnkkk....
....kwwwrk..krwwwk....
....kkkkkk..kkkkkk....
'@
  $JarvoNapis = @'
..##...##...###...#..#...##....
...#..#..#..#..#..#..#..#..#...
...#..####..###...#..#..#..#...
#..#..#..#..#.#....##...#..#.gg
.##...#..#..#..#...##....##..gg
...............................
'@
  $JarvoBarwy = @{ k = '35;43;59'; w = '242;241;232'; s = '201;197;182'; r = '212;33;61'; d = '152;22;44'
                   b = '14;18;26'; g = '184;255;61'; n = '82;92;114' }
  # stan ekranu: wspolny dla funkcji, bo hashtable idzie przez referencje
  $JarvoEkran = @{ wlaczony = $false; jezyk = 'en' }
  if ([Globalization.CultureInfo]::CurrentUICulture.Name -like 'pl*') { $JarvoEkran.jezyk = 'pl' }

  # polskie litery jako \uXXXX, bo plik jest w ASCII
  function JarvoTekst([string]$Pl, [string]$En) {
    if ($JarvoEkran.jezyk -eq 'en') { return $En }
    return [regex]::Unescape($Pl)
  }

  function JarvoDziennik([string]$Tekst) {
    $wiersz = "$([DateTime]::Now.ToString('yyyy-MM-dd HH:mm:ss')) $Tekst`n"
    [IO.File]::AppendAllText($JarvoEkran.log, $wiersz, (New-Object System.Text.UTF8Encoding $false))
  }

  function JarvoBarwa([string]$Znak, [int]$Rodzaj) {
    if ($JarvoBarwy.ContainsKey($Znak)) { return "$Rodzaj;2;$($JarvoBarwy[$Znak])" }
    return [string]($Rodzaj + 1)
  }

  # dwa wiersze rysunku w jednym wierszu znakow: polbloki U+2580, U+2584 i pelny U+2588
  function JarvoPiksele([string]$Rysunek) {
    $wiersze = @($Rysunek -split "`r?`n")
    $e = [string][char]27
    for ($y = 0; $y -lt $wiersze.Count; $y += 2) {
      $w = New-Object System.Text.StringBuilder
      $teraz = ''
      for ($x = 0; $x -lt $wiersze[$y].Length; $x++) {
        $g = [string]$wiersze[$y][$x]
        $d = [string]$wiersze[$y + 1][$x]
        $styl = ''
        $znak = ' '
        if ($g -eq '.' -and $d -ne '.') { $znak = [char]0x2584; $styl = JarvoBarwa $d 38 }
        elseif ($g -ne '.' -and $d -eq '.') { $znak = [char]0x2580; $styl = JarvoBarwa $g 38 }
        elseif ($g -ne '.' -and $g -eq $d) { $znak = [char]0x2588; $styl = JarvoBarwa $g 38 }
        elseif ($g -ne '.') { $znak = [char]0x2580; $styl = (JarvoBarwa $g 38) + ';' + (JarvoBarwa $d 48) }
        if ($styl -ne $teraz) {
          [void]$w.Append("$e[0m")
          if ($styl) { [void]$w.Append("$e[${styl}m") }
          $teraz = $styl
        }
        [void]$w.Append($znak)
      }
      [void]$w.Append("$e[0m")
      $w.ToString()
    }
  }

  # Zywy ekran tylko w oknie konsoli z kodami sterujacymi; inaczej zostaje linia po linii
  function JarvoEkranStart([string]$Korzen, [string]$Program) {
    if ($JarvoNaSucho -or $env:JARVO_EKRAN -eq '0' -or $env:NO_COLOR -or $env:CI) { return }
    if ($Host.Name -ne 'ConsoleHost' -or -not $Host.UI.SupportsVirtualTerminal) { return }
    try {
      if ([Console]::IsOutputRedirected) { return }
      $JarvoEkran.kolumny = [Console]::WindowWidth
      if ($JarvoEkran.kolumny -lt 50 -or [Console]::WindowHeight -lt 12) { return }
      $logi = Join-Path $Korzen 'logi'
      New-Item -ItemType Directory -Force -Path $logi | Out-Null
      $JarvoEkran.log = Join-Path $logi 'instalacja.log'
      JarvoDziennik 'install.ps1'
    } catch {
      Write-Verbose "zywy ekran: $_"
      return
    }
    $JarvoEkran.razem = $JarvoCzasPelna
    if ($env:JARVO_LEKKA -eq '1') { $JarvoEkran.razem = $JarvoCzasLekka }
    $JarvoEkran.start = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $JarvoEkran.zegar = [Diagnostics.Stopwatch]::StartNew()
    $JarvoEkran.linia = ''
    $JarvoEkran.wlaczony = $true

    $JarvoEkran.wiersze = [Console]::WindowHeight
    $JarvoEkran.naprawa = Test-Path -LiteralPath (Join-Path $Program 'current.json')
    JarvoNaglowek
  }

  function JarvoNaglowek {
    $minuty = [math]::Floor(($JarvoEkran.razem + 30) / 60)
    $obok = @(JarvoPiksele $JarvoNapis) + ''
    if ($JarvoEkran.naprawa) {
      $obok += JarvoTekst 'Sprawdzam t\u0119 instalacj\u0119' 'Checking this installation'
      $obok += JarvoTekst 'i dok\u0142adam, czego brakuje.' 'and adding what''s missing.'
    } else {
      $obok += JarvoTekst 'Wprowadzam si\u0119 na Tw\u00F3j komputer.' 'I''m moving into your computer.'
      if ($env:SSH_CONNECTION) {
        $obok += JarvoTekst "Za oko\u0142o $minuty minut b\u0119d\u0119 gotowy." "I'll be ready in $minuty min or so."
      } else {
        $obok += JarvoTekst "Za oko\u0142o $minuty minut otworz\u0119 panel." "Panel opens in $minuty minutes or so."
      }
    }
    Write-Host ''
    if ($JarvoEkran.kolumny -lt 60) {
      foreach ($w in $obok) { Write-Host "  $w" }
    } else {
      $robot = @(JarvoPiksele $JarvoRobot)
      $gora = [int][math]::Floor(($robot.Count - $obok.Count + 1) / 2)
      for ($i = 0; $i -lt $robot.Count; $i++) {
        $prawa = ''
        if ($i -ge $gora -and ($i - $gora) -lt $obok.Count) { $prawa = $obok[$i - $gora] }
        Write-Host "  $($robot[$i])   $prawa"
      }
    }
    Write-Host ''
    Write-Host ''
  }

  # Nastepna czesc pobierania: ktora z 4, sekunda przebiegu, ile zwykle trwa
  function JarvoCzesc([int]$Ktora, [int]$Od, [int]$Ile) {
    if (-not $JarvoEkran.wlaczony) { return }
    $JarvoEkran.ktora = $Ktora
    $JarvoEkran.od = $Od
    $JarvoEkran.ile = $Ile
    $JarvoEkran.kiedy = $JarvoEkran.zegar.Elapsed.TotalSeconds
    JarvoLinia
  }

  # Zywa linia: pasek, procent, etap i czas do konca (jak Obraz::region w ekran.rs)
  function JarvoLinia {
    $e = [string][char]27
    if ([Console]::WindowWidth -ne $JarvoEkran.kolumny -or [Console]::WindowHeight -ne $JarvoEkran.wiersze) {
      # konsola zawinela stare wiersze po swojemu: czysty ekran zamiast liczenia wierszy
      $JarvoEkran.kolumny = [Console]::WindowWidth
      $JarvoEkran.wiersze = [Console]::WindowHeight
      $JarvoEkran.linia = ''
      Write-Host "$e[2;1H$e[J$e[H$e[2K" -NoNewline      # nie [2J: czesc terminali odklada wtedy ekran do historii
      JarvoNaglowek
    }
    $t = $JarvoEkran.zegar.Elapsed.TotalSeconds
    $reszta = $JarvoEkran.razem - $JarvoEkran.od - [math]::Min($t - $JarvoEkran.kiedy, $JarvoEkran.ile)
    $procent = [int][math]::Floor($t * 100 / ($t + $reszta))
    $szer = 18
    if ($JarvoEkran.kolumny -lt 70) { $szer = 10 } elseif ($JarvoEkran.kolumny -ge 100) { $szer = 26 }
    $minuty = [math]::Max(1, [int][math]::Round($reszta / 60))
    $czas = JarvoTekst "ok. $minuty min" "about $minuty min"
    $tekst = JarvoTekst "Pobieram Jarva: $($JarvoEkran.ktora) z 4" "Downloading Jarvo: $($JarvoEkran.ktora) of 4"
    $miejsce = [math]::Min($JarvoEkran.kolumny - 2, 96) - 2 - $szer - 10 - $czas.Length
    if ($tekst.Length -gt $miejsce) { $tekst = $tekst.Substring(0, $tekst.IndexOf(':')) }
    $pelne = [int][math]::Floor($procent * $szer / 100)
    $piksel = '38;5;107'
    if ([int][math]::Floor($t * 2) % 2 -eq 0) { $piksel = JarvoBarwa 'g' 38 }
    $blok = [string][char]0x2584
    $w = "  $e[$(JarvoBarwa 'r' 38)m$($blok * $pelne)$e[${piksel}m$blok$e[38;5;240m$($blok * ($szer - $pelne - 1))$e[0m" +
         "  $("$procent".PadLeft(3))%  $($tekst.PadRight($miejsce))  $e[38;5;245m$czas$e[0m"
    if ($w -ne $JarvoEkran.linia) {
      $JarvoEkran.linia = $w
      Write-Host "$e[?7l$e[1A`r$w$e[K"
      Write-Host "$e[?7h" -NoNewline
    }
  }

  # Program przy zywym ekranie: wyjscie do logu, a linia zyje w trakcie. Proces z .NET, bo Start-Process gubi w 5.1
  # kod wyjscia; argument z odstepem w cudzyslowie (cudzyslowow w argumentach nie ma, pilnuje test).
  function JarvoWTle([string]$Plik, [string[]]$Argumenty) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Plik
    $psi.Arguments = (@($Argumenty | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' ')
    $psi.WorkingDirectory = [Environment]::SystemDirectory
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [Text.Encoding]::UTF8
    $proces = [Diagnostics.Process]::Start($psi)
    $wyjscie = $proces.StandardOutput.ReadToEndAsync()
    $bledy = $proces.StandardError.ReadToEndAsync()
    while (-not $proces.WaitForExit(120)) { JarvoLinia }
    foreach ($tekst in @($wyjscie.Result, $bledy.Result)) {
      if ($tekst.Trim()) {
        JarvoDziennik $tekst.TrimEnd()
        $JarvoEkran.powod = @($tekst.Trim() -split "`r?`n")[-1]
      }
    }
    return $proces.ExitCode
  }

  # To samo polecenie z ustawieniami, z ktorymi ruszylo (bez klucza JARVO_TOKEN)
  function JarvoPonownie {
    $w = ''
    foreach ($n in 'JARVO_ROOT', 'JARVO_REF', 'JARVO_LEKKA', 'JARVO_DODATKI', 'JARVO_NO_AUTOSTART',
                   'JARVO_WEB_LOKALNIE', 'JARVO_BEZ_PATH') {
      $x = [Environment]::GetEnvironmentVariable($n)
      if ($x) { $w += "`$env:$n = '$($x.Replace("'", "''"))'; " }
    }
    return $w + 'irm https://jarvo.pl/install.ps1 | iex'
  }

  # Blad na zywym ekranie: co sie stalo, co zrobic (jedno polecenie), gdzie log
  function JarvoEkranBlad([string]$Tekst) {
    $e = [string][char]27
    JarvoDziennik "BLAD: $Tekst"
    # wiersze BLAD programow Jarva sa po polsku: po angielsku zostaja w logu
    if ($JarvoEkran.powod -and -not ($JarvoEkran.jezyk -eq 'en' -and $JarvoEkran.powod -match '^B\u0141\u0104D')) { $Tekst = $JarvoEkran.powod }
    Write-Host "$e[1A`r$e[J"
    Write-Host ("  $e[$(JarvoBarwa 'r' 38)m$([char]0x25A0)$e[0m $e[1m" +
                (JarvoTekst 'Nie uda\u0142o si\u0119 pobra\u0107 Jarva.' 'Jarvo could not be downloaded.') + "$e[0m")
    Write-Host "    $e[38;5;245m$($Tekst -replace '^JARVO: ', '')$e[0m"
    Write-Host ''
    Write-Host ('    ' + (JarvoTekst 'Sprawd\u017A internet i uruchom jeszcze raz (pobrane cz\u0119\u015Bci zostaj\u0105):' `
                                     'Check your connection and run it again (finished parts are kept):'))
    Write-Host "      $e[1m$(JarvoPonownie)$e[0m"
    Write-Host ''
    Write-Host "    $e[38;5;245m$(JarvoTekst 'Szczeg\u00F3\u0142y:' 'Details:') $($JarvoEkran.log)$e[0m"
    Write-Host ''
  }

  # Program spoza PowerShella. W Windows PowerShell 5.1 wiersz na stderr przy przekierowaniu staje sie bledem,
  # a przy ErrorActionPreference=Stop przerywa skrypt (curl.exe pisze tam pasek postepu): decyduje kod wyjscia.
  # Wywolanie bez przechwycenia, wiec program pisze wprost do konsoli (pasek, kolory, polskie znaki).
  function JarvoProgram([string]$Plik, [string[]]$Argumenty, [string]$Blad, [string]$BladEn, [int[]]$Dozwolone = @(0)) {
    if ($JarvoEkran.wlaczony) {
      $kod = JarvoWTle $Plik $Argumenty
    } else {
      $stary = $ErrorActionPreference
      $ErrorActionPreference = 'Continue'
      try {
        & $Plik @Argumenty
        $kod = $LASTEXITCODE
      } finally {
        $ErrorActionPreference = $stary
      }
    }
    if ($Dozwolone -notcontains $kod) { JarvoBlad "$Blad (kod $kod)" "$BladEn (code $kod)" }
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
      "Jarvo needs 64-bit Windows 10 or 11 (x64 or ARM64), and this computer is '$Architektura'."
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
      if (-not $env:LOCALAPPDATA) { JarvoBlad 'brak zmiennej LOCALAPPDATA: ustaw JARVO_ROOT na katalog instalacji.' 'LOCALAPPDATA is not set: point JARVO_ROOT to the installation folder.' }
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
        "JARVO_ROOT='$r' is not a folder on a disk: give a full path (e.g. D:\Jarvo) and run the command again."
    }
    $pelna = [IO.Path]::GetFullPath($pelna).TrimEnd('\')
    if ($pelna -match '^[A-Za-z]:$') { $pelna += '\' }
    $env:JARVO_ROOT = $pelna
    return $pelna
  }

  # <program> jak w rust/jarvo-fundament/src/sciezki.rs: sciezka ASCII (espeak-ng, OpenCV i Tesseract maja waskie API sciezek)
  function JarvoKatalogProgramu([string]$Korzen) {
    $p = Join-Path $Korzen 'program'
    if ($p -notmatch '[^\x00-\x7F]') { return $p }
    if ($JarvoNaSucho) { return $p }
    New-Item -ItemType Directory -Force -Path $Korzen | Out-Null
    $krotki = (New-Object -ComObject Scripting.FileSystemObject).GetFolder($Korzen).ShortPath
    $p = Join-Path $krotki 'program'
    if ($p -match '[^\x00-\x7F]') {
      JarvoBlad "sciezka $Korzen ma znaki spoza ASCII, a system nie podal krotkiej nazwy. Ustaw JARVO_ROOT na katalog z samymi literami ASCII (np. C:\Jarvo) i uruchom polecenie ponownie." `
        "the path $Korzen has characters outside ASCII and Windows gave no short name. Set JARVO_ROOT to a folder with plain letters only (e.g. C:\Jarvo) and run the command again."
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
        ("the sha256 of $Url doesn't match (got $($suma.Substring(0, 12))..., expected " +
         "$($Sha256.Substring(0, 12))...). The file was removed and nothing was run.")
    }
    Move-Item -LiteralPath $czesc -Destination $Cel -Force
  }

  # curl.exe (Windows 10 1803+) z paskiem postepu (na zywym ekranie bez niego); bez niego Invoke-WebRequest
  function JarvoSciagnij([string]$Url, [string]$Cel) {
    $curl = Join-Path $env:SystemRoot 'System32\curl.exe'
    if (Test-Path -LiteralPath $curl) {
      $postep = $(if ($JarvoEkran.wlaczony) { '-sS' } else { '--progress-bar' })
      JarvoProgram $curl @('-fL', '--retry', '3', '--retry-delay', '2', $postep, '-o', $Cel, $Url) "nie udalo sie pobrac $Url (siec?). Uruchom polecenie ponownie" "could not download $Url (network?). Run the command again"
    } else {
      Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $Cel
    }
  }

  function JarvoKatalogNarzedzia([string]$Program, $Wpis) {
    return Join-Path $Program ("narzedzia\{0}\{1}" -f $Wpis.nazwa, $Wpis.katalog)
  }

  # Narzedzie do <program>\narzedzia\<nazwa>\<wersja>: rozpakowanie do <wersja>.new, znacznik z suma, zmiana nazwy
  function JarvoNarzedzie($Wpis, [string]$Cel, [string]$Pobrane) {
    $znacznik = Join-Path $Cel '.jarvo-suma'
    if ((Test-Path -LiteralPath $znacznik) -and ((Get-Content -LiteralPath $znacznik -Raw).Trim() -eq $Wpis.sha256)) {
      JarvoKrok "$($Wpis.nazwa) $($Wpis.katalog): juz jest"
      return
    }
    $plik = $Wpis.url.Substring($Wpis.url.LastIndexOf('/') + 1)
    $archiwum = Join-Path $Pobrane ('{0}-{1}' -f $Wpis.sha256.Substring(0, 16), $plik)
    if ($JarvoNaSucho) {
      JarvoPlan "pobierz $($Wpis.url)"
      JarvoPlan "  sha256 $($Wpis.sha256) -> $archiwum"
      JarvoPlan "  rozpakuj ($($Wpis.format), poziom $($Wpis.poziom)) -> $Cel"
      return
    }
    JarvoKrok "pobieram $($Wpis.nazwa) $($Wpis.katalog) ($([math]::Round($Wpis.rozmiar / 1MB)) MB)"
    JarvoPobierz $Wpis.url $archiwum $Wpis.sha256
    $nowy = "$Cel.new"
    if (Test-Path -LiteralPath $nowy) { Remove-Item -LiteralPath $nowy -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $nowy | Out-Null
    if ($Wpis.format -eq 'zip') {
      # ZIP wprost z .NET: Expand-Archive to funkcja modulu z PSModulePath, a Windows PowerShell 5.1 uruchomiony
      # przez inny program (cmd, Python, edytor) z sesji PowerShella 7 dziedziczy jej sciezke modulow, dostaje
      # modul Archive siodemki i konczy sie bledem "Cannot find an overload for ExtractToDirectory"
      [void][System.Reflection.Assembly]::LoadWithPartialName('System.IO.Compression.FileSystem')
      [System.IO.Compression.ZipFile]::ExtractToDirectory($archiwum, $nowy)
    } else {
      $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
      JarvoProgram $tar @('-xzf', $archiwum, '-C', $nowy, "--strip-components=$($Wpis.poziom)") "nie udalo sie rozpakowac $archiwum" "could not unpack $archiwum"
    }
    [IO.File]::WriteAllText((Join-Path $nowy '.jarvo-suma'), "$($Wpis.sha256)`n")
    if (Test-Path -LiteralPath $Cel) { Remove-Item -LiteralPath $Cel -Recurse -Force }
    Move-Item -LiteralPath $nowy -Destination $Cel
    JarvoKrok "$($Wpis.nazwa) $($Wpis.katalog): $Cel"
  }

  function JarvoNaglowki {
    $h = @{ 'User-Agent' = 'jarvo-instalator' }
    if ($env:JARVO_TOKEN) { $h['Authorization'] = 'Bearer ' + $env:JARVO_TOKEN }
    return $h
  }

  # ref -> pelny SHA (Accept: application/vnd.github.sha zwraca sam SHA, bez JSON)
  function JarvoWersja([string]$Ref) {
    if ($Ref -match '^[0-9a-fA-F]{40}$') { return $Ref.ToLowerInvariant() }
    $adres = "https://api.github.com/repos/$JarvoRepo/commits/$Ref"
    if ($JarvoNaSucho) {
      JarvoPlan ("GET $adres" + $(if ($env:JARVO_TOKEN) { ' (Authorization: Bearer <ukryty>)' } else { '' }))
      return $null
    }
    $h = JarvoNaglowki
    $h['Accept'] = 'application/vnd.github.sha'
    try {
      $odp = Invoke-WebRequest -UseBasicParsing -Uri $adres -Headers $h
    } catch {
      JarvoBlad "nie znalazlem wersji '$Ref' w $JarvoRepo ($($_.Exception.Message)). Prywatna kopia repo: ustaw JARVO_TOKEN." `
        "version '$Ref' not found in $JarvoRepo ($($_.Exception.Message)). Private copy of the repo: set JARVO_TOKEN."
    }
    $tresc = $odp.Content
    if ($tresc -is [byte[]]) { $tresc = [Text.Encoding]::ASCII.GetString($tresc) }
    $sha = ([string]$tresc).Trim().ToLowerInvariant()
    if ($sha -notmatch '^[0-9a-f]{40}$') { JarvoBlad "API GitHuba nie podalo SHA dla '$Ref'." "the GitHub API returned no SHA for '$Ref'." }
    return $sha
  }

  # Archiwum kodu z commitu $Sha. Prywatna kopia: API przekierowuje na jednorazowy adres codeload, a .NET nie
  # przenosi naglowka Authorization na inny adres po przekierowaniu, wiec klucz trafia tylko do api.github.com.
  function JarvoAdresKodu([string]$Sha) {
    if ($env:JARVO_TOKEN) { return "https://api.github.com/repos/$JarvoRepo/tarball/$Sha" }
    return "https://codeload.github.com/$JarvoRepo/tar.gz/$Sha"
  }

  # Archiwum tar.gz kodu do $Cel bez katalogu z archiwum (poziom 1), Pythonem z kroku 2: tarfile czyta nazwy plikow
  # jako UTF-8 i pilnuje sciezek (filtr "data", jak rust/jarvo-logika-instalacji/src/pobieracz.rs przy `jarvo update`). tar.exe z Windows czyta
  # nazwy z naglowka tar w stronie kodowej systemu: notatki wiedza\bledy\*.md z polskimi literami w nazwie trafialy
  # na dysk ze znieksztalcona nazwa, a swiezy skarbiec mial martwe linki (lint w `jarvo doctor`).
  # Kod Pythona bez cudzyslowow: Windows PowerShell 5.1 nie zabezpiecza ich w argumentach programow.
  function JarvoRozpakujKod([string]$Python, [string]$Archiwum, [string]$Cel) {
    $kod = 'import sys, tarfile; t = tarfile.open(sys.argv[1]); m = [x for x in t.getmembers() if ''/'' in x.name]; [setattr(x, ''name'', x.name.split(''/'', 1)[1]) for x in m]; t.extractall(sys.argv[2], members=m, filter=''data''); t.close()'
    JarvoProgram $Python @('-I', '-X', 'utf8', '-c', $kod, $Archiwum, $Cel) 'nie udalo sie rozpakowac kodu Jarva' 'could not unpack the code of Jarvo'
  }

  # Kod Jarva z commitu $Sha do $Cel (bez .git); .jarvo-wersja = pelny SHA dla instalatora i `jarvo --wersja`,
  # .jarvo-ref = ref z JARVO_REF (albo stabilna): `jarvo update` sprawdza potem ten sam ref (rust/jarvo-logika-instalacji/src/aktualizacja.rs)
  function JarvoKod([string]$Sha, [string]$Cel, [string]$Pobrane, [string]$Python, [string]$Ref) {
    $archiwum = Join-Path $Pobrane "jarvo-$Sha.tar.gz"
    $adres = JarvoAdresKodu $Sha
    if ($JarvoNaSucho) {
      JarvoPlan ("pobierz $adres" + $(if ($env:JARVO_TOKEN) { ' (Authorization: Bearer <ukryty>)' } else { '' }))
      JarvoPlan "  rozpakuj (tar.gz, poziom 1) -> $Cel"
      return
    }
    if (Test-Path -LiteralPath (Join-Path $Cel 'jarvo\start.py')) {
      JarvoKrok "kod Jarva $($Sha.Substring(0, 12)): juz jest"
      return
    }
    JarvoKrok "pobieram kod Jarva $($Sha.Substring(0, 12))"
    New-Item -ItemType Directory -Force -Path $Pobrane | Out-Null
    Remove-Item -LiteralPath $archiwum -Force -ErrorAction SilentlyContinue
    if ($env:JARVO_TOKEN) {
      Invoke-WebRequest -UseBasicParsing -Uri $adres -Headers (JarvoNaglowki) -OutFile $archiwum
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
    if ($JarvoEkran.wlaczony) {
      # instalator rysuje dalej w tym oknie, wiec bez przechwycenia; blad, rade i log pokazuje sam
      $env:JARVO_EKRAN = "$($JarvoEkran.start) $($JarvoEkran.jezyk) 24 utf8 1 $($JarvoEkran.kolumny)"
      $JarvoEkran.wlaczony = $false
      $JarvoEkran.oddany = $true
    }
    try {
      JarvoProgram $Python $Argumenty 'instalator Jarva zakonczyl sie bledem (opis wyzej)' 'the installer of Jarvo failed (details above)'
    } finally {
      if ($JarvoEkran.oddany) { Remove-Item -LiteralPath 'Env:JARVO_EKRAN' -ErrorAction SilentlyContinue }
      if ($klucz) { $env:JARVO_TOKEN = $klucz }
    }
  }

  # Modul natywny jarvo_rdzen nowego kodu (rust/README.md): wydanie GitHuba rdzen-<skrot12> z suma, zanim cokolwiek
  # zaimportuje pakiet jarvo. Jeszcze z kluczem prywatnej kopii w otoczeniu (tylko do naglowka API GitHuba).
  # Kod sprzed modulu (stary JARVO_REF) nie ma scripts\rdzen.py: nic do zrobienia.
  function JarvoRdzen([string]$Python, [string]$App) {
    $skrypt = Join-Path $App 'scripts\rdzen.py'
    if ($JarvoNaSucho) {
      JarvoPlan "$Python -I -X utf8 $skrypt zapewnij"
      return
    }
    if (-not (Test-Path -LiteralPath $skrypt)) { return }
    JarvoKrok 'modul natywny Jarva (jarvo_rdzen)'
    JarvoProgram $Python @('-I', '-X', 'utf8', $skrypt, 'zapewnij') 'nie ma modulu natywnego Jarva (opis wyzej); uruchom polecenie ponownie za kilka minut' `
      'the native module of Jarvo is not available yet; run the command again in a few minutes'
    if (-not $JarvoEkran.wlaczony) { return }
    if (-not (Test-Path -LiteralPath (Join-Path $App 'rust\jarvo-logika-instalacji\src\ekran.rs'))) {
      $JarvoEkran.wlaczony = $false               # starsza wersja (JARVO_REF) nie zna zywego ekranu
      return
    }
    JarvoCzesc 4 18 2                             # start.py pobiera programy przy pierwszym wywolaniu: teraz, z postepem
    JarvoProgram $Python @('-I', '-X', 'utf8', (Join-Path $App 'jarvo\start.py'), '--wersja') 'nie udalo sie pobrac programow Jarva' `
      'could not download the programs of Jarvo'
  }

  function JarvoInstaluj {
    $platforma = JarvoPlatforma (JarvoArchitektura)
    $korzen = JarvoKorzen
    $program = JarvoKatalogProgramu $korzen
    JarvoEkranStart $korzen $program
    JarvoKrok 'Jarvo natywnie: instalacja bez WSL i bez Dockera'
    $pobrane = Join-Path $korzen 'cache\pobrane'
    JarvoKrok "platforma $platforma, katalog $korzen"
    $python = $null
    foreach ($wpis in @($JarvoPliki | Where-Object { $_.platforma -eq $platforma })) {
      $cel = JarvoKatalogNarzedzia $program $wpis
      if ($wpis.nazwa -eq 'uv') { JarvoCzesc 1 0 5 } else { JarvoCzesc 2 5 7 }
      JarvoNarzedzie $wpis $cel $pobrane
      if ($wpis.nazwa -eq 'python313') { $python = Join-Path $cel 'python.exe' }
    }
    $ref = $env:JARVO_REF
    if (-not $ref) { $ref = 'stabilna' }
    JarvoCzesc 3 12 4
    $sha = JarvoWersja $ref
    if (-not $sha) { $sha = 'SHA-z-' + ($ref -replace '[^\w.-]', '_') }     # tylko na sucho: SHA zna dopiero API
    $app = Join-Path $program ('app\' + $sha.Substring(0, [math]::Min(12, $sha.Length)))
    JarvoKod $sha $app $pobrane $python $ref
    JarvoCzesc 4 16 2
    JarvoRdzen $python $app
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
      if (-not $JarvoEkran.oddany) {
        JarvoKrok "Gotowe. Polecenie: $bin\jarvo.cmd (PATH bez zmian: JARVO_BEZ_PATH=1), np. $bin\jarvo.cmd panel."
      }
      return
    }
    if (-not (@($env:Path -split ';') -contains $bin)) { $env:Path = "$env:Path;$bin" }   # to okno tez
    if ($JarvoEkran.oddany) { return }              # koniec pokazal instalator
    JarvoKrok ('Gotowe. Polecenie jarvo dziala w tym oknie i w kazdym nowym (Windows Terminal: po zamknieciu ' +
               'wszystkich jego okien): jarvo (rozmowa w terminalu), jarvo panel, jarvo status, jarvo doctor.')
  }

  try {
    JarvoInstaluj
  } catch {
    if ($JarvoEkran.wlaczony) { JarvoEkranBlad $_.Exception.Message }
    elseif (-not ($JarvoEkran.oddany -and $LASTEXITCODE -eq 1)) { throw }
    # blad jest juz na ekranie po ludzku, bez czerwonego sladu; z pliku kod wyjscia 1, a `irm | iex` nie zamyka okna
    if ($PSCommandPath) { exit 1 }
  }
}

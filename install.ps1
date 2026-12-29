# Jarvo dla Windowsa: stary, krotszy adres instalacji. Instalacja jest natywna (bez WSL, Dockera i administratora):
# ten plik pobiera jarvo/bootstrap/install.ps1 z tego samego refu (JARVO_REF, domyslnie galaz stabilna) i uruchamia go.
#
#   irm https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/install.ps1 | iex   (albo jarvo.pl/install.ps1)
#
# Opis w docs/INSTALER.md. Zmienne jak w bootstrapie (JARVO_ROOT, JARVO_REF, JARVO_TOKEN, JARVO_YES, ...).
# Plik tylko ASCII i bez BOM (Windows PowerShell 5.1 czyta skrypt bez BOM w stronie kodowej ANSI).

& {
  $ErrorActionPreference = 'Stop'
  try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
  } catch {
    Write-Verbose "TLS 1.2: $_"
  }
  $ref = $env:JARVO_REF
  if (-not $ref) { $ref = 'stabilna' }
  $adres = "https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/$ref/jarvo/bootstrap/install.ps1"
  $naglowki = @{}
  if ($env:JARVO_TOKEN) { $naglowki['Authorization'] = "Bearer $($env:JARVO_TOKEN)" }   # prywatna kopia repo
  try {
    $skrypt = Invoke-RestMethod -Uri $adres -Headers $naglowki -UseBasicParsing -TimeoutSec 120
  } catch {
    $jezyk = ([string]$env:JARVO_JEZYK).Trim()
    if ($jezyk -eq 'pl' -or ($jezyk -ne 'en' -and [Globalization.CultureInfo]::CurrentUICulture.TwoLetterISOLanguageName -eq 'pl')) {
      throw "JARVO: nie pobralem instalatora z $adres ($($_.Exception.Message)). Sprawdz siec i uruchom polecenie ponownie."
    }
    throw "JARVO: couldn't download the installer from $adres ($($_.Exception.Message)). Check the network and run the command again."
  }
  Invoke-Expression $skrypt
}

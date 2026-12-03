<#
.SYNOPSIS
  Junta em src-tauri\bundle\ o que o instalador leva além do app: motor de validação compilado,
  scripts dos jogos aceitos, FFmpeg e o ShmupX Emulator. O jogador não precisa instalar Python,
  FFmpeg nem emulador.

.DESCRIPTION
  validator\  shmupx-validator.exe + dependências (shmupx-lab\validators\tools\build_validator.ps1)
  games\      só os scripts de src-tauri\scripts-aceitos.json, e só se aprovados no Lab
  ffmpeg\     ffmpeg.exe compilado da última versão oficial (scripts\build-ffmpeg.sh, pelo MSYS2) e a licença
  ytdlp\      yt-dlp.exe da última release oficial (SHA-256 conferido): baixa o vídeo da live do
              top 3 para o envio ao canal oficial (só Windows)
  engine\     ShmupX Emulator (ShmupX Engine): o pacote do último build do main que passou, da
              release pública windows-latest de ramonvalerio/shmupx-engine (SHA-256 conferido),
              ou o de -Emulador
  webview2\   instalador oficial do WebView2: o Client roda quando falta o WebView2 (src-tauri\src\inicio.rs)

  Depois: npm run bundle (o tauri build com tauri.bundle.conf.json). O Linux faz o mesmo em linux/build.sh.

.PARAMETER ReusarMotor
  Não recompila o motor se shmupx-lab\validators\dist\shmupx-validator já existe.
.PARAMETER Emulador
  Pasta de um pacote do ShmupX Engine já baixado (com shmupx-engine.exe), no lugar do build do Actions.
#>
param([switch]$ReusarMotor, [string]$Emulador)
$ErrorActionPreference = "Stop"
$client = Split-Path $PSScriptRoot -Parent
$validators = Resolve-Path (Join-Path $client "..\shmupx-lab\validators")
$saida = Join-Path $client "src-tauri\bundle"

$motor = Join-Path $validators "dist\shmupx-validator"
if (-not ($ReusarMotor -and (Test-Path "$motor\shmupx-validator.exe"))) {
    & (Join-Path $validators "tools\build_validator.ps1")
    if (-not $?) { throw "falha ao compilar o motor" }
}

if (Test-Path $saida) { Remove-Item -Recurse -Force $saida }
trap { if ($montando) { Remove-Item -Recurse -Force $saida -ErrorAction SilentlyContinue }; break }
$montando = $true
New-Item -ItemType Directory -Force "$saida\games", "$saida\ffmpeg" | Out-Null
Copy-Item -Recurse $motor "$saida\validator"

$aceitos = Get-Content -Raw (Join-Path $client "src-tauri\scripts-aceitos.json") | ConvertFrom-Json
foreach ($s in $aceitos) {
    $origem = Join-Path $validators "games\$($s.game)\$($s.version)"
    $manifesto = Get-Content -Raw "$origem\script.json" | ConvertFrom-Json
    if ($manifesto.status -ne "approved") { throw "$($s.game) $($s.version) não está aprovado no Lab" }
    $destino = "$saida\games\$($s.game)\$($s.version)"
    New-Item -ItemType Directory -Force (Split-Path $destino) | Out-Null
    Copy-Item -Recurse $origem $destino
    # Recortes brutos do make_digit_templates.py não fazem parte do script.
    Remove-Item -Recurse -Force "$destino\templates\raw_digits" -ErrorAction SilentlyContinue
}

$msys = if ($env:MSYS2_ROOT) { $env:MSYS2_ROOT } else { "C:\msys64" }
$bash = Join-Path $msys "usr\bin\bash.exe"
$cygpath = Join-Path $msys "usr\bin\cygpath.exe"
if (-not (Test-Path $bash)) { throw "MSYS2 não encontrado em $msys (defina MSYS2_ROOT): ele compila o FFmpeg" }
$cacheFfmpeg = if ($env:FFMPEG_CACHE) { $env:FFMPEG_CACHE } else { Join-Path $env:LOCALAPPDATA "shmupx\ffmpeg" }
$scriptFfmpeg = & $cygpath -u (Join-Path $PSScriptRoot "build-ffmpeg.sh")
$cacheFfmpegUnix = & $cygpath -u $cacheFfmpeg
$msystemAntes = $env:MSYSTEM
$env:MSYSTEM = "MINGW64"
$env:CHERE_INVOKING = "1"
try { $pastaFfmpeg = & $bash -lc "bash '$scriptFfmpeg' '$cacheFfmpegUnix'" | Select-Object -Last 1 }
finally { $env:MSYSTEM = $msystemAntes; Remove-Item Env:CHERE_INVOKING -ErrorAction SilentlyContinue }
if ($LASTEXITCODE -or -not $pastaFfmpeg) { throw "falha ao compilar o FFmpeg" }
$pastaFfmpeg = & $cygpath -w $pastaFfmpeg
Copy-Item (Join-Path $pastaFfmpeg "bin\ffmpeg.exe") "$saida\ffmpeg\ffmpeg.exe"
Copy-Item (Join-Path $pastaFfmpeg "LICENSE.txt") "$saida\ffmpeg\LICENSE.txt"
Get-Content (Join-Path $pastaFfmpeg "VERSION.txt")

# yt-dlp (Windows): baixa do YouTube o vídeo da live que entra no top 3, para o envio ao canal
# oficial (a live não grava nada no PC). O da última release oficial, com o SHA-256 conferido.
New-Item -ItemType Directory -Force "$saida\ytdlp" | Out-Null
gh release download -R yt-dlp/yt-dlp -p "yt-dlp.exe" -p "SHA2-256SUMS" -D "$saida\ytdlp" --clobber
if ($LASTEXITCODE) { throw "falha ao baixar o yt-dlp" }
$esperado = (Get-Content "$saida\ytdlp\SHA2-256SUMS" | Where-Object { $_ -match '\syt-dlp\.exe$' }) -replace '\s.*$', ''
$obtido = (Get-FileHash "$saida\ytdlp\yt-dlp.exe" -Algorithm SHA256).Hash
if (-not $esperado -or $obtido -ne $esperado.ToUpper()) { throw "SHA-256 do yt-dlp não confere" }
Remove-Item "$saida\ytdlp\SHA2-256SUMS"

# ShmupX Emulator: sem ele, nenhum jogo de emulador abre no Client instalado.
$urlEmulador = "https://github.com/ramonvalerio/shmupx-engine/releases/download/windows-latest/shmupx-engine-windows.zip"
if ($Emulador) {
    Copy-Item -Recurse $Emulador "$saida\engine"
} else {
    $zip = Join-Path $env:TEMP "shmupx-engine-windows.zip"
    $ProgressPreference = "SilentlyContinue"
    Invoke-WebRequest $urlEmulador -OutFile $zip -UseBasicParsing
    $texto = (Invoke-WebRequest "$urlEmulador.sha256" -UseBasicParsing).Content
    # O PowerShell 5.1 devolve bytes para arquivos binários (application/octet-stream).
    if ($texto -is [byte[]]) { $texto = [Text.Encoding]::ASCII.GetString($texto) }
    $esperado = ($texto.Trim() -split "\s+")[0]
    $hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
    if ($hash -ne $esperado.ToLower()) { throw "SHA-256 do ShmupX Engine não confere ($hash, esperado $esperado)" }
    Expand-Archive $zip -DestinationPath "$saida\engine" -Force
    Remove-Item $zip
}
foreach ($item in "shmupx-engine.exe", "plugins\shmupx\init.lua", "COPYING", "VERSION.txt") {
    if (-not (Test-Path "$saida\engine\$item")) { throw "o pacote do ShmupX Engine está incompleto: falta $item" }
}
Get-Content "$saida\engine\VERSION.txt" | Select-Object -First 1


# Instalador oficial do WebView2 (bootstrapper, ~2 MB): o Client o roda quando o Windows não tem o
# WebView2 (src-tauri\src\inicio.rs).
New-Item -ItemType Directory -Force "$saida\webview2" | Out-Null
$webview2 = "$saida\webview2\MicrosoftEdgeWebview2Setup.exe"
Invoke-WebRequest "https://go.microsoft.com/fwlink/p/?LinkId=2124703" -OutFile $webview2 -UseBasicParsing
$assinatura = Get-AuthenticodeSignature $webview2
if ($assinatura.Status -ne "Valid" -or $assinatura.SignerCertificate.Subject -notmatch "O=Microsoft Corporation") {
    throw "instalador do WebView2 sem assinatura válida da Microsoft ($($assinatura.Status))"
}

# Prova: o motor empacotado enxerga cada script aceito, completo.
$lista = & "$saida\validator\shmupx-validator.exe" --list-games --games-dir "$saida\games" | ConvertFrom-Json
foreach ($s in $aceitos) {
    $item = $lista | Where-Object { $_.id -eq $s.game -and $_.version -eq $s.version }
    if (-not $item) { throw "o motor empacotado não encontrou $($s.game) $($s.version)" }
    if ($item.missing.Count) { throw "$($s.game) $($s.version) incompleto: $($item.missing -join ', ')" }
}
& "$saida\ffmpeg\ffmpeg.exe" -hide_banner -version | Select-Object -First 1
$mb = [int]((Get-ChildItem -Recurse $saida | Measure-Object Length -Sum).Sum / 1MB)
Write-Host "OK: $saida ($mb MB; $($aceitos.Count) script(s))"

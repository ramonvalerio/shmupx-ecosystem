# Instalador assinado do Windows + ShmupX Portable de uma versão do ShmupX Client, a partir da main do
# shmupx-ecosystem. Mesmo ambiente do "Gerar instalador" do Lab: shmupx/client e a chave do updater
# (shmupx/updater) do OpenBao.
# Uso: pwsh -NoProfile -File build-windows.ps1 -Versao 0.1.36 [-Client <worktree>\shmupx-client]
param([Parameter(Mandatory)][string]$Versao, [string]$Client)
$ErrorActionPreference = "Stop"
# -Client: build de um worktree (branch da versão) em vez da cópia principal, que pode ter mudanças de outros agentes
$client = if ($Client) { Resolve-Path $Client } else { Resolve-Path (Join-Path $PSScriptRoot "..\..\..\shmupx-client") }
if (-not (Test-Path (Join-Path $client "node_modules"))) {
    # worktree sem node_modules: usa o da cópia principal (mesmo package-lock)
    New-Item -ItemType Junction -Path (Join-Path $client "node_modules") -Target (Resolve-Path (Join-Path $PSScriptRoot "..\..\..\shmupx-client
ode_modules")) | Out-Null
}
$conf = Get-Content (Join-Path $client "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json
if ($conf.version -ne $Versao) { throw "tauri.conf.json está em $($conf.version), não ${Versao}: suba a versão antes" }
if (-not $env:BAO_ADDR) { $env:BAO_ADDR = "http://127.0.0.1:8200" }
foreach ($caminho in "client", "updater") {
    $dados = (bao kv get -format=json -mount=shmupx $caminho | ConvertFrom-Json).data.data
    if (-not $dados) { throw "nada em shmupx/$caminho no OpenBao" }
    foreach ($p in $dados.PSObject.Properties) { Set-Item -Path "env:$($p.Name)" -Value "$($p.Value)" }
}
if (-not $env:TAURI_SIGNING_PRIVATE_KEY) { throw "sem TAURI_SIGNING_PRIVATE_KEY" }
$env:VITE_SHMUPX_ENV = "prd"
if (-not $env:SHMUPX_BACKEND_URL) { $env:SHMUPX_BACKEND_URL = "https://shmupx-backend-230979440400.us-central1.run.app" }
# Fora de target\release: o Client aberto pelo npm run prod trava aquela pasta.
$env:CARGO_TARGET_DIR = "D:\tmp-build\target-client"
# Temporários do makensis no D: (o C: fica quase cheio e o instalador não cabe).
New-Item -ItemType Directory -Force "D:\tmp-build\tmp" | Out-Null
$env:TEMP = "D:\tmp-build\tmp"; $env:TMP = "D:\tmp-build\tmp"
# O Windows PowerShell aberto de dentro do PowerShell 7 perde os módulos dele (Get-FileHash).
$env:PSModulePath = "$env:SystemRoot\system32\WindowsPowerShell\v1.0\Modules;$env:ProgramFiles\WindowsPowerShell\Modules"
Set-Location $client
npm run bundle *> "D:\tmp-build\bundle-$Versao.log"
if ($LASTEXITCODE) { Get-Content "D:\tmp-build\bundle-$Versao.log" -Tail 30; throw "falha no npm run bundle (log: D:\tmp-build\bundle-$Versao.log)" }
Get-ChildItem "D:\tmp-build\target-client\release\bundle\nsis\ShmupX_$Versao*", "D:\tmp-build\target-client\release\bundle\portable\ShmupX-Portable-$Versao*" | Select-Object FullName, Length
Write-Host "BUILD $Versao OK"

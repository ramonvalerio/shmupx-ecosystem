# Libera no firewall do Windows os motores de desenvolvimento (uma vez por PC; pede administrador).
#
# O instalador já cria a regra "ShmupX Emulator" para engine\shmupx-engine.exe da instalação
# (windows/hooks.nsh). Os motores fora dela (dev, npm run prod, testes) não têm regra: na primeira
# dupla o Windows mostra o alerta "permitir acesso", e Cancelar cria uma regra de BLOQUEIO, que vence
# a permissão e derruba a dupla. Este script apaga as regras que existam para cada um desses
# executáveis e cria a de permissão, como o instalador faz.
#
#   pwsh shmupx-client/scripts/firewall-dev.ps1
$ErrorActionPreference = "Stop"

$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) {
    Start-Process pwsh -Verb RunAs -ArgumentList @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "`"$PSCommandPath`"") -Wait
    exit
}

$eco = Resolve-Path (Join-Path $PSScriptRoot "..\..")
$repos = Split-Path $eco -Parent
$motores = @(
    "$repos\shmupx-engine\dist\teste\shmupx-engine.exe",                 # npm run dev / dev:prod
    "$eco\shmupx-client\src-tauri\bundle\engine\shmupx-engine.exe",      # bundle do npm run prod
    "$eco\target\release\engine\shmupx-engine.exe",                      # npm run prod
    "$eco\target\debug\engine\shmupx-engine.exe"
)

foreach ($exe in $motores) {
    netsh advfirewall firewall delete rule name=all program="$exe" | Out-Null
    netsh advfirewall firewall add rule name="ShmupX Emulator (dev)" description="Dupla online do ShmupX (motor de desenvolvimento)" `
        dir=in action=allow program="$exe" enable=yes profile=any | Out-Null
    Write-Host "liberado: $exe"
}

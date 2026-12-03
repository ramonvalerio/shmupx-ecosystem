#!/bin/bash
# Certificação de jogos para o treino em dupla online (shmupx-engine/docs/NETPLAY.md), vários de uma vez.
#
#   dupla.sh triagem    <rom> [<rom>...]   SyncTest rápido sem limitar a velocidade (SEG=120 s emulados)
#   dupla.sh certificar <rom> [<rom>...]   a certificação oficial (tools/netplay/certificar.ps1) em paralelo
#
# MOTOR: pasta com o shmupx-engine.exe (padrão: shmupx-engine/dist/teste). ROMS: pasta dos ROMs.
# ARGS: parâmetros a mais para o certificar.ps1 (ex.: "-SegundosSyncTest 30 -MinutosDupla 10" para medir
# só a fluidez de um jogo que já passou no SyncTest). Fluidez se mede com POUCOS motores ao mesmo tempo
# (no máximo 2 jogos = 4 motores neste PC de 12 threads) e com um jogo já certificado junto, como base.
# PORTA: primeira porta UDP (padrão 47201, +10 por jogo); outra faixa para rodar dois lotes ao mesmo tempo.
# Trabalho e logs em shmupx-engine/dist/cert (o C: deste PC vive cheio; o certificar.ps1 usa o %TMP%).
set -u
ENGINE=/d/repos/ShmupX_Services/shmupx-engine
MOTOR=${MOTOR:-$ENGINE/dist/teste}
ROMS=${ROMS:-'D:\ShmupXClient\roms'}
CERT=$ENGINE/dist/cert
modo=${1:?triagem ou certificar}; shift
[ $# -gt 0 ] || { echo "informe ao menos um ROM"; exit 2; }
mkdir -p "$CERT"
win() { cygpath -w "$1"; }

case $modo in
triagem)
  SEG=${SEG:-120}
  for j in "$@"; do
    p=$CERT/st-$j; rm -rf "$p"; mkdir -p "$p"
    (cd "$MOTOR" && ./shmupx-engine.exe "$j" -rompath "$ROMS" -skip_gameinfo -window -video none -sound none -nothrottle \
      -cfg_directory "$(win "$p/cfg")" -nvram_directory "$(win "$p/nvram")" -snapshot_directory "$(win "$p/snap")" \
      -shmupx_synctest 7 -str "$SEG" > "$p/saida.log" 2> "$p/erros.log") &
  done
  wait
  for j in "$@"; do
    r=$(grep '"event":"synctest"' "$CERT/st-$j/saida.log" | tail -1)
    echo "$j: ${r#SHMUPX_NETPLAY }"
    [ -n "$r" ] || tail -3 "$CERT/st-$j/erros.log"
  done
  ;;
certificar)
  export TMP=$(win "$CERT/tmp") TEMP=$(win "$CERT/tmp")
  mkdir -p "$CERT/tmp"
  porta=${PORTA:-47201}
  for j in "$@"; do
    pwsh -NoProfile -File "${SCRIPT:-$ENGINE/tools/netplay/certificar.ps1}" -Jogo "$j" -Roms "$ROMS" -Motor "$(win "$MOTOR")" \
      -Porta $porta ${ARGS:-} > "$CERT/cert-$j.txt" 2>&1 &
    porta=$((porta + 10))
  done
  wait
  for j in "$@"; do echo "=== $j"; grep -E "^(ok:|FALHOU|CERTIFICADO|host:|guest:)" "$CERT/cert-$j.txt" | cut -c1-400; done
  ;;
*) echo "modo desconhecido: $modo"; exit 2 ;;
esac

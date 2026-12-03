#!/usr/bin/env bash
# Compila os testes da lib do ShmupX Client, embute o manifesto Common Controls 6 no exe de teste
# (sem ele o exe fecha com 0xc0000139) e roda o exe com os argumentos dados.
# Uso: rodar.sh [argumentos do exe de teste]   ex.: rodar.sh groovy   |   rodar.sh --ignored nome --nocapture
set -uo pipefail
AQUI="$(cd "$(dirname "$0")" && pwd)"
RAIZ="$(cd "$AQUI/../../.." && pwd)"
TMP="${TMPDIR:-${TEMP:-/tmp}}"
cd "$RAIZ/shmupx-client/src-tauri" || exit 1

compilar() {
  cargo test --lib --no-run --message-format=json 2>/dev/null \
    | grep '"test":true' | grep -o '"executable":"[^"]*"' | tail -1 \
    | sed 's/"executable":"//;s/"$//;s#\\\\#/#g'
}

EXE="$(compilar)"
# Queda passageira do rustc (STATUS_STACK_BUFFER_OVERRUN): uma segunda tentativa.
[ -n "$EXE" ] || EXE="$(compilar)"
if [ -z "$EXE" ]; then
  cargo test --lib --no-run 2>&1 | grep -E "^error" -A14 | head -60
  exit 1
fi

MT="$(ls -d "/c/Program Files (x86)/Windows Kits/10/bin/"*/x64/mt.exe 2>/dev/null | tail -1)"
[ -n "$MT" ] || { echo "mt.exe (Windows Kits 10) não encontrado"; exit 1; }
# O mt.exe é do Windows: o manifesto vai com caminho do Windows (D:/...), não do Git Bash (/d/...).
MANIFESTO="$(cygpath -m "$AQUI/cc6.manifest" 2>/dev/null || echo "$AQUI/cc6.manifest")"
MSYS_NO_PATHCONV=1 "$MT" -nologo -manifest "$MANIFESTO" "-outputresource:$EXE;#1" >/dev/null || exit 1
echo "$EXE" > "$TMP/shmupx-teste-exe.txt"
"$EXE" "$@"

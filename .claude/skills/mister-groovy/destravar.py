"""Destrava o core Groovy do MiSTer depois de quem enviava a imagem morrer sem CMD_CLOSE (o MiSTer fica
preso no Groovy e ignora o load_core do menu): abre a conexão (CMD_INIT) e fecha do jeito certo (CMD_CLOSE).
Uso: python destravar.py <ip do MiSTer>"""
import socket, sys, time

host = sys.argv[1]
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
s.settimeout(1.0)
s.connect((host, 32100))
s.send(bytes([2, 0, 0, 0]))
try:
    resposta = s.recv(64)
    print(f"o Groovy respondeu ao INIT ({len(resposta)} bytes)")
except OSError as e:
    print(f"sem resposta ao INIT ({e}): o Groovy pode não estar aberto")
time.sleep(0.2)
s.send(bytes([1]))
print("CLOSE enviado; agora volte ao menu (teste groovy_abre_e_volta_ao_menu do shmupx-mister-link)")

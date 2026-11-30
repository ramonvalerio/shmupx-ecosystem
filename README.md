# ShmupX Ecosystem

Monorepositório do ShmupX. Cada aplicação mantém suas dependências e comandos de execução; decisões compartilhadas ficam em `docs/`.

| Diretório | Responsabilidade |
| --- | --- |
| `shmupx-client/` | Aplicativo do jogador: interface React, sessão, captura e integração nativa Tauri/Rust. |
| `shmupx_offline/` | Protótipo antigo da validação local de vídeos (Earthion). O Client usa `shmupx-lab/validators`. |
| `shmupx-mister/` | Agente para MiSTer FPGA (jogo no hardware, em CRT): lê o placar da RAM do core. Protótipo. |
| `shmupx-lab/` | Ferramentas administrativas de mapeamento e preparação de recursos de análise; em `validators/`, os scripts de validação por jogo que o Client roda. |
| `shmupx-backend/` | API Rust, persistência, regras de submissão e ranking. |
| `shmupx-mobile/` | ShmupX Lite, app Android (Tauri): salas, chat, ranking e lives. |
| `shmupx-mister-link/` | Biblioteca Rust de acesso ao MiSTer pela rede (FTP e SSH), usada pelo Client e pelo Lite. |
| `shmupx-infra/` | Infraestrutura e configuração de ambientes. |
| `docs/adr/` | Decisões de arquitetura e sua evolução. |
| `docs/specs/` | Contratos e regras entre componentes. |

## Validação offline por jogo

O cliente grava o vídeo; o validador do jogo extrai os dados da gameplay localmente. O backend continua responsável pela decisão de aceitar uma submissão no ranking. Extração de placar não é prova completa de integridade da partida.

Os validadores ficam em `shmupx-lab/validators` (motor genérico e um script por versão em `games/<jogo>/<versão>/`). O Client roda essa pasta em desenvolvimento e, instalado, o `shmupx-validator.exe` empacotado com os scripts aceitos, sem fallback de pontuação. Consulte [a decisão vigente](docs/adr/004-validadores-offline-por-jogo.md), [o contrato](docs/specs/003-validadores-offline.md), [a integração com o Client](docs/specs/004-integracao-offline-client.md) e [o guia do validador](shmupx-lab/validators/README.md).

```powershell
cd shmupx-lab\validators
.\.venv\Scripts\Activate.ps1
python analyze.py --list-games
python analyze.py "D:\videos\earthion.mp4" --game earthion --player "Jogador" --out resultado.json
python -m unittest discover -s tests -v
```

Instale primeiro as dependências em ambiente virtual conforme o README da pasta. O fluxo padrão não utiliza rede.

## Organização do desenvolvimento

- Regras específicas de jogo ficam no seu validador, fora dos componentes de interface.
- Utilitários compartilhados só devem conter comportamento realmente comum.
- Não colocar vídeos, ambientes virtuais, resultados ou credenciais no repositório. Use `shmupx_offline/output/` para resultados locais.
- Testes ficam junto ao projeto responsável. Não há um instalador ou comando de build único para todas as stacks.
- A migração visual do desktop está registrada em [LAYOUT-MIGRATION.md](shmupx-client/LAYOUT-MIGRATION.md).


## Banco da plataforma: Firebase

Firebase Authentication + Firestore Standard, cobrindo perfis, jogos, eventos, gameplays, análises, fichas e rankings. A configuração local e seus testes ficam em [shmupx-infra/firebase](shmupx-infra/firebase/README.md). O Client, o Lab, o Lite e o backend já usam o Firebase; o backend só mantém rotas legadas no PostgreSQL/Supabase quando `DATABASE_URL` existe. Os vídeos continuam locais.

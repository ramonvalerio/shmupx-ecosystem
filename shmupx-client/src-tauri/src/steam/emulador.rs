//! Biblioteca do emulador: os ROMs (`.zip`) da pasta `roms`, ao lado do Client. Os jogos abrem no
//! ShmupX Emulator (ShmupX Engine, que vem com o Client); "ter o jogo" = ter o ROM, e quem cruza ROM
//! com o catálogo é a interface. Só lê arquivos deste PC; nada é enviado.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Default, Serialize)]
pub struct BibliotecaEmulador {
    pub found: bool,
    /// Pasta dos ROMs (para mostrar ao jogador).
    pub root: Option<String>,
    /// Nomes curtos dos ROMs (`ket`, `sonicwi2`…), sem `.zip`, em minúsculas e sem repetição.
    pub roms: Vec<String>,
    /// O ShmupX Emulator está nesta instalação do Client, então dá para abrir os jogos.
    pub emulador: bool,
}

pub fn ler(pasta: &Path, emulador: bool) -> BibliotecaEmulador {
    let entradas = std::fs::read_dir(pasta);
    let found = entradas.is_ok();
    let mut roms: Vec<String> = entradas
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().to_lowercase().strip_suffix(".zip").filter(|r| !r.is_empty()).map(str::to_string))
        .collect();
    roms.sort();
    roms.dedup();
    BibliotecaEmulador { found, root: Some(pasta.to_string_lossy().into_owned()), roms, emulador }
}

/// Watches the ROMs folder. Called again when the player chooses another one: dropping the previous
/// watcher ends its thread.
pub fn vigiar_roms(app: AppHandle) {
    use notify::{EventKind, RecursiveMode, Watcher};
    static WATCHER: std::sync::Mutex<Option<notify::RecommendedWatcher>> = std::sync::Mutex::new(None);
    std::thread::spawn(move || {
        let (aviso, avisos) = std::sync::mpsc::channel::<bool>();
        let vigia = notify::recommended_watcher(move |evento: notify::Result<notify::Event>| {
            let Ok(evento) = evento else { return };
            if matches!(evento.kind, EventKind::Access(_)) {
                return;
            }
            for caminho in &evento.paths {
                let nome = caminho.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                if nome == super::roms_auto::NOME_DA_LISTA {
                    let _ = aviso.send(true);
                } else if nome.ends_with(".zip") {
                    let _ = aviso.send(false);
                }
            }
        });
        let mut vigia = match vigia {
            Ok(vigia) => vigia,
            Err(e) => return log::warn!("roms: não deu para vigiar a pasta: {e}"),
        };
        if let Err(e) = vigia.watch(&crate::pastas::roms(), RecursiveMode::NonRecursive) {
            return log::warn!("roms: não deu para vigiar a pasta: {e}");
        }
        *crate::util::travar(&WATCHER) = Some(vigia);
        while let Ok(mut lista) = avisos.recv() {
            while let Ok(outra) = avisos.recv_timeout(std::time::Duration::from_secs(1)) {
                lista |= outra;
            }
            let _ = app.emit("roms://pasta", lista);
        }
    });
}

/// ShmupX Engine (motor de emulação próprio, GroovyMAME): onde está o executável e onde ficam os
/// dados dele (configurações, NVRAM, fotos), fora da pasta do programa (que é só leitura).
#[derive(Debug, Clone)]
pub struct Motor {
    pub exe: PathBuf,
    pub dados: PathBuf,
    /// Partida valendo ranking: abre com `-shmupx_ranked` (velocidade original, sem save state,
    /// menus, cheats ou scripts). No modo treino fica tudo liberado.
    pub ranking: bool,
    /// Preferências de vídeo do jogador (Configurações › Emulador).
    pub video: VideoDoMotor,
    /// Botões do gabinete mapeados pelo jogador (Configurações › Controle).
    pub controles: Vec<super::controles::ControleMapeado>,
    /// Partida Caravan: tempo do Caravan em segundos. O plugin do motor mostra o contador na tela e
    /// fecha o jogo no fim (`SHMUPX_CARAVAN_SEGUNDOS`).
    pub caravan_segundos: Option<u32>,
    /// Caravan: cartão do jogador (avatar e nick) para a tela final (`SHMUPX_JOGADOR_CARTAO`).
    pub cartao_jogador: Option<PathBuf>,
    /// Ranked: arquivo onde o Client grava a posição no ranking, que o motor mostra na tela final
    /// (`SHMUPX_POSICAO_ARQUIVO`).
    pub posicao_arquivo: Option<PathBuf>,
    /// Idioma dos rótulos do cartão de resultado: `pt` ou `en` (`SHMUPX_IDIOMA`).
    pub idioma: Option<String>,
    /// Treino em dupla online (`-shmupx_netplay`): papel, porta e endereços do parceiro.
    pub dupla: Option<super::dupla::Dupla>,
    /// Jogo de console (`roms.json`, campo `system`): o sistema do MAME (`snes`, `genesis`…) que
    /// abre o cartucho (`<sistema> -cart <rom>.zip`). `None`: jogo de arcade, aberto pelo nome do ROM.
    pub sistema: Option<String>,
    /// Ranked transmitida para quem assiste (`-shmupx_cast_out`): a pasta onde o motor grava a
    /// partida (`transmissao`). Motor antigo, sem a opção: a partida abre sem transmissão.
    pub transmitir: Option<PathBuf>,
    /// Modo telespectador (`-shmupx_cast_in`): a pasta com a partida que chega de quem joga. Sempre
    /// num processo novo, em janela, sem os controles do jogador.
    pub assistir: Option<PathBuf>,
}

/// Como o ShmupX Engine mostra o jogo no PC (Configurações › Emulador). Valores ausentes ficam
/// com o padrão: em janela, com scanlines, na resolução nativa do monitor.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VideoDoMotor {
    pub windowed: bool,
    /// Tela cheia sem borda (borderless), em vez da exclusiva: vale com `windowed` desmarcado.
    pub borderless: bool,
    pub scanlines: bool,
    /// `native`: resolução do monitor do PC; `crt15`: monitor CRT de arcade de 15 kHz (240p) ligado no PC;
    /// `crt31`: monitor CRT de PC de 31 kHz (VGA) ligado no PC;
    /// `mister`: a imagem vai para a TV ligada no MiSTer (nogpu, core Groovy) e os controles vêm de lá.
    pub resolution: String,
    /// Monitor onde o jogo abre, pelo nome do Windows (`\\.\DISPLAY2`); vazio = o principal do
    /// Windows. Monitor que não está mais ligado: o motor abre no principal.
    pub monitor: String,
    /// `mister`: endereço do MiSTer na rede e o acesso SSH (nulos = `root` / `1`), para abrir o core
    /// Groovy antes da partida e voltar ao menu no fim.
    pub mister_host: String,
    pub mister_usuario: Option<String>,
    pub mister_senha: Option<String>,
    /// Play on MiSTer: na TV pelo MiSTer, o controle é o ligado no MiSTer; desmarcado, o do PC
    /// (com o mapeamento do Client).
    pub play_on_mister: bool,
    /// Na TV pelo MiSTer: monitor de pé (tate), o jogo vertical gira 90° e ocupa a tela toda.
    pub mister_vertical: bool,
    /// Na TV pelo MiSTer: imagem de cabeça para baixo (180°).
    pub mister_invert: bool,
}

impl Default for VideoDoMotor {
    fn default() -> Self {
        Self {
            windowed: true,
            borderless: false,
            scanlines: true,
            resolution: "native".into(),
            monitor: String::new(),
            mister_host: String::new(),
            mister_usuario: None,
            mister_senha: None,
            play_on_mister: false,
            mister_vertical: false,
            mister_invert: false,
        }
    }
}

impl VideoDoMotor {
    /// Imagem na TV do MiSTer (nogpu): o endereço do MiSTer, se é esse o modo e o endereço é válido.
    pub fn mister(&self) -> Option<&str> {
        let host = self.mister_host.trim();
        let valido = !host.is_empty() && host.len() <= 253 && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
        (self.resolution == "mister" && valido).then_some(host)
    }

    /// Controle ligado no MiSTer: na TV pelo MiSTer com Play on MiSTer marcado.
    pub fn controle_do_mister(&self) -> bool {
        self.mister().is_some() && self.play_on_mister
    }
}

/// Nome de monitor do Windows aceito no `-screen` (`\\.\DISPLAY1`…): vai como argumento do motor.
pub(super) fn monitor_valido(nome: &str) -> bool {
    nome.strip_prefix(r"\\.\DISPLAY").is_some_and(|n| !n.is_empty() && n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Monitor ligado ao PC, para Configurações › Emulador.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MonitorDoPc {
    /// Nome do Windows (`\\.\DISPLAY2`), o valor guardado na preferência.
    pub id: String,
    /// Número do monitor no Windows (`DISPLAY2` → 2), como em Configurações › Tela.
    pub numero: u32,
    pub largura: u32,
    pub altura: u32,
    pub principal: bool,
}

/// Monitores ligados ao PC, do principal para os outros (pela ordem do Windows).
pub fn monitores(app: &AppHandle) -> Vec<MonitorDoPc> {
    let principal = app.primary_monitor().ok().flatten().and_then(|m| m.name().cloned());
    let mut lista: Vec<MonitorDoPc> = app
        .available_monitors()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|m| {
            let id = m.name()?.clone();
            if !monitor_valido(&id) {
                return None;
            }
            let numero = id.trim_start_matches(r"\\.\DISPLAY").parse().ok()?;
            Some(MonitorDoPc { principal: principal.as_deref() == Some(id.as_str()), numero, largura: m.size().width, altura: m.size().height, id })
        })
        .collect();
    lista.sort_by_key(|m| (!m.principal, m.numero));
    lista
}

/// Prefixo das janelas que identificam o monitor (uma por vez).
const JANELA_IDENTIFICAR: &str = "identificar-monitor";
/// Quanto tempo o número fica na tela.
const TEMPO_IDENTIFICAR: std::time::Duration = std::time::Duration::from_secs(3);

/// Mostra o número do monitor (`\\.\DISPLAY2` → 2), grande e em vermelho, no meio daquele monitor
/// por 3 segundos, para o jogador saber qual é qual ao escolher onde os jogos abrem. Janela
/// transparente, sem borda, por cima de tudo, sem foco e sem pegar o mouse; uma nova escolha troca
/// a anterior. `vazio` = o principal do Windows.
pub fn identificar_monitor(app: &AppHandle, id: &str) -> Result<(), String> {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;
    use tauri::{PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

    let monitor = if id.is_empty() {
        app.primary_monitor().ok().flatten()
    } else {
        app.available_monitors().unwrap_or_default().into_iter().find(|m| m.name().map(String::as_str) == Some(id))
    }
    .ok_or("monitor não encontrado")?;
    let numero: u32 = monitor
        .name()
        .filter(|nome| monitor_valido(nome))
        .and_then(|nome| nome.trim_start_matches(r"\\.\DISPLAY").parse().ok())
        .ok_or("monitor sem número")?;

    for (rotulo, janela) in app.webview_windows() {
        if rotulo.starts_with(JANELA_IDENTIFICAR) {
            let _ = janela.destroy();
        }
    }
    static SEQUENCIA: AtomicU64 = AtomicU64::new(0);
    let rotulo = format!("{JANELA_IDENTIFICAR}-{}", SEQUENCIA.fetch_add(1, Ordering::Relaxed));

    // Quadrado no meio do monitor, com metade da menor dimensão dele.
    let (pos, tam) = (monitor.position(), monitor.size());
    let lado = tam.width.min(tam.height) / 2;
    let x = pos.x + (tam.width - lado) as i32 / 2;
    let y = pos.y + (tam.height - lado) as i32 / 2;

    // Aparece quando a página termina de carregar e some 3 s depois.
    let mostrada = Arc::new(AtomicBool::new(false));
    let janela = WebviewWindowBuilder::new(app, &rotulo, WebviewUrl::App(format!("identificar-monitor.html?n={numero}").into()))
        .title("ShmupX")
        .visible(false)
        .focused(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .on_page_load(move |janela, carga| {
            if carga.event() != tauri::webview::PageLoadEvent::Finished || mostrada.swap(true, Ordering::SeqCst) {
                return;
            }
            let _ = janela.show();
            std::thread::spawn(move || {
                std::thread::sleep(TEMPO_IDENTIFICAR);
                let _ = janela.destroy();
            });
        })
        .build()
        .map_err(|e| e.to_string())?;
    let _ = janela.set_ignore_cursor_events(true);
    let _ = janela.set_position(PhysicalPosition::new(x, y));
    let _ = janela.set_size(PhysicalSize::new(lado, lado));
    log::info!("monitor: identificando o {numero} em ({x}, {y}), {lado}px");
    Ok(())
}

/// Cadeia de efeitos (bgfx) das scanlines, publicada junto do motor em `bgfx/chains/`.
const CADEIA_SCANLINES: &str = "shmupx-scanlines";

/// Argumentos de vídeo do motor para as preferências do jogador. `janela` força o modo janela.
/// Scanlines só com a cadeia presente; numa TV de tubo, nunca (a TV já desenha as linhas).
/// Tela cheia, só sem borda: nunca a tela cheia exclusiva, que prende a tela. Pelo bgfx, uma janela
/// sem moldura do tamanho do monitor; com `-shmupx_borderless` (`motor_sem_borda`: o motor conhece a
/// opção), ela também não fica por cima de tudo nem minimiza ao perder o foco (tecla Windows,
/// Alt+Tab). Vale também em janela, para quando o jogador passa para a tela cheia no jogo (duplo
/// clique, Alt+Enter). No monitor do PC, sem trocar o modo de vídeo (`-noswitchres`: o Alt+Tab não
/// pisca a tela); na TV de tubo, a troca para 15 kHz continua (sem ela a TV não mostra a imagem).
/// Precisa dos shaders do bgfx no pacote (`bgfx_disponivel`); sem eles, fica o vídeo comum do motor.
/// O bgfx também é o que a captura da run gravada vê (a tela cheia exclusiva sai preta).
fn argumentos_de_video(video: &VideoDoMotor, janela: bool, scanlines_disponiveis: bool, bgfx_disponivel: bool, motor_sem_borda: bool) -> Vec<String> {
    // TV do MiSTer (nogpu): o motor manda cada quadro ao core Groovy, no modo de 15 kHz do jogo.
    // Nada aparece no monitor do PC. `-aspect 4:3`: a TV é 4:3; sem isso o Switchres usa a proporção
    // do monitor do PC (16:9) e estica a imagem (Darius Gaiden em 426x232 em vez dos 320x232
    // originais). Com Play on MiSTer, os controles vêm do MiSTer; sem, ficam os do PC.
    if let Some(host) = video.mister() {
        let mut args: Vec<String> = ["-video", "mister", "-mister_ip", host, "-aspect", "4:3"].map(String::from).to_vec();
        if video.play_on_mister {
            args.extend(["-joystickprovider".into(), "mister".into()]);
        } else {
            // Sem janela no PC, o motor nunca fica em foco: o controle do PC (DirectInput) só chega
            // ao jogo com a leitura em segundo plano.
            args.push("-background_input".into());
        }
        // Vertical: monitor de pé, o jogo vertical gira 90° e vai no modo nativo dele (o horizontal
        // não gira). Inverter tela: mais 180° (o giro para o outro lado; sem Vertical, espelha X e Y).
        match (video.mister_vertical, video.mister_invert) {
            (true, false) => args.push("-autoror".into()),
            (true, true) => args.push("-autorol".into()),
            (false, true) => args.extend(["-flipx".into(), "-flipy".into()]),
            (false, false) => {}
        }
        return args;
    }
    let mut args: Vec<String> = Vec::new();
    let tela_cheia = !(janela || video.windowed);
    args.push(if tela_cheia { "-nowindow" } else { "-window" }.into());
    let crt31 = video.resolution == "crt31";
    let crt = video.resolution == "crt15" || crt31;
    // O GroovyMAME vem configurado para TV de tubo (generic_15); num monitor comum isso trocaria o
    // monitor para 640x480. `lcd` mantém a resolução nativa do monitor. Monitor de tubo de PC
    // (31 kHz): `pc_31_120`, o modo do jogo em 31 kHz (240p em 120 Hz, cada quadro mostrado duas vezes).
    if crt31 {
        args.extend(["-monitor".into(), "pc_31_120".into()]);
    } else if !crt {
        args.extend(["-monitor".into(), "lcd".into()]);
    }
    if bgfx_disponivel {
        if !crt {
            args.push("-noswitchres".into());
        }
        if motor_sem_borda {
            args.push("-shmupx_borderless".into());
        }
        args.extend(["-video".into(), "bgfx".into()]);
        if video.scanlines && !crt && scanlines_disponiveis {
            args.extend(["-bgfx_screen_chains".into(), CADEIA_SCANLINES.into()]);
        }
    }
    // Monitor escolhido pelo jogador (em janela e em tela cheia).
    if monitor_valido(&video.monitor) {
        args.extend(["-screen".into(), video.monitor.clone()]);
    }
    args
}

const MOTOR_EXE: &str = "shmupx-engine.exe";

/// Opção do ShmupX Engine para a tela cheia sem borda (patch `0009` do motor).
const OPCAO_SEM_BORDA: &str = "shmupx_borderless";

const OPCAO_NETPLAY: &str = "shmupx_netplay";

/// O executável do motor conhece a opção (o nome dela está no binário)? Um motor antigo recusaria
/// a opção desconhecida e não abriria o jogo. Lido uma vez por executável (caminho, tamanho e data).
pub(crate) fn motor_conhece_opcao(exe: &Path, opcao: &str) -> bool {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    const OPCOES: [&str; 4] = [OPCAO_NETPLAY, OPCAO_SEM_BORDA, super::transmissao::OPCAO_ENVIO, super::transmissao::OPCAO_ASSISTIR];
    type Chave = (PathBuf, u64, Option<std::time::SystemTime>);
    static LIDOS: OnceLock<Mutex<HashMap<Chave, Vec<&'static str>>>> = OnceLock::new();
    let Ok(meta) = std::fs::metadata(exe) else { return false };
    let chave = (exe.to_path_buf(), meta.len(), meta.modified().ok());
    let lidos = LIDOS.get_or_init(Default::default);
    if let Some(conhecidas) = crate::util::travar(&lidos).get(&chave) {
        return conhecidas.contains(&opcao);
    }
    let conhecidas: Vec<&'static str> = std::fs::read(exe)
        .map(|bytes| OPCOES.into_iter().filter(|o| memchr::memmem::find(&bytes, o.as_bytes()).is_some()).collect())
        .unwrap_or_default();
    let conhece = conhecidas.contains(&opcao);
    crate::util::travar(&lidos).insert(chave, conhecidas);
    conhece
}

/// Estado inicial da partida ranked de um ROM no pacote do motor (`states/<rom>/shmupx_ranked.sta`):
/// o jogo na tela de start com 1 crédito, a ficha travada.
fn estado_ranked(pasta_do_motor: &Path, rom: &str) -> PathBuf {
    pasta_do_motor.join("states").join(rom).join("shmupx_ranked.sta")
}

/// Acha o ShmupX Engine: junto do app (`engine/` nos recursos do instalador), na pasta de
/// `SHMUPX_ENGINE_DIR` ou, em desenvolvimento, no pacote de teste do repositório `shmupx-engine`
/// (`shmupx-engine/dist/teste`, ao lado do `shmupx-ecosystem`). Sem ele, os jogos de emulador não abrem.
pub fn motor(app: &AppHandle) -> Option<Motor> {
    let mut pastas: Vec<PathBuf> = Vec::new();
    if let Some(recursos) = crate::pastas::recursos(app) {
        pastas.push(recursos.join("engine"));
    }
    if let Some(pasta) = std::env::var_os("SHMUPX_ENGINE_DIR") {
        pastas.push(PathBuf::from(pasta));
    }
    if cfg!(debug_assertions) {
        pastas.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("..").join("shmupx-engine").join("dist").join("teste"));
    }
    let exe = pastas.into_iter().map(|p| p.join(MOTOR_EXE)).find(|e| e.is_file())?;
    let dados = crate::pastas::dados().join("engine");
    Some(Motor { exe, dados, ranking: false, video: VideoDoMotor::default(), controles: vec![], caravan_segundos: None, cartao_jogador: None, posicao_arquivo: None, idioma: None, dupla: None, sistema: None, transmitir: None, assistir: None })
}

/// Nome curto de ROM (`sonicwi2`, `md_xxx`): vai como argumento do emulador, então só
/// letras minúsculas, dígitos e `_`.
fn rom_valido(rom: &str) -> bool {
    !rom.is_empty() && rom.len() <= 32 && rom.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Comando que roda o ShmupX Engine (executável do Windows): direto no Windows; no Linux, pelo
/// Wine, sem o log do Wine na saída (a telemetria sai por ela) e sem as janelas de instalar o Mono
/// e o Gecko na primeira vez (o motor não usa .NET nem navegador).
/// No Windows o motor é um programa de console: sem `CREATE_NO_WINDOW` ele abriria um terminal
/// preto ao lado do jogo.
pub(crate) fn comando_exe(exe: &Path) -> std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut comando = std::process::Command::new(exe);
        comando.creation_flags(crate::util::SEM_JANELA);
        comando
    }
    #[cfg(not(windows))]
    {
        let mut comando = std::process::Command::new("wine");
        crate::util::ambiente_do_sistema(&mut comando);
        comando.arg(exe).env("WINEDEBUG", "-all").env("WINEDLLOVERRIDES", "mscoree,mshtml=");
        comando
    }
}

/// Erro ao abrir o motor, para o jogador: no Linux, sem o Wine, diz o que instalar.
pub(crate) fn erro_ao_abrir(e: std::io::Error) -> String {
    if !cfg!(windows) && e.kind() == std::io::ErrorKind::NotFound {
        return "no Linux, o ShmupX Emulator roda pelo Wine, que não está instalado: instale o Wine (ex.: sudo apt install wine) e tente de novo".into();
    }
    format!("não foi possível abrir o ShmupX Emulator: {e}")
}

/// O ShmupX Emulator não veio nesta instalação (para o jogador).
pub const SEM_EMULADOR: &str = "o ShmupX Emulator não foi encontrado nesta instalação: reinstale o ShmupX Client";

/// Jogo aberto no ShmupX Emulator.
#[derive(Debug, Clone, PartialEq)]
pub struct JogoAberto {
    /// Id da partida: o PID do motor ou, num jogo trocado no mesmo processo, um id dele
    /// (`sessao_motor`); vale em tudo que recebe o PID do jogo (vigia, gravação, telemetria).
    pub id: u32,
    pub rom: String,
    /// A partida anterior, quando o jogo foi trocado no motor que já estava aberto (mesma janela).
    pub trocou_de: Option<u32>,
    /// A pasta que o motor grava para quem assiste (ranked transmitida).
    pub transmitindo: Option<PathBuf>,
}

/// Abre o jogo no ShmupX Emulator com o primeiro ROM da lista que o jogador tem. Em tela cheia;
/// com `janela`, em janela. Com o motor já aberto, troca o jogo nele (mesma janela); se o motor
/// não aceitar a troca, fecha o anterior e abre outro.
pub fn abrir(pasta: &Path, roms: &[String], janela: bool, motor: Option<&Motor>) -> Result<JogoAberto, String> {
    let roms: Vec<String> = roms.iter().map(|r| r.trim().to_lowercase()).filter(|r| rom_valido(r)).collect();
    if roms.is_empty() {
        return Err("o Client ainda não sabe abrir este jogo no emulador".into());
    }
    let motor = motor.ok_or(SEM_EMULADOR)?;
    let lancamento = preparar_lancamento(motor, pasta, &roms, janela)?;
    if !lancamento.dupla && !lancamento.tv_mister && !lancamento.assistir {
        match super::sessao_motor::trocar(&lancamento) {
            Ok(Some((id, anterior))) => {
                log::info!("emulador: {} na mesma janela do ShmupX Emulator (partida {anterior} -> {id})", lancamento.rom);
                return Ok(JogoAberto { id, rom: lancamento.rom, trocou_de: Some(anterior), transmitindo: lancamento.transmitindo });
            }
            Ok(None) => {}
            Err(e) => log::warn!("emulador: troca de jogo no motor aberto: {e}"),
        }
    }
    // TV do MiSTer: o jogo novo assume a TV antes de o motor anterior fechar, para o fim dele não
    // tirar o MiSTer do core Groovy.
    if lancamento.tv_mister {
        super::tv_mister::assumir();
    }
    // Um motor só: o que estava aberto (sem aceitar a troca, na dupla online ou na TV do MiSTer)
    // fecha antes.
    super::sessao_motor::fechar_aberto();
    let transmitindo = lancamento.transmitindo.clone();
    let (id, rom) = abrir_processo(motor, lancamento)?;
    Ok(JogoAberto { id, rom, trocou_de: None, transmitindo })
}

/// Opções do motor que mudam de um jogo para outro (`preparar_lancamento` e
/// `argumentos_de_video`). Na troca de jogo no mesmo processo, voltam ao padrão antes de receber
/// as do jogo novo: a que o jogo novo não usa não fica com o valor do anterior.
const OPCOES_DA_PARTIDA: &[&str] = &[
    "rompath", "cfg_directory", "nvram_directory", "snapshot_directory", "skip_gameinfo", "shmupx_ranked",
    "window", "monitor", "switchres", OPCAO_SEM_BORDA, "video", "bgfx_screen_chains", "screen", "ctrlrpath", "ctrlr",
    // Vertical e Inverter tela (TV do MiSTer): o giro do jogo anterior não fica no novo.
    "autoror", "autorol", "flipx", "flipy",
    // Transmissão da partida: cada partida grava na pasta dela (o motor antigo ignora o padrao=).
    super::transmissao::OPCAO_ENVIO, super::transmissao::OPCAO_ASSISTIR,
];

/// Variáveis do plugin do ShmupX que mudam de um jogo para outro (Caravan, tela final do ranked).
const AMBIENTE_DA_PARTIDA: &[&str] = &["SHMUPX_CARAVAN_SEGUNDOS", "SHMUPX_JOGADOR_CARTAO", "SHMUPX_POSICAO_ARQUIVO", "SHMUPX_IDIOMA"];

/// Tudo para abrir um jogo no motor: o ROM, os argumentos (depois do ROM) e as variáveis do plugin.
#[derive(Debug, Clone)]
pub struct Lancamento {
    pub rom: String,
    /// Console: o sistema do MAME que abre o cartucho (o `-cart` vai em `args`).
    pub sistema: Option<String>,
    pub args: Vec<String>,
    pub ambiente: Vec<(String, String)>,
    pub pasta_do_motor: PathBuf,
    pub ranking: bool,
    /// Treino em dupla online: sempre num processo novo (a conexão é do processo).
    pub dupla: bool,
    /// Imagem na TV do MiSTer (nogpu): sempre num processo novo. Trocado no mesmo processo, o motor
    /// fecha a conexão com o core Groovy (`CMD_CLOSE`) e a do jogo novo não volta: a TV ficava na
    /// tela de espera do Groovy. No MiSTer não há janela no PC para manter.
    pub tv_mister: bool,
    /// Modo telespectador: sempre num processo novo (a partida vem do arquivo da transmissão).
    pub assistir: bool,
    /// Transmitindo: a pasta que o motor grava (`-shmupx_cast_out`), quando o motor tem a opção.
    pub transmitindo: Option<PathBuf>,
}

impl Lancamento {
    /// Linha do comando `trocar` para o plugin do ShmupX (campos separados por TAB). `None`: algum
    /// valor tem TAB ou quebra de linha e não cabe no comando.
    pub fn comando_trocar(&self) -> Option<String> {
        // Console abre num processo novo: o plugin troca só jogos de arcade, pelo nome do ROM.
        if self.sistema.is_some() {
            return None;
        }
        let mut campos = vec!["trocar".to_string(), format!("rom={}", self.rom)];
        campos.extend(OPCOES_DA_PARTIDA.iter().map(|o| format!("padrao={o}")));
        campos.extend(self.args.iter().map(|a| format!("arg={a}")));
        for nome in AMBIENTE_DA_PARTIDA {
            let valor = self.ambiente.iter().find(|(n, _)| n == nome).map_or("", |(_, v)| v.as_str());
            campos.push(format!("env={nome}={valor}"));
        }
        if campos.iter().any(|c| c.contains(['\t', '\r', '\n'])) {
            return None;
        }
        Some(campos.join("\t") + "\n")
    }
}

/// Monta a abertura no ShmupX Engine: `shmupx-engine <rom> -rompath <pasta>` com o plugin de
/// telemetria, as travas do ranked, o vídeo e os controles do jogador.
fn preparar_lancamento(motor: &Motor, pasta: &Path, roms: &[String], janela: bool) -> Result<Lancamento, String> {
    let pasta_do_motor = motor.exe.parent().map(Path::to_path_buf).unwrap_or_default();
    // Ranked: só os ROMs com o estado inicial do ShmupX no pacote do motor (o jogo na tela de start
    // com 1 crédito, ficha travada). Sem ele, o jogo começaria do zero com a ficha liberada.
    let roms: Vec<&String> = if motor.ranking {
        let com_estado: Vec<&String> = roms.iter().filter(|rom| estado_ranked(&pasta_do_motor, rom).is_file()).collect();
        if com_estado.is_empty() {
            return Err("este jogo ainda não tem o Ranked nesta versão do ShmupX Emulator; atualize o ShmupX Client".to_string());
        }
        com_estado
    } else {
        roms.iter().collect()
    };
    let Some(rom) = roms.iter().copied().find(|rom| pasta.join(format!("{rom}.zip")).is_file()) else {
        return Err(format!("o ROM deste jogo ({}) não está nas pastas de ROMs deste computador", roms.iter().map(|r| r.as_str()).collect::<Vec<_>>().join(" ou ")));
    };
    let rompath = pasta.to_string_lossy().into_owned();
    // Console: o sistema do MAME abre o cartucho (o `.zip` do ROM).
    let sistema = match motor.sistema.as_deref() {
        Some(sistema) if !rom_valido(sistema) => return Err(format!("sistema de console inválido: {sistema:?}")),
        outro => outro.map(str::to_string),
    };
    let cartucho = sistema.as_ref().map(|_| pasta.join(format!("{rom}.zip")));
    for sub in ["cfg", "nvram", "snap", "ini"] {
        std::fs::create_dir_all(motor.dados.join(sub)).map_err(|e| format!("não foi possível preparar a pasta do ShmupX Engine: {e}"))?;
    }
    let caminho = |sub: &str| motor.dados.join(sub).to_string_lossy().into_owned();
    let mut args: Vec<String> = cartucho.iter().flat_map(|c| ["-cart".to_string(), c.to_string_lossy().into_owned()]).collect();
    args.extend([
        "-rompath".into(), rompath,
        "-cfg_directory".into(), caminho("cfg"),
        "-nvram_directory".into(), caminho("nvram"),
        "-snapshot_directory".into(), caminho("snap"),
        "-inipath".into(), caminho("ini"),
        "-plugin".into(), "shmupx".into(), "-skip_gameinfo".into(),
    ]);
    let mut ambiente: Vec<(String, String)> = Vec::new();
    if motor.ranking {
        args.push("-shmupx_ranked".into());
    }
    // Treino em dupla online: o motor conecta ao parceiro antes do primeiro quadro.
    let dupla = motor.dupla.as_ref().filter(|_| !motor.ranking);
    if let Some(dupla) = dupla {
        dupla.validar()?;
        if !motor_conhece_opcao(&motor.exe, OPCAO_NETPLAY) {
            return Err("este ShmupX Emulator ainda não tem o treino em dupla; atualize o ShmupX Client".to_string());
        }
        args.extend(dupla.argumentos());
    }
    // Transmissão da partida: quem joga a ranked grava para quem assiste (motor sem a opção: a
    // partida abre sem transmissão); quem assiste refaz a partida que chega.
    let transmitindo = motor.transmitir.clone().filter(|_| motor.ranking && motor.assistir.is_none() && motor_conhece_opcao(&motor.exe, super::transmissao::OPCAO_ENVIO));
    if let Some(pasta) = &transmitindo {
        args.extend([format!("-{}", super::transmissao::OPCAO_ENVIO), pasta.to_string_lossy().into_owned()]);
    }
    if let Some(pasta) = &motor.assistir {
        if !motor_conhece_opcao(&motor.exe, super::transmissao::OPCAO_ASSISTIR) {
            return Err("este ShmupX Emulator ainda não assiste partidas; atualize o ShmupX Client".to_string());
        }
        args.extend([format!("-{}", super::transmissao::OPCAO_ASSISTIR), pasta.to_string_lossy().into_owned()]);
    }
    // Caravan: o plugin do ShmupX desenha o contador e o resultado no fim do tempo.
    if let Some(segundos) = motor.caravan_segundos.filter(|_| motor.ranking) {
        ambiente.push(("SHMUPX_CARAVAN_SEGUNDOS".into(), segundos.to_string()));
    }
    // Tela final da partida ranked (game over ou fim do tempo): o cartão do jogador e a posição.
    if motor.ranking {
        if let Some(cartao) = &motor.cartao_jogador {
            ambiente.push(("SHMUPX_JOGADOR_CARTAO".into(), cartao.to_string_lossy().into_owned()));
        }
        if let Some(arquivo) = &motor.posicao_arquivo {
            ambiente.push(("SHMUPX_POSICAO_ARQUIVO".into(), arquivo.to_string_lossy().into_owned()));
        }
        if let Some(idioma) = &motor.idioma {
            ambiente.push(("SHMUPX_IDIOMA".into(), idioma.clone()));
        }
    }
    let scanlines_disponiveis = pasta_do_motor.join("bgfx").join("chains").join(format!("{CADEIA_SCANLINES}.json")).is_file();
    if motor.video.scanlines && !scanlines_disponiveis {
        log::warn!("emulador: scanlines pedidas, mas o ShmupX Engine não tem bgfx/chains/{CADEIA_SCANLINES}.json; abrindo sem");
    }
    // Shaders do bgfx no pacote: a tela cheia sem borda depende deles.
    let bgfx_disponivel = pasta_do_motor.join("bgfx").is_dir();
    if !bgfx_disponivel {
        log::warn!("emulador: o ShmupX Engine não tem bgfx/; a tela cheia não fica sem borda");
    }
    let motor_sem_borda = motor_conhece_opcao(&motor.exe, OPCAO_SEM_BORDA);
    if !motor_sem_borda {
        log::warn!("emulador: este ShmupX Engine não tem -{OPCAO_SEM_BORDA}; a tela cheia pode sumir ao perder o foco");
    }
    args.extend(argumentos_de_video(&motor.video, janela, scanlines_disponiveis, bgfx_disponivel, motor_sem_borda));
    // Controles mapeados no Client: arquivo do MAME que vale para todos os jogos. Se falhar, o jogo
    // abre com os controles padrão.
    // Na TV do MiSTer os controles vêm do MiSTer (o mapeamento dele): o do PC não vale.
    let controles: &[super::controles::ControleMapeado] = if motor.video.controle_do_mister() { &[] } else { &motor.controles };
    match super::controles::preparar_ctrlr(&motor.dados, controles, dupla.is_some()) {
        Ok(extra) => args.extend(extra),
        Err(e) => log::warn!("emulador: {e}"),
    }
    Ok(Lancamento { rom: rom.clone(), sistema, args, ambiente, pasta_do_motor, ranking: motor.ranking, dupla: dupla.is_some(), tv_mister: motor.video.mister().is_some(), assistir: motor.assistir.is_some(), transmitindo })
}

/// Abre o motor num processo novo. Os eventos do plugin (`SHMUPX {...}`) saem na saída padrão; a
/// entrada padrão fica com o Client, para trocar de jogo no mesmo processo (`sessao_motor`).
fn abrir_processo(motor: &Motor, lancamento: Lancamento) -> Result<(u32, String), String> {
    let mut comando = comando_exe(&motor.exe);
    // Arcade: o nome do ROM; console: o sistema (o cartucho vai no `-cart`).
    comando.arg(lancamento.sistema.as_deref().unwrap_or(&lancamento.rom)).args(&lancamento.args).envs(lancamento.ambiente.iter().map(|(n, v)| (n, v)));
    // O motor acha bgfx/, artwork/ e plugins/ relativos à pasta dele.
    if motor.exe.parent().is_some() {
        comando.current_dir(&lancamento.pasta_do_motor);
    }
    log::info!("emulador: ShmupX Engine {} com {}{}", motor.exe.display(), lancamento.rom, if lancamento.ranking { " (ranking)" } else { "" });
    // A saída padrão traz a telemetria (`SHMUPX {...}`): a run ranked usa o placar da memória.
    // Os avisos do motor (ROM incompleto etc.) vão para o log do Client, não para um terminal.
    comando.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut filho = comando.spawn().map_err(erro_ao_abrir)?;
    let pid = filho.id();
    super::sessao_motor::registrar(pid, filho.stdin.take(), lancamento.dupla || lancamento.tv_mister || lancamento.assistir);
    if let Some(saida) = filho.stdout.take() {
        super::telemetria::acompanhar(pid, saida);
    }
    if let Some(erros) = filho.stderr.take() {
        std::thread::spawn(move || {
            use std::io::BufRead;
            for linha in std::io::BufReader::new(erros).lines().map_while(Result::ok) {
                let linha = linha.trim();
                if !linha.is_empty() {
                    log::info!("ShmupX Engine: {linha}");
                }
            }
        });
    }
    Ok((pid, lancamento.rom))
}

#[cfg(test)]
mod tests {
    #[test]
    fn video_do_motor_vira_argumentos() {
        let padrao = VideoDoMotor::default();
        let sem_borda = ["-noswitchres", "-shmupx_borderless", "-video", "bgfx"];
        let com = |inicio: &[&str], fim: &[&str]| -> Vec<String> { inicio.iter().chain(fim).map(|s| s.to_string()).collect() };
        // Em janela: já pronta para a tela cheia sem borda (duplo clique, Alt+Enter no jogo).
        assert_eq!(
            argumentos_de_video(&padrao, false, true, true, true),
            com(&["-window", "-monitor", "lcd"], &[&sem_borda[..], &["-bgfx_screen_chains", "shmupx-scanlines"]].concat())
        );
        // Sem a cadeia no pacote, abre sem scanlines em vez de falhar.
        assert_eq!(argumentos_de_video(&padrao, false, false, true, true), com(&["-window", "-monitor", "lcd"], &sem_borda));
        // Tela cheia: sempre sem borda, nunca a exclusiva (também numa preferência antiga sem borderless).
        let tela_cheia = VideoDoMotor { windowed: false, scanlines: false, ..padrao.clone() };
        assert_eq!(argumentos_de_video(&tela_cheia, false, true, true, true), com(&["-nowindow", "-monitor", "lcd"], &sem_borda));
        assert_eq!(argumentos_de_video(&VideoDoMotor { borderless: true, ..tela_cheia.clone() }, false, true, true, true), com(&["-nowindow", "-monitor", "lcd"], &sem_borda));
        // A janela forçada vence a tela cheia.
        assert_eq!(argumentos_de_video(&tela_cheia, true, true, true, true)[0], "-window");
        // Motor antigo, sem a opção: só o bgfx sem trocar o modo de vídeo.
        assert_eq!(argumentos_de_video(&tela_cheia, false, true, true, false), ["-nowindow", "-monitor", "lcd", "-noswitchres", "-video", "bgfx"]);
        // Sem os shaders do bgfx no pacote, fica o vídeo comum do motor.
        assert_eq!(argumentos_de_video(&tela_cheia, false, true, false, true), ["-nowindow", "-monitor", "lcd"]);
        // TV de tubo: sem borda também, mas com a troca para 15 kHz e sem scanlines por cima.
        // TV do MiSTer (nogpu): só a saída de rede e os controles do MiSTer; sem endereço, o vídeo comum.
        let mister = VideoDoMotor { resolution: "mister".into(), mister_host: "192.168.0.7".into(), ..padrao.clone() };
        assert_eq!(argumentos_de_video(&mister, true, true, true, true), ["-video", "mister", "-mister_ip", "192.168.0.7", "-aspect", "4:3", "-background_input"]);
        let com_controle = VideoDoMotor { play_on_mister: true, ..mister.clone() };
        assert_eq!(argumentos_de_video(&com_controle, true, true, true, true), ["-video", "mister", "-mister_ip", "192.168.0.7", "-aspect", "4:3", "-joystickprovider", "mister"]);
        // Vertical e Inverter tela: giro do jogo na TV do MiSTer.
        let fim = |v: VideoDoMotor| argumentos_de_video(&v, true, true, true, true)[6..].to_vec();
        assert_eq!(fim(VideoDoMotor { mister_vertical: true, ..com_controle.clone() }), ["-joystickprovider", "mister", "-autoror"]);
        assert_eq!(fim(VideoDoMotor { mister_vertical: true, mister_invert: true, ..com_controle.clone() }), ["-joystickprovider", "mister", "-autorol"]);
        assert_eq!(fim(VideoDoMotor { mister_invert: true, ..mister.clone() }), ["-background_input", "-flipx", "-flipy"]);
        assert_eq!(argumentos_de_video(&VideoDoMotor { mister_host: "x; rm".into(), ..mister.clone() }, false, true, true, true)[0], "-window");
        assert_eq!(argumentos_de_video(&VideoDoMotor { mister_host: String::new(), ..mister }, false, true, true, true)[0], "-window");
        let crt = VideoDoMotor { resolution: "crt15".into(), ..padrao.clone() };
        assert_eq!(argumentos_de_video(&crt, false, true, true, true), ["-window", "-shmupx_borderless", "-video", "bgfx"]);
        assert_eq!(argumentos_de_video(&VideoDoMotor { windowed: false, ..crt.clone() }, false, true, true, true), ["-nowindow", "-shmupx_borderless", "-video", "bgfx"]);
        // Monitor de tubo de PC (31 kHz): troca para o modo do jogo em 31 kHz, sem scanlines por cima.
        let crt31 = VideoDoMotor { resolution: "crt31".into(), windowed: false, ..padrao.clone() };
        assert_eq!(argumentos_de_video(&crt31, false, true, true, true), ["-nowindow", "-monitor", "pc_31_120", "-shmupx_borderless", "-video", "bgfx"]);
        // Monitor escolhido vai no -screen; nome estranho é ignorado (abre no principal).
        let segundo = VideoDoMotor { monitor: r"\\.\DISPLAY2".into(), scanlines: false, ..padrao.clone() };
        assert_eq!(argumentos_de_video(&segundo, false, true, true, true), com(&["-window", "-monitor", "lcd"], &[&sem_borda[..], &["-screen", r"\\.\DISPLAY2"]].concat()));
        let estranho = VideoDoMotor { monitor: r"\\.\DISPLAY2 -x".into(), scanlines: false, ..padrao };
        assert_eq!(argumentos_de_video(&estranho, false, true, true, true), com(&["-window", "-monitor", "lcd"], &sem_borda));
    }

    #[test]
    fn video_do_motor_aceita_campos_ausentes() {
        let v: VideoDoMotor = serde_json::from_str(r#"{"scanlines":false}"#).unwrap();
        assert_eq!(v, VideoDoMotor { scanlines: false, ..VideoDoMotor::default() });
    }

    use super::*;

    #[test]
    fn comando_trocar_leva_o_jogo_as_opcoes_e_o_ambiente() {
        let lancamento = Lancamento {
            rom: "ket".into(),
            sistema: None,
            args: vec!["-rompath".into(), r"D:\roms".into(), "-shmupx_ranked".into()],
            ambiente: vec![("SHMUPX_IDIOMA".into(), "en".into())],
            pasta_do_motor: PathBuf::new(),
            ranking: true,
            dupla: false,
            tv_mister: false,
            assistir: false,
            transmitindo: None,
        };
        let linha = lancamento.comando_trocar().unwrap();
        assert!(linha.starts_with("trocar\trom=ket\t"));
        assert!(linha.ends_with('\n'));
        assert!(linha.contains("\tpadrao=shmupx_ranked\t"), "a opção do jogo anterior volta ao padrão");
        assert!(linha.contains("\tpadrao=autoror\t") && linha.contains("\tpadrao=flipy\t"), "o giro do jogo anterior volta ao padrão");
        assert!(linha.contains("\targ=-rompath\targ=D:\\roms\targ=-shmupx_ranked\t"));
        assert!(linha.contains("\tenv=SHMUPX_IDIOMA=en"));
        // A variável que o jogo novo não usa vai vazia: não fica a do jogo anterior.
        assert!(linha.contains("\tenv=SHMUPX_CARAVAN_SEGUNDOS=\t"));
        let com_tab = Lancamento { args: vec!["-rompath".into(), "D:\\a\tb".into()], ..lancamento };
        assert!(com_tab.comando_trocar().is_none(), "TAB no valor não cabe no comando");
        let console = Lancamento { rom: "axelayu".into(), sistema: Some("snes".into()), args: vec![], ..com_tab };
        assert!(console.comando_trocar().is_none(), "console abre num processo novo");
    }

    #[test]
    fn le_os_zips_da_pasta() {
        let pasta = std::env::temp_dir().join(format!("shmupx-roms-teste-{}", std::process::id()));
        std::fs::create_dir_all(&pasta).unwrap();
        for nome in ["sonicwi2.zip", "KET.ZIP", "roms.json", "notas.txt"] {
            std::fs::write(pasta.join(nome), b"").unwrap();
        }
        let lida = ler(&pasta, true);
        assert!(lida.found && lida.emulador);
        assert_eq!(lida.roms, ["ket", "sonicwi2"]);
        let _ = std::fs::remove_dir_all(&pasta);
        assert!(!ler(&pasta, false).found);
    }

    #[test]
    fn so_nomes_de_rom_viram_argumento() {
        assert!(rom_valido("sonicwi2"));
        assert!(rom_valido("md_thunderf4"));
        assert!(!rom_valido(""));
        assert!(!rom_valido("../x"));
        assert!(!rom_valido("ket -w"));
        assert!(abrir(Path::new("."), &["../../x".into()], false, None).is_err());
        // Sem o ShmupX Emulator, nada abre (não há outro emulador).
        assert_eq!(abrir(Path::new("."), &["sonicwi2".into()], false, None), Err(SEM_EMULADOR.to_string()));
    }

    /// Lê os ROMs deste PC: `cargo test -- --ignored roms_deste_pc --nocapture`.
    #[test]
    #[ignore = "depende dos ROMs deste PC"]
    fn roms_deste_pc() {
        let b = ler(&crate::pastas::roms(), true);
        println!("found={} root={:?} roms={} {:?}", b.found, b.root, b.roms.len(), b.roms.iter().take(12).collect::<Vec<_>>());
    }
}

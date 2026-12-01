//! Transmissão da partida (modo telespectador), como no Fightcade: quem assiste não recebe vídeo.
//!
//! Quem joga a ranked no ShmupX Emulator: o motor grava a partida em `<pasta>/stream.bin`
//! (`-shmupx_cast_out`: os controles de cada quadro e, a cada ~15 s, um quadro-chave do estado) e o
//! Client manda o arquivo, em pedaços, para o relay (`shmupx-cast`, Cloud Run). Quem assiste (dois
//! cliques no jogador na sala) recebe do relay o cabeçalho e tudo desde o último quadro-chave,
//! grava num arquivo e abre o próprio motor em modo telespectador (`-shmupx_cast_in`), que refaz a
//! partida com os ROMs dele. Formato do arquivo: shmupx-engine/docs/TRANSMISSAO.md.
//!
//! Nada aqui afeta a partida de quem joga: o envio roda no Client (outro processo), e uma falha de
//! rede só deixa a transmissão de fora.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

/// Opções do ShmupX Engine (patch `0014` do motor).
pub const OPCAO_ENVIO: &str = "shmupx_cast_out";
pub const OPCAO_ASSISTIR: &str = "shmupx_cast_in";

/// Relay da transmissão. O build pode apontar outro com `SHMUPX_CAST_URL`, e a variável no ambiente
/// do Client vale por cima (testes com o relay local).
const RELAY: &str = match option_env!("SHMUPX_CAST_URL") {
    Some(url) => url,
    None => "https://shmupx-cast-230979440400.us-central1.run.app",
};

fn relay() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| std::env::var("SHMUPX_CAST_URL").ok().filter(|u| u.starts_with("http")).unwrap_or_else(|| RELAY.to_string()))
}

/// O ID token do Firebase na hora de começar (ou recomeçar) no relay.
type Token = Arc<dyn Fn() -> Option<String> + Send + Sync>;

const ARQUIVO: &str = "stream.bin";
const INTERVALO_DE_ENVIO: Duration = Duration::from_millis(250);
/// O motor fechou (ou travou) e o arquivo parou de crescer: a transmissão acaba.
const PARADO: Duration = Duration::from_secs(8);

const REC_INPUT: u8 = 1;
const REC_KEYMARK: u8 = 2;
const REC_KEYDATA: u8 = 3;
const REC_END: u8 = 4;

fn http() -> reqwest::Client {
    static CLIENTE: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENTE
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(40))
                .connect_timeout(Duration::from_secs(10))
                .build()
                .unwrap_or_default()
        })
        .clone()
}

/// Pasta de trabalho das transmissões (fora da pasta do programa, apagada no fim de cada uma).
fn pasta_base(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_cache_dir().ok().map(|p| p.join("transmissao"))
}

fn pasta_nova(app: &AppHandle, tipo: &str) -> Option<PathBuf> {
    let mut sorteio = [0u8; 8];
    getrandom::getrandom(&mut sorteio).ok()?;
    let pasta = pasta_base(app)?.join(format!("{tipo}-{:016x}", u64::from_le_bytes(sorteio)));
    std::fs::create_dir_all(&pasta).ok()?;
    Some(pasta)
}

/// Restos de transmissões anteriores (Client fechado no meio de uma).
pub fn limpar_antigas(app: &AppHandle) {
    if let Some(base) = pasta_base(app) {
        let _ = std::fs::remove_dir_all(base);
    }
}

// ---------------------------------------------------------------------------------------------
// Leitura do stream.bin
// ---------------------------------------------------------------------------------------------

fn u32_em(dados: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([dados[i], dados[i + 1], dados[i + 2], dados[i + 3]])
}

/// Tamanho do cabeçalho completo em `dados` (que começa no início do arquivo), ou `None` se ainda
/// não chegou inteiro.
fn tamanho_do_cabecalho(dados: &[u8]) -> Result<Option<usize>, String> {
    if dados.len() < 25 {
        return Ok(None);
    }
    if u32_em(dados, 0) != 0x5343_5853 {
        return Err("arquivo da transmissão inválido".into());
    }
    let tamanho = 25 + dados[24] as usize;
    Ok((dados.len() >= tamanho).then_some(tamanho))
}

/// Nome do jogo (ROM) no cabeçalho.
fn jogo_do_cabecalho(dados: &[u8]) -> Option<String> {
    let tamanho = tamanho_do_cabecalho(dados).ok()??;
    String::from_utf8(dados[25..tamanho].to_vec()).ok()
}

/// Um registro completo no começo de `dados`: (tipo, quadro, tamanho), ou `None` se incompleto.
fn registro(dados: &[u8]) -> Result<Option<(u8, u32, usize)>, String> {
    if dados.len() < 5 {
        return Ok(None);
    }
    let tipo = dados[0];
    let quadro = u32_em(dados, 1);
    let tamanho = match tipo {
        REC_INPUT if dados.len() < 6 => return Ok(None),
        REC_INPUT => 6 + dados[5] as usize * 9,
        REC_KEYMARK | REC_END => 5,
        REC_KEYDATA if dados.len() < 17 => return Ok(None),
        REC_KEYDATA => 17 + u32_em(dados, 13) as usize,
        outro => return Err(format!("registro desconhecido {outro} na transmissão")),
    };
    Ok((dados.len() >= tamanho).then_some((tipo, quadro, tamanho)))
}

/// O que já foi lido do arquivo de quem joga: onde termina o último registro completo, onde
/// começa cada quadro-chave e onde termina o KEYDATA de cada um.
#[derive(Default)]
struct Leitura {
    cabecalho: Option<usize>,
    /// bytes ainda não analisados, a partir de `analisado`
    resto: Vec<u8>,
    analisado: u64,
    marcas: BTreeMap<u64, u32>,
    marca_do_quadro: HashMap<u32, u64>,
    /// fim do KEYDATA -> quadro
    prontas: BTreeMap<u64, u32>,
    /// KEYMARK do último quadro-chave completo
    ultima_pronta: Option<u64>,
    fim: bool,
}

impl Leitura {
    fn acrescentar(&mut self, novos: &[u8]) -> Result<(), String> {
        self.resto.extend_from_slice(novos);
        if self.cabecalho.is_none() {
            let Some(tamanho) = tamanho_do_cabecalho(&self.resto)? else { return Ok(()) };
            self.cabecalho = Some(tamanho);
            self.resto.drain(..tamanho);
            self.analisado = tamanho as u64;
        }
        let mut pos = 0;
        while let Some((tipo, quadro, tamanho)) = registro(&self.resto[pos..])? {
            let off = self.analisado + pos as u64;
            match tipo {
                REC_KEYMARK => {
                    self.marcas.insert(off, quadro);
                    self.marca_do_quadro.insert(quadro, off);
                }
                REC_KEYDATA => {
                    self.prontas.insert(off + tamanho as u64, quadro);
                    if let Some(&marca) = self.marca_do_quadro.get(&quadro) {
                        self.ultima_pronta = Some(marca);
                    }
                }
                REC_END => self.fim = true,
                _ => {}
            }
            pos += tamanho;
        }
        self.resto.drain(..pos);
        self.analisado += pos as u64;
        Ok(())
    }
}

fn ler_trecho(arquivo: &mut std::fs::File, de: u64, ate: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = vec![0u8; (ate - de) as usize];
    arquivo.seek(SeekFrom::Start(de))?;
    arquivo.read_exact(&mut bytes)?;
    Ok(bytes)
}

// ---------------------------------------------------------------------------------------------
// Quem joga: envio para o relay
// ---------------------------------------------------------------------------------------------

/// Pasta para o motor gravar a partida ranked que vai abrir.
pub fn preparar_envio(app: &AppHandle) -> Option<PathBuf> {
    pasta_nova(app, "envio")
}

#[derive(Deserialize)]
struct Comecou {
    key: String,
    session: u64,
    uid: String,
}

struct Sessao {
    chave: String,
    sessao: u64,
    uid: String,
    /// offset no relay = offset no arquivo - desloc (recomeço a partir de um quadro-chave)
    desloc: u64,
    /// até onde (no arquivo) o relay já tem
    enviado: u64,
}

async fn comecar_no_relay(token: &Token, jogo_id: &str) -> Result<Comecou, String> {
    let token = token().ok_or("sem login")?;
    let resposta = http()
        .post(format!("{}/v1/casts", relay()))
        .bearer_auth(token)
        .json(&serde_json::json!({ "game": jogo_id }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resposta.status().is_success() {
        return Err(format!("relay respondeu {}", resposta.status()));
    }
    resposta.json::<Comecou>().await.map_err(|e| e.to_string())
}

enum ResultadoEnvio {
    Ok,
    /// o relay tem até outro ponto (offset do relay)
    Pular(u64),
    /// sessão perdida (relay reiniciou, outra partida): começa de novo
    Recomecar,
    Falhou,
}

async fn enviar_trecho(s: &Sessao, l: &Leitura, arquivo: &mut std::fs::File, ate: u64) -> ResultadoEnvio {
    let cabecalho = l.cabecalho.unwrap_or(0) as u64;
    let inicio_relay = s.enviado - s.desloc;
    let mut corpo = Vec::new();
    let mut cabecalhos = reqwest::header::HeaderMap::new();
    if inicio_relay == cabecalho {
        // primeiro envio da sessão: o cabeçalho + desde o início (ou desde o quadro-chave do recomeço)
        match ler_trecho(arquivo, 0, cabecalho) {
            Ok(c) => corpo = c,
            Err(_) => return ResultadoEnvio::Falhou,
        }
        cabecalhos.insert("x-cast-header", cabecalho.into());
    }
    match ler_trecho(arquivo, s.enviado, ate) {
        Ok(dados) => corpo.extend_from_slice(&dados),
        Err(_) => return ResultadoEnvio::Falhou,
    }
    let marcas: Vec<String> = l.marcas.range(s.enviado..ate).map(|(off, q)| format!("{}:{q}", off - s.desloc)).collect();
    if !marcas.is_empty() {
        if let Ok(v) = marcas.join(",").parse() {
            cabecalhos.insert("x-cast-marks", v);
        }
    }
    let prontas: Vec<String> = l.prontas.range(s.enviado + 1..=ate).map(|(_, q)| q.to_string()).collect();
    if !prontas.is_empty() {
        if let Ok(v) = prontas.join(",").parse() {
            cabecalhos.insert("x-cast-ready", v);
        }
    }
    let off = if inicio_relay == cabecalho { 0 } else { inicio_relay };
    let resposta = http()
        .put(format!("{}/v1/casts/{}/bytes", relay(), s.uid))
        .query(&[("key", s.chave.as_str()), ("session", &s.sessao.to_string()), ("off", &off.to_string())])
        .headers(cabecalhos)
        .body(corpo)
        .send()
        .await;
    let Ok(resposta) = resposta else { return ResultadoEnvio::Falhou };
    match resposta.status().as_u16() {
        200..=299 => ResultadoEnvio::Ok,
        409 => match resposta.json::<serde_json::Value>().await.ok().and_then(|v| v["next"].as_u64()) {
            Some(proximo) => ResultadoEnvio::Pular(proximo),
            None => ResultadoEnvio::Recomecar,
        },
        404 | 410 => ResultadoEnvio::Recomecar,
        _ => ResultadoEnvio::Falhou,
    }
}

/// Manda para o relay a partida que o motor `id` grava em `pasta` (ranked do jogo `jogo_id`), até
/// o motor fechar o jogo. Depois apaga a pasta.
pub fn iniciar_envio(app: AppHandle, pasta: PathBuf, jogo_id: String, id: u32) {
    let token: Token = Arc::new(move || app.state::<crate::session::SessionState>().snapshot().token);
    tauri::async_runtime::spawn(async move {
        enviar(&token, &pasta, &jogo_id, id).await;
        let _ = std::fs::remove_dir_all(&pasta);
    });
}

async fn enviar(token: &Token, pasta: &Path, jogo_id: &str, id: u32) {
    let caminho = pasta.join(ARQUIVO);
    let inicio = Instant::now();
    let mut arquivo = loop {
        match std::fs::File::open(&caminho) {
            Ok(arquivo) => break arquivo,
            Err(_) if inicio.elapsed() < Duration::from_secs(60) => tokio::time::sleep(Duration::from_millis(500)).await,
            Err(_) => {
                log::warn!("transmissão: o motor não criou {}", caminho.display());
                return;
            }
        }
    };
    let mut leitura = Leitura::default();
    let mut lido: u64 = 0;
    let mut ultimo_crescimento = Instant::now();
    let mut sessao: Option<Sessao> = None;
    let mut proxima_tentativa = Instant::now();
    let mut tentativas = 0u32;
    loop {
        // o que o motor gravou desde a última volta
        let mut novos = Vec::new();
        if arquivo.seek(SeekFrom::Start(lido)).is_ok() && arquivo.read_to_end(&mut novos).is_ok() && !novos.is_empty() {
            lido += novos.len() as u64;
            ultimo_crescimento = Instant::now();
            if let Err(e) = leitura.acrescentar(&novos) {
                log::warn!("transmissão: {e}");
                return;
            }
        }
        let completo = leitura.analisado;
        let parado = ultimo_crescimento.elapsed() > PARADO && !super::detector::processo_vivo(super::sessao_motor::pid_real(id).unwrap_or(id));

        // começa (ou recomeça) a sessão no relay; sem relay, a partida segue sem transmissão
        if sessao.is_none() && leitura.cabecalho.is_some() && Instant::now() >= proxima_tentativa {
            let cabecalho = leitura.cabecalho.unwrap_or(0) as u64;
            // recomeço: só desde o último quadro-chave completo (quem assiste começa por ele)
            let desde = if completo > cabecalho && tentativas > 0 { leitura.ultima_pronta } else { Some(cabecalho) };
            if let Some(desde) = desde {
                match comecar_no_relay(token, jogo_id).await {
                    Ok(c) => {
                        log::info!("transmissão: {jogo_id} no relay (sessão {})", c.session);
                        sessao = Some(Sessao { chave: c.key, sessao: c.session, uid: c.uid, desloc: desde - cabecalho, enviado: desde });
                    }
                    Err(e) => {
                        tentativas += 1;
                        log::warn!("transmissão: o relay não aceitou ({e}); tentando de novo");
                        proxima_tentativa = Instant::now() + Duration::from_secs((2u64 << tentativas.min(5)).min(30));
                    }
                }
            }
        }

        if let Some(s) = sessao.as_mut() {
            if s.enviado < completo {
                match enviar_trecho(s, &leitura, &mut arquivo, completo).await {
                    ResultadoEnvio::Ok => s.enviado = completo,
                    ResultadoEnvio::Pular(proximo) => {
                        let no_arquivo = proximo + s.desloc;
                        if no_arquivo >= s.desloc + leitura.cabecalho.unwrap_or(0) as u64 && no_arquivo <= completo {
                            s.enviado = no_arquivo;
                        } else {
                            sessao = None;
                            tentativas += 1;
                        }
                    }
                    ResultadoEnvio::Recomecar => {
                        log::info!("transmissão: sessão perdida no relay; recomeçando");
                        sessao = None;
                        tentativas += 1;
                    }
                    ResultadoEnvio::Falhou => tokio::time::sleep(Duration::from_secs(1)).await,
                }
            }
        }

        let tudo_enviado = sessao.as_ref().is_some_and(|s| s.enviado >= completo);
        if (leitura.fim && tudo_enviado) || parado {
            if let Some(s) = &sessao {
                let _ = http()
                    .post(format!("{}/v1/casts/{}/end", relay(), s.uid))
                    .query(&[("key", s.chave.as_str()), ("session", &s.sessao.to_string())])
                    .send()
                    .await;
            }
            log::info!("transmissão: {jogo_id} terminou");
            return;
        }
        tokio::time::sleep(INTERVALO_DE_ENVIO).await;
    }
}

// ---------------------------------------------------------------------------------------------
// Quem assiste
// ---------------------------------------------------------------------------------------------

struct Assistindo {
    pid: u32,
    parar: Arc<AtomicBool>,
}

fn assistindo() -> &'static Mutex<Option<Assistindo>> {
    static ATUAL: OnceLock<Mutex<Option<Assistindo>>> = OnceLock::new();
    ATUAL.get_or_init(|| Mutex::new(None))
}

/// Fecha a partida assistida (motor e download).
fn parar_atual() {
    if let Some(atual) = crate::util::travar(assistindo()).take() {
        atual.parar.store(true, Ordering::Relaxed);
        std::thread::spawn(move || super::detector::fechar_jogo(atual.pid, Duration::from_secs(3)));
    }
}

#[derive(Clone, Serialize)]
struct EventoTransmissao {
    pid: u32,
    evento: serde_json::Value,
}

/// Linha `SHMUPX_CAST {...}` da saída do motor `pid`, repassada à interface como
/// `transmissao://evento` (só a do motor de quem assiste interessa à interface).
pub fn repassar_evento(pid: u32, linha: &str) {
    let Some(json) = linha.strip_prefix("SHMUPX_CAST ") else { return };
    let Ok(evento) = serde_json::from_str::<serde_json::Value>(json.trim()) else { return };
    if let Some(app) = APP.get() {
        let _ = app.emit("transmissao://evento", EventoTransmissao { pid, evento });
    }
}

static APP: OnceLock<AppHandle> = OnceLock::new();

pub fn registrar_app(app: &AppHandle) {
    let _ = APP.set(app.clone());
    limpar_antigas(app);
}

struct Entrada {
    corpo: Vec<u8>,
    sessao: u64,
    proximo: u64,
}

/// Entra na transmissão: o cabeçalho e tudo desde o último quadro-chave completo.
async fn entrar(uid: &str) -> Result<Entrada, String> {
    let resposta = http()
        .get(format!("{}/v1/casts/{uid}/watch", relay()))
        .send()
        .await
        .map_err(|e| {
            log::warn!("assistir: relay indisponível: {e}");
            "ASSISTIR_SEM_CONEXAO".to_string()
        })?;
    match resposta.status().as_u16() {
        200 => {}
        404 => return Err("ASSISTIR_NAO_TRANSMITE".into()),
        204 => return Err("ASSISTIR_COMECANDO".into()),
        outro => {
            log::warn!("assistir: relay respondeu {outro}");
            return Err("ASSISTIR_SEM_CONEXAO".into());
        }
    }
    let numero = |nome: &str| resposta.headers().get(nome).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    let (Some(sessao), Some(proximo)) = (numero("x-cast-session"), numero("x-cast-next")) else {
        return Err("ASSISTIR_SEM_CONEXAO".into());
    };
    let corpo = resposta.bytes().await.map_err(|_| "ASSISTIR_SEM_CONEXAO".to_string())?.to_vec();
    Ok(Entrada { corpo, sessao, proximo })
}

/// Baixa o resto da transmissão (long-poll) para o arquivo que o motor lê, até o fim ou até parar.
async fn baixar(uid: String, mut arquivo: std::fs::File, sessao: u64, mut proximo: u64, parar: Arc<AtomicBool>, pid: u32) {
    let mut falhas = 0u32;
    while !parar.load(Ordering::Relaxed) && super::detector::processo_vivo(pid) {
        let resposta = http()
            .get(format!("{}/v1/casts/{uid}/watch", relay()))
            .query(&[("session", sessao.to_string()), ("from", proximo.to_string())])
            .send()
            .await;
        let resposta = match resposta {
            Ok(r) => r,
            Err(e) => {
                falhas += 1;
                log::info!("assistir: {e}");
                tokio::time::sleep(Duration::from_millis(500 * u64::from(falhas.min(6)))).await;
                continue;
            }
        };
        match resposta.status().as_u16() {
            200 => {}
            204 => continue,
            status => {
                // 410: quem joga começou outra partida (ou ficamos para trás demais); 404: acabou
                log::info!("assistir: a transmissão de {uid} acabou ({status})");
                return;
            }
        }
        falhas = 0;
        let numero = |nome: &str| resposta.headers().get(nome).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
        let novo_proximo = numero("x-cast-next");
        let acabou = resposta.headers().get("x-cast-ended").is_some_and(|v| v == "1");
        let Ok(bytes) = resposta.bytes().await else { continue };
        if !bytes.is_empty() && (arquivo.write_all(&bytes).is_err() || arquivo.flush().is_err()) {
            log::warn!("assistir: não foi possível gravar a transmissão");
            return;
        }
        proximo = novo_proximo.unwrap_or(proximo + bytes.len() as u64);
        if acabou && bytes.is_empty() {
            return;
        }
    }
}

/// Dois cliques num jogador da sala jogando ranked: abre o ShmupX Emulator em modo telespectador,
/// em janela, com a partida dele, e devolve o processo do motor (os eventos `transmissao://evento`
/// dele são os desta partida). Erros para a interface: `ASSISTIR_NAO_TRANSMITE` (não está
/// jogando no ShmupX Emulator ou acabou), `ASSISTIR_COMECANDO` (a partida ainda não tem quadro-chave),
/// `ASSISTIR_SEM_CONEXAO`, `ASSISTIR_SEM_ROM:<rom>`, ou a mensagem do emulador.
#[tauri::command]
pub async fn transmissao_assistir(
    app: AppHandle,
    uid: String,
    roms: Vec<String>,
    pasta: Option<String>,
    motor_video: Option<super::emulador::VideoDoMotor>,
) -> Result<u32, String> {
    if uid.is_empty() || uid.len() > 128 || !uid.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("ASSISTIR_NAO_TRANSMITE".into());
    }
    parar_atual();
    let entrada = entrar(&uid).await?;
    let rom = jogo_do_cabecalho(&entrada.corpo).ok_or("ASSISTIR_SEM_CONEXAO")?;
    // o jogo transmitido tem que ser um dos ROMs desta sala
    if !roms.iter().any(|r| r.trim().eq_ignore_ascii_case(&rom)) {
        log::warn!("assistir: {uid} transmite {rom}, fora dos ROMs da sala {roms:?}");
        return Err("ASSISTIR_NAO_TRANSMITE".into());
    }
    let destino = pasta_nova(&app, "assistir").ok_or("não foi possível preparar a pasta da transmissão")?;
    let mut arquivo = std::fs::File::create(destino.join(ARQUIVO)).map_err(|e| format!("não foi possível preparar a transmissão: {e}"))?;
    arquivo.write_all(&entrada.corpo).map_err(|e| format!("não foi possível preparar a transmissão: {e}"))?;
    let _ = arquivo.flush();

    let escolhida = super::emulador::pasta_escolhida(&app);
    let padrao = super::emulador::pasta_padrao_de_roms(&app);
    let video = super::emulador::VideoDoMotor {
        // na TV do MiSTer fica a partida de quem joga no PC dele, não a assistida: aqui, só no monitor
        resolution: match motor_video.as_ref().map(|v| v.resolution.as_str()) {
            Some("mister") | None => "native".into(),
            Some(outra) => outra.into(),
        },
        ..motor_video.unwrap_or_default()
    };
    let motor = super::emulador::motor(&app).map(|m| super::emulador::Motor { ranking: false, video, assistir: Some(destino.clone()), ..m });
    let roms_do_jogo = vec![rom.clone()];
    let aberto = tauri::async_runtime::spawn_blocking(move || super::emulador::abrir(escolhida.as_deref(), pasta.as_deref(), padrao.as_deref(), &roms_do_jogo, true, motor.as_ref()))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    let aberto = match aberto {
        Ok(aberto) => aberto,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&destino);
            log::warn!("assistir: {e}");
            if e.contains("não está nas pastas de ROMs") {
                return Err(format!("ASSISTIR_SEM_ROM:{rom}"));
            }
            return Err(e);
        }
    };
    let pid = aberto.id;
    let parar = Arc::new(AtomicBool::new(false));
    *crate::util::travar(assistindo()) = Some(Assistindo { pid, parar: parar.clone() });
    log::info!("assistir: {uid} ({rom}) no motor {pid}");
    tauri::async_runtime::spawn(async move {
        baixar(uid, arquivo, entrada.sessao, entrada.proximo, parar, pid).await;
        // o motor fica no último quadro até o jogador fechar a janela; a pasta sai junto
        while super::detector::processo_vivo(pid) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let _ = std::fs::remove_dir_all(&destino);
        let mut atual = crate::util::travar(assistindo());
        if atual.as_ref().is_some_and(|a| a.pid == pid) {
            *atual = None;
        }
    });
    Ok(pid)
}

/// Fecha a partida assistida.
#[tauri::command]
pub fn transmissao_parar_assistir() {
    parar_atual();
}

#[derive(Deserialize)]
struct Ativas {
    casts: Vec<Ativa>,
}

#[derive(Deserialize)]
struct Ativa {
    uid: String,
}

/// Quem está transmitindo a ranked deste jogo agora (para a sala mostrar quem dá para assistir).
#[tauri::command]
pub async fn transmissao_ativas(jogo_id: String) -> Vec<String> {
    let resposta = http()
        .get(format!("{}/v1/casts", relay()))
        .query(&[("game", jogo_id.as_str())])
        .timeout(Duration::from_secs(10))
        .send()
        .await;
    match resposta {
        Ok(r) if r.status().is_success() => r.json::<Ativas>().await.map(|a| a.casts.into_iter().map(|c| c.uid).collect()).unwrap_or_default(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cabecalho(jogo: &str) -> Vec<u8> {
        let mut h = Vec::new();
        h.extend_from_slice(&0x5343_5853u32.to_le_bytes());
        h.extend_from_slice(&1u32.to_le_bytes());
        h.extend_from_slice(&[0; 12]);
        h.extend_from_slice(&[0; 4]);
        h.push(jogo.len() as u8);
        h.extend_from_slice(jogo.as_bytes());
        h
    }

    fn rec(tipo: u8, quadro: u32, extra: &[u8]) -> Vec<u8> {
        let mut r = vec![tipo];
        r.extend_from_slice(&quadro.to_le_bytes());
        r.extend_from_slice(extra);
        r
    }

    #[test]
    fn le_cabecalho_marcas_e_quadros_chave_em_pedacos() {
        let mut arquivo = cabecalho("ddonpach");
        assert_eq!(jogo_do_cabecalho(&arquivo).as_deref(), Some("ddonpach"));
        let h = arquivo.len() as u64;
        arquivo.extend(rec(REC_INPUT, 1, &[1, 0, 1, 0, 0, 0, 2, 0, 0, 0]));
        let marca = arquivo.len() as u64;
        arquivo.extend(rec(REC_KEYMARK, 1, &[]));
        arquivo.extend(rec(REC_INPUT, 2, &[0]));
        let mut kd = Vec::new();
        kd.extend_from_slice(&7u32.to_le_bytes());
        kd.extend_from_slice(&100u32.to_le_bytes());
        kd.extend_from_slice(&3u32.to_le_bytes());
        kd.extend_from_slice(&[9, 9, 9]);
        arquivo.extend(rec(REC_KEYDATA, 1, &kd));
        let fim_kd = arquivo.len() as u64;
        arquivo.extend(rec(REC_END, 2, &[]));

        let mut l = Leitura::default();
        // chega em pedaços de 3 bytes: nada é lido pela metade
        for pedaco in arquivo.chunks(3) {
            l.acrescentar(pedaco).unwrap();
        }
        assert_eq!(l.cabecalho, Some(h as usize));
        assert_eq!(l.analisado, arquivo.len() as u64);
        assert_eq!(l.marcas.get(&marca), Some(&1));
        assert_eq!(l.prontas.get(&fim_kd), Some(&1));
        assert_eq!(l.ultima_pronta, Some(marca));
        assert!(l.fim);
    }

    /// Ponta a ponta com o relay local e o motor deste PC: a ranked de quem joga (entradas geradas) vai
    /// ao relay pelo `enviar`; quem assiste entra no meio pelo `entrar`, recebe pelo `baixar` e refaz a
    /// partida sem divergir. Relay: `shmupx-cast` com `SHMUPX_CAST_SEM_LOGIN=1`;
    /// `SHMUPX_CAST_URL=http://127.0.0.1:8090 SHMUPX_TESTE_MOTOR=<pasta do motor>
    /// SHMUPX_TESTE_ROMS=<pasta de ROMs> [SHMUPX_TESTE_JOGO=ddonpach]`.
    #[test]
    #[ignore = "abre o ShmupX Emulator deste PC e usa o relay local"]
    fn transmissao_ponta_a_ponta() {
        use std::process::{Command, Stdio};
        let motor = PathBuf::from(std::env::var("SHMUPX_TESTE_MOTOR").expect("SHMUPX_TESTE_MOTOR"));
        let roms = std::env::var("SHMUPX_TESTE_ROMS").expect("SHMUPX_TESTE_ROMS");
        let jogo = std::env::var("SHMUPX_TESTE_JOGO").unwrap_or_else(|_| "ddonpach".into());
        let tmp = std::env::temp_dir().join("shmupx-teste-transmissao");
        let _ = std::fs::remove_dir_all(&tmp);
        let (pasta_jogador, pasta_espectador, dados) = (tmp.join("jogador"), tmp.join("espectador"), tmp.join("dados"));
        for p in [&pasta_jogador, &pasta_espectador, &dados] {
            std::fs::create_dir_all(p).unwrap();
        }
        let d = dados.to_string_lossy().into_owned();
        let comum = ["-rompath", &roms, "-cfg_directory", &d, "-nvram_directory", &d, "-inipath", &d, "-skip_gameinfo", "-window", "-plugin", "shmupx", "-video", "none", "-sound", "none"];
        let exe = motor.join("shmupx-engine.exe");
        let mut jogador = Command::new(&exe)
            .arg(&jogo).args(comum).arg("-shmupx_ranked").arg("-shmupx_cast_out").arg(&pasta_jogador).arg("-shmupx_netplay_autoinput")
            .current_dir(&motor).stdin(Stdio::piped()).stdout(std::fs::File::create(tmp.join("jogador.txt")).unwrap()).stderr(Stdio::null())
            .spawn().expect("motor de quem joga");
        let saida_espectador = tmp.join("espectador.txt");
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let token: Token = Arc::new(|| Some("teste:jogadorteste".to_string()));
            let (pasta, pid) = (pasta_jogador.clone(), jogador.id());
            let envio = tokio::spawn(async move { enviar(&token, &pasta, "dodonpachi", pid).await });
            // quem assiste entra no meio da partida
            tokio::time::sleep(Duration::from_secs(25)).await;
            let entrada = entrar("jogadorteste").await.expect("entrar na transmissão");
            assert_eq!(jogo_do_cabecalho(&entrada.corpo).as_deref(), Some(jogo.as_str()));
            let mut arquivo = std::fs::File::create(pasta_espectador.join(ARQUIVO)).unwrap();
            arquivo.write_all(&entrada.corpo).unwrap();
            let mut espectador = Command::new(&exe)
                .arg(&jogo).args(comum).arg("-shmupx_cast_in").arg(&pasta_espectador)
                .current_dir(&motor).stdin(Stdio::piped()).stdout(std::fs::File::create(&saida_espectador).unwrap()).stderr(Stdio::null())
                .spawn().expect("motor de quem assiste");
            let parar = Arc::new(AtomicBool::new(false));
            let baixa = tokio::spawn(baixar("jogadorteste".into(), arquivo, entrada.sessao, entrada.proximo, parar.clone(), espectador.id()));
            tokio::time::sleep(Duration::from_secs(40)).await;
            // quem joga fecha o jogo como o Client (comando `sair` do plugin)
            jogador.stdin.as_mut().unwrap().write_all(b"sair\n").unwrap();
            let _ = tokio::task::spawn_blocking(move || jogador.wait()).await;
            tokio::time::timeout(Duration::from_secs(30), envio).await.expect("o envio termina com o fim do jogo").unwrap();
            let limite = Instant::now() + Duration::from_secs(60);
            while Instant::now() < limite && !std::fs::read_to_string(&saida_espectador).unwrap_or_default().contains("\"ended\"") {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            parar.store(true, Ordering::Relaxed);
            let _ = espectador.kill();
            let _ = baixa.await;
        });
        let eventos = std::fs::read_to_string(&saida_espectador).unwrap();
        println!("{eventos}");
        assert!(eventos.contains("\"synced\""), "quem assiste sincronizou");
        assert!(eventos.contains("\"ended\""), "quem assiste chegou ao fim da partida");
        assert!(!eventos.contains("\"desync\""), "sem divergência");
        assert!(!eventos.contains("\"error\""), "sem erro");
    }

    #[test]
    fn registro_desconhecido_e_erro() {
        let mut l = Leitura::default();
        let mut arquivo = cabecalho("x");
        arquivo.extend(rec(9, 1, &[]));
        assert!(l.acrescentar(&arquivo).is_err());
    }
}

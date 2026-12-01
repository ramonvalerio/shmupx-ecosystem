//! Cliente do core Groovy do MiSTer (nogpu): a imagem de um jogo deste PC vai pela rede para a TV
//! ligada no MiSTer, quadro a quadro, sem compressão.
//!
//! Protocolo adaptado do GroovyMAME (`src/osd/modules/render/drawnogpu.cpp`).
//! Licença do original: BSD-3-Clause. Copyright-holders: Aaron Giles, Antonio Giner, Sergi Clara.

use std::net::UdpSocket;
use std::time::{Duration, Instant};

/// Porta do servidor do core Groovy no MiSTer.
pub const PORTA: u16 = 32100;
const CMD_CLOSE: u8 = 1;
const CMD_INIT: u8 = 2;
const CMD_SWITCHRES: u8 = 3;
const CMD_BLIT_VSYNC: u8 = 6;
/// Tamanho máximo de cada pacote de pixels (o MiSTer confere: só o último pode ser menor).
const PACOTE: usize = 1472;
/// Quadros por segundo que a TV de tubo de 15 kHz mostra. Fora disso ela perde o sincronismo.
pub const HZ_DA_TV: std::ops::RangeInclusive<f64> = 57.0..=61.0;

/// Modo de vídeo da TV (modeline).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Modo {
    pub pclock_mhz: f64,
    pub hactive: u16,
    pub hbegin: u16,
    pub hend: u16,
    pub htotal: u16,
    pub vactive: u16,
    pub vbegin: u16,
    pub vend: u16,
    pub vtotal: u16,
}

impl Modo {
    /// Progressivo de 15 kHz (240p) para `largura`×`altura`, a `hz` quadros por segundo. As
    /// proporções de varredura são as do modo 320×240 da TV de tubo (6,7 MHz, 426×262). Fora de
    /// `HZ_DA_TV`, 60 Hz: nenhum erro de medida chega à TV como uma taxa que ela não mostra.
    pub fn crt_15khz(largura: u16, altura: u16, hz: f64) -> Self {
        let hz = if HZ_DA_TV.contains(&hz) { hz } else { 60.0 };
        let htotal = ((f64::from(largura) * 426.0 / 320.0 / 2.0).round() as u16) * 2;
        let hbegin = largura + (f64::from(htotal) * 16.0 / 426.0).round() as u16;
        let hend = hbegin + (f64::from(htotal) * 31.0 / 426.0).round() as u16;
        let vtotal: u16 = 262;
        let vbegin = altura + (vtotal - altura) * 4 / 22;
        let vend = vbegin + 3;
        let pclock_mhz = f64::from(htotal) * f64::from(vtotal) * hz / 1e6;
        Self { pclock_mhz, hactive: largura, hbegin, hend, htotal, vactive: altura, vbegin, vend, vtotal }
    }

    /// Quadros por segundo da TV neste modo.
    pub fn hz(&self) -> f64 {
        self.pclock_mhz * 1e6 / (f64::from(self.htotal) * f64::from(self.vtotal))
    }

    /// Tempo de uma linha da varredura.
    pub fn linha(&self) -> Duration {
        Duration::from_secs_f64(f64::from(self.htotal) / (self.pclock_mhz * 1e6))
    }

    fn comando(&self) -> [u8; 26] {
        let mut b = [0u8; 26];
        b[0] = CMD_SWITCHRES;
        b[1..9].copy_from_slice(&self.pclock_mhz.to_le_bytes());
        for (i, v) in [self.hactive, self.hbegin, self.hend, self.htotal, self.vactive, self.vbegin, self.vend, self.vtotal].iter().enumerate() {
            b[9 + i * 2..11 + i * 2].copy_from_slice(&v.to_le_bytes());
        }
        b[25] = 0; // progressivo
        b
    }
}

/// Resposta do MiSTer a cada quadro: o quadro pedido e onde a varredura da TV estava.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Status {
    pub quadro_pedido: u32,
    pub linha_pedida: u16,
    /// Quadro que a TV está varrendo.
    pub quadro_tv: u32,
    /// Linha da varredura da TV.
    pub linha_tv: u16,
    pub bits: u8,
}

impl Status {
    fn ler(b: &[u8; 13]) -> Self {
        Self {
            quadro_pedido: u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            linha_pedida: u16::from_le_bytes([b[4], b[5]]),
            quadro_tv: u32::from_le_bytes([b[6], b[7], b[8], b[9]]),
            linha_tv: u16::from_le_bytes([b[10], b[11]]),
            bits: b[12],
        }
    }
}

/// Conexão com o core Groovy aberto no MiSTer. Ao ser descartada, encerra (`CMD_CLOSE`).
pub struct Groovy {
    socket: UdpSocket,
}

impl Groovy {
    /// Abre a conexão (`CMD_INIT`: RGB sem compressão, sem som) e espera a confirmação do MiSTer.
    /// Tenta 3 vezes: logo depois de outra conexão fechar, o MiSTer pode demorar a responder.
    pub fn conectar(host: &str) -> Result<Self, String> {
        let socket = UdpSocket::bind(("0.0.0.0", 0)).map_err(|e| format!("socket: {e}"))?;
        socket.connect((host, PORTA)).map_err(|e| format!("MiSTer em {host}: {e}"))?;
        let groovy = Self { socket };
        for _ in 0..3 {
            groovy.enviar(&[CMD_INIT, 0, 0, 0])?;
            if groovy.status(Duration::from_secs(1)).is_some() {
                return Ok(groovy);
            }
        }
        Err(format!("o core Groovy em {host} não respondeu"))
    }

    /// Troca o modo de vídeo da TV.
    pub fn modo(&self, modo: &Modo) -> Result<(), String> {
        self.enviar(&modo.comando())
    }

    /// Envia o quadro `numero` (BGR: azul, verde, vermelho, 3 bytes por pixel, do tamanho do modo).
    /// `vsync`: a linha que o MiSTer devolve na resposta (marcação de tempo de quem envia).
    pub fn quadro(&self, numero: u32, vsync: u16, rgb: &[u8]) -> Result<(), String> {
        let mut cabecalho = [0u8; 7];
        cabecalho[0] = CMD_BLIT_VSYNC;
        cabecalho[1..5].copy_from_slice(&numero.to_le_bytes());
        cabecalho[5..7].copy_from_slice(&vsync.to_le_bytes());
        self.enviar(&cabecalho)?;
        for pedaco in rgb.chunks(PACOTE) {
            self.enviar(pedaco)?;
        }
        Ok(())
    }

    /// Próxima resposta do MiSTer, esperando até `prazo`.
    pub fn status(&self, prazo: Duration) -> Option<Status> {
        let limite = Instant::now() + prazo;
        let mut b = [0u8; 13];
        loop {
            let resta = limite.saturating_duration_since(Instant::now());
            if resta.is_zero() {
                return None;
            }
            self.socket.set_read_timeout(Some(resta.max(Duration::from_micros(200)))).ok()?;
            match self.socket.recv(&mut b) {
                Ok(13) => return Some(Status::ler(&b)),
                Ok(_) => continue,
                Err(_) => return None,
            }
        }
    }

    fn enviar(&self, dados: &[u8]) -> Result<(), String> {
        self.socket.send(dados).map(|_| ()).map_err(|e| format!("envio ao MiSTer: {e}"))
    }
}

impl Drop for Groovy {
    fn drop(&mut self) {
        let _ = self.enviar(&[CMD_CLOSE]);
    }
}

/// Reta pelos pontos `(x, y)` (mínimos quadrados): `y ≈ a + b·x`. Devolve `(a, b, desvio)`, o
/// desvio dos pontos em torno da reta (na unidade de `y`). `None` com menos de 10 pontos.
pub fn reta(pontos: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    if pontos.len() < 10 {
        return None;
    }
    let n = pontos.len() as f64;
    let (mx, my) = (pontos.iter().map(|p| p.0).sum::<f64>() / n, pontos.iter().map(|p| p.1).sum::<f64>() / n);
    let cov: f64 = pontos.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let var: f64 = pontos.iter().map(|p| (p.0 - mx).powi(2)).sum();
    if var <= 0.0 {
        return None;
    }
    let b = cov / var;
    let a = my - b * mx;
    let desvio = (pontos.iter().map(|p| (p.1 - a - b * p.0).powi(2)).sum::<f64>() / n).sqrt();
    Some((a, b, desvio))
}

/// Varredura da TV no relógio do PC, pelas respostas do MiSTer: a linha absoluta
/// (`quadro × vtotal + linha`) anda `linhas_por_s` a partir de `linha_em_zero` no instante 0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Varredura {
    pub linha_em_zero: f64,
    pub linhas_por_s: f64,
    pub vtotal: f64,
}

impl Varredura {
    /// Pela reta dos pontos `(segundos, linha absoluta)`. Devolve também o desvio (ms).
    pub fn medida(pontos: &[(f64, f64)], vtotal: f64) -> Option<(Self, f64)> {
        let (a, b, desvio) = reta(pontos)?;
        Some((Self { linha_em_zero: a, linhas_por_s: b, vtotal }, desvio / b * 1000.0))
    }

    /// Quadros por segundo da TV no relógio do PC.
    pub fn hz(&self) -> f64 {
        self.linhas_por_s / self.vtotal
    }

    /// Instante (s) em que a TV começa a varrer o quadro `quadro` (linha 0).
    pub fn inicio_do_quadro(&self, quadro: f64) -> f64 {
        (quadro * self.vtotal - self.linha_em_zero) / self.linhas_por_s
    }

    /// Primeiro quadro da TV que começa a partir do instante `t` (s).
    pub fn proximo_quadro(&self, t: f64) -> f64 {
        ((t * self.linhas_por_s + self.linha_em_zero) / self.vtotal).ceil()
    }
}

/// Velocidade real da TV a partir das respostas do MiSTer: reta (tempo × posição da varredura)
/// pelos pontos `(segundos, linha absoluta)`. Devolve quadros por segundo e o desvio dos pontos em
/// torno da reta (ms), que mostra a precisão da medida.
pub fn velocidade_medida(pontos: &[(f64, f64)], vtotal: f64) -> Option<(f64, f64)> {
    Varredura::medida(pontos, vtotal).map(|(v, desvio)| (v.hz(), desvio))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varredura_diz_quando_cada_quadro_comeca() {
        // 262 linhas a 60 Hz; no instante 0 a TV estava na linha 131 do quadro 0.
        let pontos: Vec<(f64, f64)> = (0..100).map(|i| (f64::from(i) * 0.01, 131.0 + f64::from(i) * 0.01 * 60.0 * 262.0)).collect();
        let (v, desvio) = Varredura::medida(&pontos, 262.0).unwrap();
        assert!((v.hz() - 60.0).abs() < 1e-9 && desvio < 1e-9);
        // O quadro 1 começa meio quadro depois do instante 0.
        assert!((v.inicio_do_quadro(1.0) - 0.5 / 60.0).abs() < 1e-12);
        assert_eq!(v.proximo_quadro(0.0), 1.0);
        assert_eq!(v.proximo_quadro(0.5 / 60.0 + 1e-6), 2.0);
    }

    #[test]
    fn mede_a_velocidade_pela_varredura() {
        // 262 linhas por quadro a 59,998 Hz, com os pontos a cada 16,7 ms.
        let hz = 59.998;
        let pontos: Vec<(f64, f64)> = (0..600).map(|i| (f64::from(i) * 0.0167, f64::from(i) * 0.0167 * hz * 262.0)).collect();
        let (medida, desvio) = velocidade_medida(&pontos, 262.0).unwrap();
        assert!((medida - hz).abs() < 1e-9, "{medida}");
        assert!(desvio < 1e-6);
    }

    #[test]
    fn modo_240p_da_tv_de_tubo() {
        let m = Modo::crt_15khz(320, 240, 60.0);
        assert_eq!((m.hactive, m.hbegin, m.hend, m.htotal), (320, 336, 367, 426));
        assert_eq!((m.vactive, m.vbegin, m.vend, m.vtotal), (240, 244, 247, 262));
        assert!((m.hz() - 60.0).abs() < 1e-9);
        // 15,7 kHz: dentro do que a TV de tubo aceita.
        let khz = 1.0 / m.linha().as_secs_f64() / 1000.0;
        assert!((15.5..16.0).contains(&khz), "{khz}");
        // Taxa que a TV não mostra (a das listras): vira 60 Hz.
        assert!((Modo::crt_15khz(320, 240, 72.0).hz() - 60.0).abs() < 1e-9);
    }

    #[test]
    fn comando_do_modo_tem_26_bytes_no_formato_do_mister() {
        let c = Modo::crt_15khz(320, 240, 60.0).comando();
        assert_eq!(c[0], CMD_SWITCHRES);
        assert_eq!(u16::from_le_bytes([c[9], c[10]]), 320);
        assert_eq!(u16::from_le_bytes([c[23], c[24]]), 262);
    }

    /// Precisão da velocidade da TV: pede 4 velocidades e mede a real de cada uma pelas respostas
    /// do MiSTer (~40 s de tela preta, sem jogo):
    /// `SHMUPX_TESTE_MISTER=<ip> cargo test --lib -- --ignored mede_a_velocidade_da_tv --nocapture`.
    #[test]
    #[ignore = "liga o core Groovy na TV do MiSTer"]
    fn mede_a_velocidade_da_tv() {
        let host = std::env::var("SHMUPX_TESTE_MISTER").expect("SHMUPX_TESTE_MISTER");
        tauri::async_runtime::block_on(crate::steam::mister_ssh::abrir_groovy(&host, "root", "1")).expect("core Groovy aberto");
        let groovy = Groovy::conectar(&host).expect("conexão com o Groovy");
        let preto = vec![0u8; 320 * 240 * 3];
        let mut numero = 0u32;
        for pedida in [60.0, 59.998, 59.990, 60.010] {
            let modo = Modo::crt_15khz(320, 240, pedida);
            groovy.modo(&modo).expect("modo");
            let vtotal = f64::from(modo.vtotal);
            let inicio = Instant::now();
            let mut pontos = Vec::new();
            // Um quadro preto a cada 1/60 s; cada resposta dá a posição da varredura.
            while inicio.elapsed() < Duration::from_secs(10) {
                numero += 1;
                let alvo = inicio + Duration::from_secs_f64(f64::from(pontos.len() as u32 + 1) / 60.0);
                if let Some(espera) = alvo.checked_duration_since(Instant::now()) {
                    std::thread::sleep(espera);
                }
                let _ = groovy.quadro(numero, 0, &preto);
                if let Some(s) = groovy.status(Duration::from_millis(10)) {
                    let quando = inicio.elapsed().as_secs_f64();
                    numero = numero.max(s.quadro_tv + 1);
                    // O primeiro segundo fica de fora (a TV acabou de mudar de modo).
                    if quando > 1.0 {
                        pontos.push((quando, f64::from(s.quadro_tv) * vtotal + f64::from(s.linha_tv)));
                    }
                }
            }
            let (medida, desvio) = velocidade_medida(&pontos, vtotal).expect("respostas");
            let ppm = (medida / pedida - 1.0) * 1e6;
            println!(
                "pedida {pedida:.4} Hz: medida {medida:.5} Hz ({ppm:+.0} ppm, a fase anda {:.2} ms por minuto); desvio das respostas {desvio:.3} ms; {} respostas",
                (medida / pedida - 1.0).abs() * 60_000.0,
                pontos.len()
            );
        }
        drop(groovy);
        tauri::async_runtime::block_on(crate::steam::mister_ssh::sair_do_groovy(&host, "root", "1")).expect("menu do MiSTer");
    }

    /// Mede a velocidade real da TV por `segundos`, mandando um quadro preto a cada 1/60 s. Devolve
    /// a velocidade, o desvio das respostas e a primeira resposta (com quanto tempo depois de `desde`).
    fn medir_velocidade(groovy: &Groovy, modo: &Modo, segundos: f64, numero: &mut u32, desde: Instant) -> (f64, f64, Option<(Status, f64)>) {
        let preto = vec![0u8; 320 * 240 * 3];
        let vtotal = f64::from(modo.vtotal);
        let inicio = Instant::now();
        let (mut pontos, mut primeira, mut enviados) = (Vec::new(), None, 0u32);
        while inicio.elapsed().as_secs_f64() < segundos {
            enviados += 1;
            if let Some(espera) = (inicio + Duration::from_secs_f64(f64::from(enviados) / 60.0)).checked_duration_since(Instant::now()) {
                std::thread::sleep(espera);
            }
            *numero += 1;
            let _ = groovy.quadro(*numero, 0, &preto);
            if let Some(s) = groovy.status(Duration::from_millis(10)) {
                *numero = (*numero).max(s.quadro_tv + 1);
                primeira.get_or_insert((s, desde.elapsed().as_secs_f64() * 1000.0));
                let quando = inicio.elapsed().as_secs_f64();
                if quando > 1.0 {
                    pontos.push((quando, f64::from(s.quadro_tv) * vtotal + f64::from(s.linha_tv)));
                }
            }
        }
        let (hz, desvio) = velocidade_medida(&pontos, vtotal).unwrap_or((f64::NAN, f64::NAN));
        (hz, desvio, primeira)
    }

    /// A velocidade fina (a fração `K` do PLL) só vale ao abrir a conexão? E abrir recomeça a
    /// varredura? Fecha e reabre a conexão para cada velocidade (~60 s de tela preta, sem jogo):
    /// `SHMUPX_TESTE_MISTER=<ip> cargo test --lib -- --ignored velocidade_ao_reconectar --nocapture`.
    #[test]
    #[ignore = "liga o core Groovy na TV do MiSTer"]
    fn velocidade_ao_reconectar() {
        let host = std::env::var("SHMUPX_TESTE_MISTER").expect("SHMUPX_TESTE_MISTER");
        tauri::async_runtime::block_on(crate::steam::mister_ssh::abrir_groovy(&host, "root", "1")).expect("core Groovy aberto");
        let mut numero = 0u32;
        let mut primeira_hz = None;
        for pedida in [60.0, 60.010, 59.990, 60.0] {
            std::thread::sleep(Duration::from_millis(1500));
            let aberta = Instant::now();
            let groovy = Groovy::conectar(&host).expect("conexão com o Groovy");
            let modo = Modo::crt_15khz(320, 240, pedida);
            groovy.modo(&modo).expect("modo");
            numero = 0;
            let (hz, desvio, primeira) = medir_velocidade(&groovy, &modo, 12.0, &mut numero, aberta);
            let base: f64 = *primeira_hz.get_or_insert(hz);
            println!(
                "pedida {pedida:.3} Hz: medida {hz:.5} Hz ({:+.0} ppm em relação à primeira; o pedido difere {:+.0} ppm); desvio {desvio:.3} ms; primeira resposta: {:?}",
                (hz / base - 1.0) * 1e6,
                (pedida / 60.0 - 1.0) * 1e6,
                primeira.map(|(s, ms)| format!("quadro {} linha {} a {ms:.1} ms de abrir", s.quadro_tv, s.linha_tv))
            );
            drop(groovy);
        }
        tauri::async_runtime::block_on(crate::steam::mister_ssh::sair_do_groovy(&host, "root", "1")).expect("menu do MiSTer");
    }

    #[test]
    fn le_a_resposta_do_mister() {
        let b = [5, 0, 0, 0, 10, 0, 4, 0, 0, 0, 200, 0, 0b10];
        assert_eq!(Status::ler(&b), Status { quadro_pedido: 5, linha_pedida: 10, quadro_tv: 4, linha_tv: 200, bits: 2 });
    }
}

//! Imagem de um jogo de PC (Steam) na TV ligada no MiSTer (core Groovy, como o nogpu do ShmupX
//! Emulator): captura só a janela do jogo, reduz para a resolução nativa dele e envia ao MiSTer.
//!
//! Este arquivo começa pela medição: a resolução nativa do pixel art (a janela mostra o jogo
//! ampliado) e o ritmo em que os quadros chegam da composição do Windows.

/// Colunas (ou linhas) seguidas iguais em toda a imagem são o mesmo pixel do jogo, ampliado.
/// Devolve o tamanho de cada pixel do jogo, na ordem, ao longo da largura (`horizontal`) ou da
/// altura. `dados`: BGRA sem padding, `l`×`a`.
pub(crate) fn pixels_do_jogo(dados: &[u8], l: usize, a: usize, horizontal: bool) -> Vec<usize> {
    let (n, igual): (usize, Box<dyn Fn(usize) -> bool>) = if horizontal {
        (l, Box::new(move |x: usize| (0..a).all(|y| dados[(y * l + x) * 4..(y * l + x) * 4 + 3] == dados[(y * l + x - 1) * 4..(y * l + x - 1) * 4 + 3])))
    } else {
        (a, Box::new(move |y: usize| dados[y * l * 4..(y + 1) * l * 4].chunks(4).zip(dados[(y - 1) * l * 4..y * l * 4].chunks(4)).all(|(p, q)| p[..3] == q[..3])))
    };
    let mut tamanhos = Vec::new();
    let mut atual = 1;
    for i in 1..n {
        if igual(i) {
            atual += 1;
        } else {
            tamanhos.push(atual);
            atual = 1;
        }
    }
    tamanhos.push(atual);
    tamanhos
}

/// Reduz a imagem BGRA `dados` (`l`×`a`, o jogo ampliado `fator` vezes) para a resolução nativa,
/// sem filtro: pega o pixel do meio de cada bloco `fator`×`fator`, que é o pixel do jogo exato.
/// Saída em BGR, 3 bytes por pixel: a ordem que o core Groovy espera (o GroovyMAME manda os pixels
/// como estão na memória, azul primeiro). `None`: a janela não é o jogo ampliado por esse fator.
pub(crate) fn reduzir(dados: &[u8], l: usize, a: usize, fator: usize, destino: &mut Vec<u8>) -> Option<(usize, usize)> {
    if fator == 0 || l % fator != 0 || a % fator != 0 || dados.len() < l * a * 4 {
        return None;
    }
    let (nl, na) = (l / fator, a / fator);
    destino.clear();
    destino.reserve(nl * na * 3);
    let meio = fator / 2;
    for y in 0..na {
        let linha = &dados[(y * fator + meio) * l * 4..(y * fator + meio + 1) * l * 4];
        for x in 0..nl {
            destino.extend_from_slice(&linha[(x * fator + meio) * 4..(x * fator + meio) * 4 + 3]);
        }
    }
    Some((nl, na))
}

/// Quanto antes de a TV começar a varrer um quadro ele deve chegar da composição do Windows (ms):
/// ~2 ms do envio pela rede, ~1,5 ms da variação do ritmo do jogo e uma sobra.
pub(crate) const FOLGA_ALVO_MS: f64 = 4.5;

/// Ritmo dos quadros do jogo pelos instantes de chegada (s): cada quadro numerado pelo período
/// `nominal` (os que a captura perdeu ficam sem número, sem estragar a conta) e uma reta pelos
/// pontos. Devolve `(t0, periodo)`: o quadro k chega em `t0 + k·periodo`.
pub(crate) fn ritmo_das_chegadas(chegadas: &[f64], nominal: f64) -> Option<(f64, f64)> {
    let primeira = *chegadas.first()?;
    let pontos: Vec<(f64, f64)> = chegadas.iter().map(|t| (((t - primeira) / nominal).round(), *t)).collect();
    let (t0, periodo, _) = crate::steam::groovy::reta(&pontos)?;
    Some((t0, periodo))
}

/// Fase dos quadros do jogo (s, entre 0 e `periodo`): a média circular dos instantes de chegada
/// módulo o período. Não se engana com o compasso da composição do Windows (os quadros chegam em
/// degraus de 8,33 ms a 120 Hz) nem com quadros perdidos: o quadro k chega perto de `fase + k·periodo`.
pub(crate) fn fase_das_chegadas(chegadas: &[f64], periodo: f64) -> Option<f64> {
    if chegadas.is_empty() || periodo <= 0.0 {
        return None;
    }
    let tau = std::f64::consts::TAU;
    let (s, c) = chegadas.iter().fold((0.0, 0.0), |(s, c), t| {
        let angulo = (t / periodo).fract() * tau;
        (s + angulo.sin(), c + angulo.cos())
    });
    Some((s.atan2(c).rem_euclid(tau) / tau) * periodo)
}

/// Instante (s) para reabrir a conexão com a TV, a partir de `agora`, para ela começar cada quadro
/// `folga` s depois de um quadro do jogo chegar. `atraso`: da abertura até a TV começar o quadro 0
/// (medido na abertura anterior, igual em todas); `periodo`: dos quadros do jogo (`t0`: um deles).
pub(crate) fn hora_de_reabrir(agora: f64, t0: f64, periodo: f64, folga: f64, atraso: f64) -> f64 {
    // A TV começa o quadro 0 em (abertura + atraso); queremos isso em (chegada + folga).
    let k = ((agora - t0 - folga + atraso) / periodo).ceil();
    t0 + k * periodo + folga - atraso
}

/// Trava de fase: a TV começa cada quadro logo depois de ele chegar. Reenviar o modo de vídeo não
/// recomeça a varredura (medido no MiSTer), então a fase anda acelerando ou freando a TV de leve,
/// dentro do que ela aceita, até alinhar; alinhada, volta à taxa exata.
///
/// `erro`: a folga medida menos `FOLGA_ALVO_MS` (mediana dos últimos quadros, ms). Positivo: a TV
/// começa o quadro tarde demais, acelera; negativo (ou quadro atrasado), freia. `atual`: o ajuste
/// em uso. Devolve o ajuste da taxa da TV (0,01 = 1% mais rápida).
pub(crate) fn ajuste_da_fase(erro: f64, atual: f64) -> f64 {
    const FORTE: f64 = 0.01;
    const FINO: f64 = 0.003;
    if erro > 4.0 {
        FORTE
    } else if erro < -4.0 {
        -FORTE
    } else if erro > 1.0 {
        FINO
    } else if erro < -1.0 {
        -FINO
    } else if erro.abs() < 0.5 {
        0.0
    } else {
        // Entre 0,5 e 1 ms: segue no mesmo sentido, devagar, até entrar no alvo.
        atual.clamp(-FINO, FINO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ritmo_do_jogo_mesmo_com_quadros_perdidos() {
        // 59,998 quadros/s com ±1 ms de variação e 1 quadro a cada 7 perdido pela captura.
        let periodo = 1.0 / 59.998;
        let chegadas: Vec<f64> = (0..600)
            .filter(|k| k % 7 != 3)
            .map(|k| 0.25 + f64::from(k) * periodo + if k % 2 == 0 { 0.001 } else { -0.001 })
            .collect();
        let (t0, p) = ritmo_das_chegadas(&chegadas, 1.0 / 60.0).unwrap();
        assert!((p / periodo - 1.0).abs() < 5e-6, "{}", (p / periodo - 1.0) * 1e6);
        assert!((t0 - 0.25).abs() < 0.0005, "{t0}");
    }

    #[test]
    fn fase_do_jogo_mesmo_com_os_degraus_da_composicao() {
        // Jogo a 1/60 s com fase 5 ms; cada quadro chega alternando 0 e +2 ms (degraus), um em 9 perdido.
        let periodo = 1.0 / 60.0;
        let chegadas: Vec<f64> = (0..300).filter(|k| k % 9 != 4).map(|k| 0.005 + f64::from(k) * periodo + if k % 2 == 0 { 0.0 } else { 0.002 }).collect();
        let fase = fase_das_chegadas(&chegadas, periodo).unwrap();
        assert!((fase - 0.006).abs() < 0.0002, "{fase}");
        // Perto da virada (fase ~0): a média circular não vira meio período.
        let perto: Vec<f64> = (0..300).map(|k| f64::from(k) * periodo + if k % 2 == 0 { 0.0003 } else { -0.0003 }).collect();
        let fase = fase_das_chegadas(&perto, periodo).unwrap();
        assert!(fase < 0.0005 || fase > periodo - 0.0005, "{fase}");
    }

    #[test]
    fn reabre_na_hora_de_alinhar_a_fase() {
        // Quadros do jogo em 0,1 + k/60; a TV começa o quadro 0 a 5 ms da abertura; folga 4,5 ms.
        let (t0, p, folga, atraso) = (0.1, 1.0 / 60.0, 0.0045, 0.005);
        let t = hora_de_reabrir(2.0, t0, p, folga, atraso);
        assert!(t >= 2.0 && t < 2.0 + p);
        // A TV começa o quadro 0 exatamente `folga` depois de um quadro do jogo chegar.
        let fase = (t + atraso - t0 - folga) / p;
        assert!((fase - fase.round()).abs() < 1e-9);
    }

    #[test]
    fn trava_de_fase_acelera_ou_freia_a_tv() {
        // TV começando o quadro 7,5 ms tarde demais: acelera forte; perto, fino; no alvo, exata.
        assert_eq!(ajuste_da_fase(7.5, 0.0), 0.01);
        assert_eq!(ajuste_da_fase(2.0, 0.01), 0.003);
        assert_eq!(ajuste_da_fase(0.2, 0.003), 0.0);
        // Quadros chegando tarde (folga negativa): freia.
        assert_eq!(ajuste_da_fase(-6.0, 0.0), -0.01);
        assert_eq!(ajuste_da_fase(-2.0, 0.0), -0.003);
        // Entre 0,5 e 1 ms: mantém o sentido em que vinha, devagar.
        assert_eq!(ajuste_da_fase(0.8, 0.01), 0.003);
        assert_eq!(ajuste_da_fase(0.8, 0.0), 0.0);
        assert_eq!(ajuste_da_fase(-0.8, -0.003), -0.003);
    }

    #[test]
    fn reduz_sem_filtro_para_o_pixel_exato() {
        // 2×1 pixels do jogo (vermelho, azul em BGRA) ampliados 3×: 6×3.
        let (l, a) = (6, 3);
        let mut dados = vec![0u8; l * a * 4];
        for y in 0..a {
            for x in 0..l {
                let cor = if x < 3 { [0, 0, 255, 255] } else { [255, 0, 0, 255] };
                dados[(y * l + x) * 4..(y * l + x) * 4 + 4].copy_from_slice(&cor);
            }
        }
        let mut bgr = Vec::new();
        assert_eq!(reduzir(&dados, l, a, 3, &mut bgr), Some((2, 1)));
        // Vermelho e azul em BGR (azul primeiro), como o Groovy espera: amarelo não vira azul.
        assert_eq!(bgr, [0, 0, 255, 255, 0, 0]);
        assert_eq!(reduzir(&dados, l, a, 4, &mut bgr), None, "6 não é múltiplo de 4");
    }

    #[test]
    fn conta_os_pixels_do_jogo_ampliados() {
        // 4 pixels do jogo ampliados 3× na horizontal e 2× na vertical: 12×4.
        let (l, a) = (12, 4);
        let mut dados = vec![0u8; l * a * 4];
        for y in 0..a {
            for x in 0..l {
                let p = &mut dados[(y * l + x) * 4..(y * l + x) * 4 + 4];
                p.copy_from_slice(&[(x / 3 * 60) as u8, (y / 2 * 90) as u8, 7, 255]);
            }
        }
        assert_eq!(pixels_do_jogo(&dados, l, a, true), [3, 3, 3, 3]);
        assert_eq!(pixels_do_jogo(&dados, l, a, false), [2, 2]);
    }
}

#[cfg(all(test, windows))]
mod neste_pc {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
    use windows_capture::frame::Frame;
    use windows_capture::graphics_capture_api::InternalCaptureControl;
    use windows_capture::settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    };
    use windows_capture::window::Window;

    use super::pixels_do_jogo;

    #[derive(Default)]
    struct Medida {
        chegadas: Vec<Instant>,
        quadro: Option<(Vec<u8>, usize, usize)>,
    }

    struct Medidor {
        medida: Arc<Mutex<Medida>>,
        hwnd: isize,
        sem_padding: Vec<u8>,
    }

    impl GraphicsCaptureApiHandler for Medidor {
        type Flags = (Arc<Mutex<Medida>>, isize);
        type Error = Box<dyn std::error::Error + Send + Sync>;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self { medida: ctx.flags.0, hwnd: ctx.flags.1, sem_padding: Vec::new() })
        }

        fn on_frame_arrived(&mut self, frame: &mut Frame, _c: InternalCaptureControl) -> Result<(), Self::Error> {
            let chegada = Instant::now();
            let mut m = self.medida.lock().unwrap();
            m.chegadas.push(chegada);
            // Um quadro do meio da medição, para contar os pixels do jogo.
            if m.chegadas.len() == 90 {
                let buffer = match crate::live::janela::area_interna(self.hwnd, frame.width(), frame.height()) {
                    Some((x0, y0, x1, y1)) => frame.buffer_crop(x0, y0, x1, y1)?,
                    None => frame.buffer()?,
                };
                let (l, a) = (buffer.width() as usize, buffer.height() as usize);
                let dados = buffer.as_nopadding_buffer(&mut self.sem_padding).to_vec();
                m.quadro = Some((dados, l, a));
            }
            Ok(())
        }
    }

    fn resumo(nome: &str, tamanhos: &[usize]) {
        let mut contagem = std::collections::BTreeMap::new();
        for t in tamanhos {
            *contagem.entry(*t).or_insert(0) += 1;
        }
        let curtos: Vec<_> = contagem.iter().filter(|(t, _)| **t <= 12).collect();
        println!("{nome}: {} pixels do jogo; tamanhos (até 12 px): {curtos:?}; maiores: {:?}", tamanhos.len(), contagem.iter().rev().take(3).collect::<Vec<_>>());
    }

    /// Mede o Andro Dunos II aberto: `cargo test --lib -- --ignored mede_o_andro_dunos_ii --nocapture`.
    #[test]
    #[ignore = "precisa do Andro Dunos II aberto"]
    fn mede_o_andro_dunos_ii() {
        let janela = Window::enumerate()
            .unwrap()
            .into_iter()
            .filter(|w| w.process_name().is_ok_and(|n| n.to_lowercase().starts_with("andro dunos")))
            .filter_map(|w| Some((i64::from(w.width().ok()?) * i64::from(w.height().ok()?), w)))
            .max_by_key(|(a, _)| *a)
            .expect("Andro Dunos II aberto")
            .1;
        let hwnd = janela.as_raw_hwnd() as isize;
        println!("janela: {:?} {}x{}", janela.title(), janela.width().unwrap(), janela.height().unwrap());
        // `SHMUPX_TESTE_ESPERA`: segundos até começar (tempo de o jogador voltar ao jogo).
        let espera = std::env::var("SHMUPX_TESTE_ESPERA").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
        std::thread::sleep(Duration::from_secs(espera));
        // `SHMUPX_TESTE_TELAS=1`: todas as telas em múltiplo de 60 durante a medição.
        let _trocas = std::env::var("SHMUPX_TESTE_TELAS").is_ok().then(|| {
            let trocas = crate::steam::monitor::preparar_telas_para_tv();
            std::thread::sleep(Duration::from_millis(2500));
            println!(
                "telas: {:?}; composição do Windows: {:?}",
                crate::steam::monitor::telas(),
                crate::steam::monitor::hz_da_composicao()
            );
            trocas
        });
        let medida = Arc::new(Mutex::new(Medida::default()));
        let controle = Medidor::start_free_threaded(Settings::new(
            janela,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            (medida.clone(), hwnd),
        ))
        .expect("captura");
        let duracao = std::env::var("SHMUPX_TESTE_SEGUNDOS").ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(4);
        std::thread::sleep(Duration::from_secs(duracao));
        let _ = controle.stop();

        let m = medida.lock().unwrap();
        let intervalos: Vec<f64> = m.chegadas.windows(2).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).collect();
        let media = intervalos.iter().sum::<f64>() / intervalos.len().max(1) as f64;
        let mut ordenados = intervalos.clone();
        ordenados.sort_by(f64::total_cmp);
        let p = |q: f64| ordenados.get(((ordenados.len() as f64 - 1.0) * q) as usize).copied().unwrap_or(0.0);
        println!(
            "quadros: {} em {duracao} s ({:.2}/s); intervalo médio {media:.2} ms; p5 {:.2} p50 {:.2} p95 {:.2} máx {:.2}",
            m.chegadas.len(),
            m.chegadas.len() as f64 / duracao as f64,
            p(0.05),
            p(0.5),
            p(0.95),
            p(1.0)
        );
        let (dados, l, a) = m.quadro.as_ref().expect("um quadro");
        println!("área interna capturada: {l}x{a}");
        resumo("largura", &pixels_do_jogo(dados, *l, *a, true));
        resumo("altura", &pixels_do_jogo(dados, *l, *a, false));
    }

    /// Quadro reduzido à espera do envio, com a hora em que chegou da composição do Windows.
    type Vaga = Arc<(Mutex<Option<(Vec<u8>, Instant)>>, std::sync::Condvar)>;

    struct Redutor {
        vaga: Vaga,
        hwnd: isize,
        sem_padding: Vec<u8>,
    }

    impl GraphicsCaptureApiHandler for Redutor {
        type Flags = (Vaga, isize);
        type Error = Box<dyn std::error::Error + Send + Sync>;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self { vaga: ctx.flags.0, hwnd: ctx.flags.1, sem_padding: Vec::new() })
        }

        fn on_frame_arrived(&mut self, frame: &mut Frame, _c: InternalCaptureControl) -> Result<(), Self::Error> {
            let chegada = Instant::now();
            let buffer = match crate::live::janela::area_interna(self.hwnd, frame.width(), frame.height()) {
                Some((x0, y0, x1, y1)) => frame.buffer_crop(x0, y0, x1, y1)?,
                None => frame.buffer()?,
            };
            let (l, a) = (buffer.width() as usize, buffer.height() as usize);
            let dados = buffer.as_nopadding_buffer(&mut self.sem_padding);
            let mut rgb = Vec::new();
            if super::reduzir(dados, l, a, l / 320, &mut rgb) == Some((320, 240)) {
                let (vaga, aviso) = &*self.vaga;
                *vaga.lock().unwrap() = Some((rgb, chegada));
                aviso.notify_one();
            }
            Ok(())
        }
    }

    /// Como o `Redutor`, e guarda a hora de chegada de cada quadro (o ritmo do jogo).
    struct Captador {
        vaga: Vaga,
        chegadas: Arc<Mutex<Vec<Instant>>>,
        hwnd: isize,
        sem_padding: Vec<u8>,
    }

    impl GraphicsCaptureApiHandler for Captador {
        type Flags = (Vaga, Arc<Mutex<Vec<Instant>>>, isize);
        type Error = Box<dyn std::error::Error + Send + Sync>;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self { vaga: ctx.flags.0, chegadas: ctx.flags.1, hwnd: ctx.flags.2, sem_padding: Vec::new() })
        }

        fn on_frame_arrived(&mut self, frame: &mut Frame, _c: InternalCaptureControl) -> Result<(), Self::Error> {
            let chegada = Instant::now();
            self.chegadas.lock().unwrap().push(chegada);
            let buffer = match crate::live::janela::area_interna(self.hwnd, frame.width(), frame.height()) {
                Some((x0, y0, x1, y1)) => frame.buffer_crop(x0, y0, x1, y1)?,
                None => frame.buffer()?,
            };
            let (l, a) = (buffer.width() as usize, buffer.height() as usize);
            let dados = buffer.as_nopadding_buffer(&mut self.sem_padding);
            let mut bgr = Vec::new();
            if super::reduzir(dados, l, a, l / 320, &mut bgr) == Some((320, 240)) {
                let (vaga, aviso) = &*self.vaga;
                *vaga.lock().unwrap() = Some((bgr, chegada));
                aviso.notify_one();
            }
            Ok(())
        }
    }

    /// Pontos `(s desde origem, linha absoluta)` da varredura da TV por `segundos`, mandando um
    /// quadro preto a cada 1/60 s (cada resposta do MiSTer dá a posição).
    fn varrer(groovy: &crate::steam::groovy::Groovy, modo: &crate::steam::groovy::Modo, segundos: f64, origem: Instant) -> Vec<(f64, f64)> {
        let preto = vec![0u8; 320 * 240 * 3];
        let vtotal = f64::from(modo.vtotal);
        let inicio = Instant::now();
        let (mut pontos, mut numero, mut enviados) = (Vec::new(), 0u32, 0u32);
        while inicio.elapsed().as_secs_f64() < segundos {
            enviados += 1;
            if let Some(espera) = (inicio + Duration::from_secs_f64(f64::from(enviados) / 60.0)).checked_duration_since(Instant::now()) {
                std::thread::sleep(espera);
            }
            numero += 1;
            let _ = groovy.quadro(numero, 0, &preto);
            if let Some(s) = groovy.status(Duration::from_millis(10)) {
                numero = numero.max(s.quadro_tv + 1);
                // Os primeiros 0,5 s ficam de fora (a TV acabou de abrir).
                if inicio.elapsed().as_secs_f64() > 0.5 {
                    pontos.push((origem.elapsed().as_secs_f64(), f64::from(s.quadro_tv) * vtotal + f64::from(s.linha_tv)));
                }
            }
        }
        pontos
    }

    /// Espera até o instante `t` (s desde `origem`) com precisão de microssegundos.
    fn esperar_ate(origem: Instant, t: f64) {
        let alvo = origem + Duration::from_secs_f64(t);
        if let Some(longe) = alvo.checked_duration_since(Instant::now() + Duration::from_millis(3)) {
            std::thread::sleep(longe);
        }
        while Instant::now() < alvo {
            std::hint::spin_loop();
        }
    }

    /// Envia o Andro Dunos II à TV com a velocidade calibrada e a fase alinhada uma vez, no preto,
    /// antes de o jogo aparecer; durante o jogo, nenhum ajuste (só medida):
    /// `SHMUPX_TESTE_MISTER=<ip> SHMUPX_TESTE_SEGUNDOS=180 cargo test --lib -- --ignored envia_com_fase_alinhada --nocapture`.
    #[test]
    #[ignore = "precisa do Andro Dunos II aberto e do MiSTer na rede (liga o core Groovy na TV)"]
    fn envia_com_fase_alinhada() {
        use crate::steam::groovy::{Groovy, Modo, Varredura};
        use crate::steam::monitor;
        let host = std::env::var("SHMUPX_TESTE_MISTER").expect("SHMUPX_TESTE_MISTER");
        let segundos: f64 = std::env::var("SHMUPX_TESTE_SEGUNDOS").ok().and_then(|s| s.parse().ok()).unwrap_or(60.0);
        let alvo = super::FOLGA_ALVO_MS / 1000.0;
        let janela = Window::enumerate()
            .unwrap()
            .into_iter()
            .filter(|w| w.process_name().is_ok_and(|n| n.to_lowercase().starts_with("andro dunos")))
            .filter_map(|w| Some((i64::from(w.width().ok()?) * i64::from(w.height().ok()?), w)))
            .max_by_key(|(a, _)| *a)
            .expect("Andro Dunos II aberto")
            .1;
        let hwnd = janela.as_raw_hwnd() as isize;

        // Telas em múltiplo de 60 (as duas a 120 Hz neste PC), só durante o teste.
        let dispositivo = monitor::monitor_da_janela(hwnd).expect("monitor do jogo");
        let _trocas = monitor::preparar_telas_para_tv();
        std::thread::sleep(Duration::from_millis(2500));
        let hz_tv = monitor::hz_da_tv(monitor::hz_do_monitor(&dispositivo).expect("taxa da tela do jogo"));
        println!("telas: {:?}; TV nominal: {hz_tv:.4} Hz", monitor::telas());

        tauri::async_runtime::block_on(crate::steam::mister_ssh::abrir_groovy(&host, "root", "1")).expect("core Groovy aberto");
        let vaga: Vaga = Arc::new((Mutex::new(None), std::sync::Condvar::new()));
        let chegadas = Arc::new(Mutex::new(Vec::<Instant>::new()));
        let controle = Captador::start_free_threaded(Settings::new(
            janela,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            (vaga.clone(), chegadas.clone(), hwnd),
        ))
        .expect("captura");
        let origem = Instant::now();
        let tempos = |de: f64| -> Vec<f64> {
            chegadas.lock().unwrap().iter().map(|c| c.duration_since(origem).as_secs_f64()).filter(|t| *t >= de).collect()
        };

        // 0. Espera o jogo em 60 quadros/s por 3 s seguidos (sem foco, ele cai para ~49): a
        //    calibração só usa os quadros a partir daí. Até 60 s.
        let estavel = |de: f64| {
            let t = tempos(de);
            let mut intervalos: Vec<f64> = t.windows(2).map(|w| w[1] - w[0]).collect();
            intervalos.sort_by(f64::total_cmp);
            let mediana = intervalos.get(intervalos.len() / 2).copied().unwrap_or(0.0);
            t.len() as f64 >= 3.0 * 57.0 && (mediana * hz_tv - 1.0).abs() < 0.06
        };
        let limite = Instant::now() + Duration::from_secs(60);
        let desde = loop {
            let agora = origem.elapsed().as_secs_f64();
            if agora > 3.0 && estavel(agora - 3.0) {
                break agora - 3.0;
            }
            assert!(Instant::now() < limite, "o jogo não ficou em 60 quadros por segundo (a janela está em foco?)");
            std::thread::sleep(Duration::from_millis(250));
        };
        println!("jogo estável em 60 quadros/s a partir de {desde:.1} s");
        // Ritmo do jogo pelo relógio da composição do Windows (exato, sem os degraus de 8,33 ms dos
        // quadros capturados): um quadro a cada `round(taxa / 60)` atualizações. Fase: média
        // circular das chegadas dos últimos 3 s.
        let composicao = monitor::periodo_da_composicao().expect("período da composição");
        let periodo_jogo = composicao * (1.0 / composicao / 60.0).round().max(1.0);
        println!("composição {:.5} Hz; jogo {:.5} Hz", 1.0 / composicao, 1.0 / periodo_jogo);
        let ritmo = || {
            let agora = origem.elapsed().as_secs_f64();
            let fase = super::fase_das_chegadas(&tempos(desde.max(agora - 3.0)), periodo_jogo).expect("fase do jogo");
            (fase, periodo_jogo)
        };

        // 1. Medida, no preto: a velocidade real da TV e o atraso da abertura até o quadro 0.
        let aberta = origem.elapsed().as_secs_f64();
        let medida = Groovy::conectar(&host).expect("conexão com o Groovy");
        let modo1 = Modo::crt_15khz(320, 240, hz_tv);
        medida.modo(&modo1).expect("modo");
        let (v1, desvio1) = Varredura::medida(&varrer(&medida, &modo1, 8.0, origem), f64::from(modo1.vtotal)).expect("varredura");
        let mut atraso = v1.inicio_do_quadro(0.0) - aberta;
        let (_, periodo) = ritmo();
        // A TV real anda `fator` × a pedida (relógios do PC e do MiSTer); pede o que dá o ritmo do jogo.
        let fator = v1.hz() / modo1.hz();
        let pedida = 1.0 / periodo / fator;
        println!(
            "medida: TV {:.5} Hz real para {:.5} pedida ({:+.0} ppm); jogo {:.5} Hz; desvio {desvio1:.3} ms; atraso da abertura ao quadro 0: {:.2} ms; nova pedida {pedida:.5} Hz",
            v1.hz(),
            modo1.hz(),
            (fator - 1.0) * 1e6,
            1.0 / periodo,
            atraso * 1000.0
        );
        drop(medida);

        // 2. Reabre na hora que alinha a fase e confere (até 3 vezes, ainda no preto).
        let modo = Modo::crt_15khz(320, 240, pedida);
        let vtotal = f64::from(modo.vtotal);
        let mut conexao: Option<(Groovy, Varredura)> = None;
        for tentativa in 1..=3 {
            std::thread::sleep(Duration::from_millis(1500));
            let (t0, periodo) = ritmo();
            let quando = super::hora_de_reabrir(origem.elapsed().as_secs_f64() + 0.05, t0, periodo, alvo, atraso);
            esperar_ate(origem, quando);
            let aberta = origem.elapsed().as_secs_f64();
            let groovy = Groovy::conectar(&host).expect("conexão com o Groovy");
            groovy.modo(&modo).expect("modo");
            let (v, desvio) = Varredura::medida(&varrer(&groovy, &modo, 3.0, origem), vtotal).expect("varredura");
            atraso = v.inicio_do_quadro(0.0) - aberta;
            // Onde um quadro da TV começa em relação aos quadros do jogo (+: depois do alvo).
            let (t0, periodo) = ritmo();
            let inicio = v.inicio_do_quadro(v.proximo_quadro(origem.elapsed().as_secs_f64()));
            let fase = (inicio - t0 - alvo) / periodo;
            let erro = (fase - fase.round()) * periodo * 1000.0;
            println!(
                "abertura {tentativa}: {:.3} ms da hora marcada; atraso ao quadro 0 {:.2} ms; TV {:.5} Hz (jogo {:.5}); desvio {desvio:.3} ms; fase {erro:+.2} ms do alvo",
                (aberta - quando) * 1000.0,
                atraso * 1000.0,
                v.hz(),
                1.0 / periodo
            );
            let alinhada = erro.abs() <= 1.0;
            conexao = Some((groovy, v));
            if alinhada {
                break;
            }
        }
        let (groovy, mut tv) = conexao.expect("conexão");

        // 3. O jogo na TV, sem nenhum ajuste.
        let linha = 1.0 / tv.linhas_por_s;
        let (mut folgas, mut atrasados, mut descartados, mut pretos) = (Vec::new(), 0, 0, 0);
        // A cada 30 s: a folga mediana e os atrasados do trecho (a fase parada fica igual).
        let (mut trecho, mut atrasados_trecho, mut proximo_relatorio) = (Vec::new(), 0, Instant::now() + Duration::from_secs(30));
        let mut respostas: Vec<(f64, f64)> = Vec::new();
        let mut ultimo = 0.0_f64;
        let fim = Instant::now() + Duration::from_secs_f64(segundos);
        while Instant::now() < fim {
            let (bgr, chegada) = {
                let (lugar, aviso) = &*vaga;
                let mut v = aviso.wait_timeout_while(lugar.lock().unwrap(), Duration::from_millis(100), |v| v.is_none()).unwrap().0;
                match v.take() {
                    Some(q) => q,
                    None => continue,
                }
            };
            let t = chegada.duration_since(origem).as_secs_f64();
            if bgr.iter().all(|c| *c < 24) {
                pretos += 1;
            }
            // O quadro da TV que começa logo depois de o quadro do jogo chegar.
            let quadro = tv.proximo_quadro(t);
            if quadro <= ultimo {
                descartados += 1;
                continue;
            }
            ultimo = quadro;
            groovy.quadro(quadro as u32, 0, &bgr).expect("quadro");
            if let Some(s) = groovy.status(Duration::from_millis(8)) {
                let agora = origem.elapsed().as_secs_f64();
                respostas.push((agora, f64::from(s.quadro_tv) * vtotal + f64::from(s.linha_tv)));
                let linhas = (i64::from(s.quadro_pedido) - i64::from(s.quadro_tv)) as f64 * vtotal - f64::from(s.linha_tv);
                let folga = (agora - t) * 1000.0 + linhas * linha * 1000.0;
                if s.quadro_tv >= s.quadro_pedido {
                    atrasados += 1;
                    atrasados_trecho += 1;
                } else {
                    folgas.push(folga);
                    trecho.push(folga);
                }
                if Instant::now() >= proximo_relatorio {
                    trecho.sort_by(f64::total_cmp);
                    println!(
                        "aos {:.0} s: folga mediana {:.2} ms, atrasados no trecho {atrasados_trecho}",
                        agora - desde,
                        trecho.get(trecho.len() / 2).copied().unwrap_or(f64::NAN)
                    );
                    trecho.clear();
                    atrasados_trecho = 0;
                    proximo_relatorio += Duration::from_secs(30);
                }
                // A conta de qual quadro da TV vem a seguir acompanha a varredura medida.
                if respostas.len() % 120 == 0 {
                    let recentes = &respostas[respostas.len().saturating_sub(1200)..];
                    if let Some((v, _)) = Varredura::medida(recentes, vtotal) {
                        tv = v;
                    }
                }
            }
        }
        let _ = controle.stop();
        drop(groovy);
        tauri::async_runtime::block_on(crate::steam::mister_ssh::sair_do_groovy(&host, "root", "1")).expect("menu do MiSTer");

        // O ritmo real do jogo nos minutos todos, para conferir o relógio da composição.
        let (_, periodo_real) = super::ritmo_das_chegadas(&tempos(desde), periodo_jogo).expect("ritmo real");
        println!(
            "jogo: {:.5} Hz pela composição, {:.5} Hz real ({:+.1} ppm); TV {:.5} Hz ({:+.1} ppm do jogo real: a fase anda {:.2} ms por minuto)",
            1.0 / periodo_jogo,
            1.0 / periodo_real,
            (periodo_jogo / periodo_real - 1.0) * 1e6,
            tv.hz(),
            (tv.hz() * periodo_real - 1.0) * 1e6,
            (tv.hz() * periodo_real - 1.0) * 60_000.0
        );
        percentis("da composição do Windows até a TV começar a varrer", &mut folgas);
        println!("quadros atrasados: {atrasados}; descartados (dois no mesmo quadro da TV): {descartados}; quadros pretos do jogo: {pretos}");
    }

    fn percentis(nome: &str, valores: &mut [f64]) {
        valores.sort_by(f64::total_cmp);
        let p = |q: f64| valores.get(((valores.len() as f64 - 1.0) * q) as usize).copied().unwrap_or(f64::NAN);
        println!("{nome}: mín {:.2} p50 {:.2} p95 {:.2} máx {:.2} ms ({} quadros)", p(0.0), p(0.5), p(0.95), p(1.0), valores.len());
    }

    /// Envia o Andro Dunos II aberto à TV do MiSTer por 10 s e mede o atraso do envio:
    /// `SHMUPX_TESTE_MISTER=<ip> cargo test --lib -- --ignored envia_o_andro_dunos_ii --nocapture`.
    /// Atraso = do quadro sair da composição do Windows até a TV começar a varrê-lo.
    #[test]
    #[ignore = "precisa do Andro Dunos II aberto e do MiSTer na rede (liga o core Groovy na TV)"]
    fn envia_o_andro_dunos_ii_ao_mister() {
        use crate::steam::groovy::{Groovy, Modo};
        use crate::steam::monitor;
        let host = std::env::var("SHMUPX_TESTE_MISTER").expect("SHMUPX_TESTE_MISTER");
        let janela = Window::enumerate()
            .unwrap()
            .into_iter()
            .filter(|w| w.process_name().is_ok_and(|n| n.to_lowercase().starts_with("andro dunos")))
            .filter_map(|w| Some((i64::from(w.width().ok()?) * i64::from(w.height().ok()?), w)))
            .max_by_key(|(a, _)| *a)
            .expect("Andro Dunos II aberto")
            .1;
        let hwnd = janela.as_raw_hwnd() as isize;

        // Todas as telas em múltiplo de 60 (a do jogo a 120 Hz neste PC), só durante o teste.
        let dispositivo = monitor::monitor_da_janela(hwnd).expect("monitor do jogo");
        let _trocas = monitor::preparar_telas_para_tv();
        std::thread::sleep(Duration::from_millis(2500));
        let hz_pc = monitor::hz_do_monitor(&dispositivo).expect("taxa da tela do jogo");
        let hz_tv = monitor::hz_da_tv(hz_pc);
        println!("telas: {:?}; composição do Windows: {:?}; TV: {hz_tv:.4} Hz", monitor::telas(), monitor::hz_da_composicao());

        tauri::async_runtime::block_on(crate::steam::mister_ssh::abrir_groovy(&host, "root", "1")).expect("core Groovy aberto");
        let groovy = Groovy::conectar(&host).expect("conexão com o Groovy");
        let mut modo = Modo::crt_15khz(320, 240, hz_tv);
        groovy.modo(&modo).expect("modo 320x240");
        let mut linha = modo.linha().as_secs_f64();
        let vtotal = f64::from(modo.vtotal);
        // `SHMUPX_TESTE_SEM_TRAVA=1`: sem a trava de fase (para comparar).
        let com_trava = std::env::var("SHMUPX_TESTE_SEM_TRAVA").is_err();
        let mut ajuste = 0.0_f64;
        let mut erros: std::collections::VecDeque<f64> = std::collections::VecDeque::new();
        let mut reenvios = 0;
        let vaga: Vaga = Arc::new((Mutex::new(None), std::sync::Condvar::new()));
        let controle = Redutor::start_free_threaded(Settings::new(
            janela,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            (vaga.clone(), hwnd),
        ))
        .expect("captura");

        // Onde a TV estava na última resposta, e quando.
        let mut tv: Option<(u32, u16, Instant)> = None;
        let mut numero: u32 = 0;
        let (mut ate_a_tv, mut envio, mut atrasados) = (Vec::new(), Vec::new(), 0);
        // Depois dos primeiros 20 s (a trava já alinhou): folga e atrasados.
        let (mut folga_travada, mut atrasados_travada) = (Vec::new(), 0);
        let mut chegadas: Vec<Instant> = Vec::new();
        // `SHMUPX_TESTE_SEGUNDOS`: quanto tempo a imagem fica na TV (padrão 10 s).
        let segundos = std::env::var("SHMUPX_TESTE_SEGUNDOS").ok().and_then(|s| s.parse().ok()).unwrap_or(10);
        let inicio = Instant::now();
        let fim = inicio + Duration::from_secs(segundos);
        while Instant::now() < fim {
            let (rgb, chegada) = {
                let (lugar, aviso) = &*vaga;
                let mut v = aviso.wait_timeout_while(lugar.lock().unwrap(), Duration::from_millis(100), |v| v.is_none()).unwrap().0;
                match v.take() {
                    Some(q) => q,
                    None => continue,
                }
            };
            chegadas.push(chegada);
            // O próximo quadro da TV que ainda não começou (estimado pela última resposta).
            let proximo = match tv {
                Some((quadro, l, quando)) => {
                    let linhas = f64::from(l) + quando.elapsed().as_secs_f64() / linha;
                    quadro + (linhas / vtotal) as u32 + 1
                }
                None => 1,
            };
            numero = proximo.max(numero + 1);
            let antes = Instant::now();
            groovy.quadro(numero, 0, &rgb).expect("quadro");
            envio.push(antes.elapsed().as_secs_f64() * 1000.0);
            if let Some(s) = groovy.status(Duration::from_millis(8)) {
                let agora = Instant::now();
                tv = Some((s.quadro_tv, s.linha_tv, agora));
                let travada = agora - inicio > Duration::from_secs(20);
                // Da chegada do quadro até a TV começar a varrê-lo (negativa: chegou tarde).
                let linhas = (i64::from(s.quadro_pedido) - i64::from(s.quadro_tv)) as f64 * vtotal - f64::from(s.linha_tv);
                let folga = (agora - chegada).as_secs_f64() * 1000.0 + linhas * linha * 1000.0;
                if s.quadro_tv >= s.quadro_pedido {
                    atrasados += 1;
                    if travada {
                        atrasados_travada += 1;
                    }
                } else {
                    ate_a_tv.push(folga);
                    if travada {
                        folga_travada.push(folga);
                    }
                }
                if com_trava {
                    erros.push_back(folga - super::FOLGA_ALVO_MS);
                    if erros.len() > 8 {
                        erros.pop_front();
                    }
                    let mut ordenados: Vec<f64> = erros.iter().copied().collect();
                    ordenados.sort_by(f64::total_cmp);
                    let novo = super::ajuste_da_fase(ordenados[ordenados.len() / 2], ajuste);
                    if novo != ajuste {
                        ajuste = novo;
                        modo = Modo::crt_15khz(320, 240, hz_tv * (1.0 + ajuste));
                        groovy.modo(&modo).expect("ajuste da fase");
                        linha = modo.linha().as_secs_f64();
                        reenvios += 1;
                    }
                }
            }
        }
        let _ = controle.stop();
        drop(groovy);
        tauri::async_runtime::block_on(crate::steam::mister_ssh::sair_do_groovy(&host, "root", "1")).expect("menu do MiSTer");

        println!("TV: {hz_tv:.4} Hz; trava de fase: {com_trava}; ajustes da velocidade da TV: {reenvios}; último ajuste {:+.1}%", ajuste * 100.0);
        let mut intervalos: Vec<f64> = chegadas.windows(2).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).collect();
        percentis("intervalo entre os quadros do jogo", &mut intervalos);
        percentis("envio dos 230 KB", &mut envio);
        percentis("da composição do Windows até a TV começar a varrer (tudo)", &mut ate_a_tv);
        percentis("idem, depois dos primeiros 20 s", &mut folga_travada);
        println!("quadros atrasados: {atrasados} no total; {atrasados_travada} depois dos primeiros 20 s");
    }
}

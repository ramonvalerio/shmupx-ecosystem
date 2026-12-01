//! Partida no PC com a imagem na TV do MiSTer (nogpu, core Groovy): um vigia por jogo aberto.
//!
//! - Saiu do jogo pelo MiSTer (menu do MiSTer, outro core): o core Groovy fecha e o Client fecha o
//!   jogo no PC, como o X da janela. A run, a sala e o PARAR JOGO seguem o fim normal da partida.
//! - O motor fechou (fim do jogo, PARAR JOGO): o MiSTer sai do core Groovy e volta ao menu.
//! - Outro jogo com o jogo aberto (outro Ranked): o jogo novo assume a TV (`assumir`) antes de o
//!   motor anterior fechar; o vigia anterior para sem tirar o MiSTer do Groovy, e a TV passa direto
//!   para o jogo novo (como a troca de jogo no monitor do PC).

use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use super::detector::{fechar_jogo, processo_vivo_real};
use super::mister_ssh::{sair_do_groovy, VigiaGroovy};
use super::sessao_motor;

/// Intervalo entre as conferências do core Groovy.
const INTERVALO: Duration = Duration::from_secs(3);
/// Conferências seguidas com o Groovy fechado antes de fechar o jogo: uma leitura errada não
/// derruba a partida.
const FECHADO_SEGUIDAS: u32 = 2;
/// Prazo para o motor fechar sozinho (comando `sair`) antes de ser encerrado, como no PARAR JOGO.
const PRAZO_PARA_FECHAR: Duration = Duration::from_secs(5);

/// Quem está com a TV do MiSTer.
#[derive(Default)]
struct Tv {
    /// Aumenta a cada jogo que assume a TV.
    vez: u64,
    /// O jogo da vez `vez` tem vigia (o motor dele está aberto).
    vigiada: bool,
}

fn tv() -> MutexGuard<'static, Tv> {
    static TV: OnceLock<Mutex<Tv>> = OnceLock::new();
    crate::util::travar(TV.get_or_init(Default::default))
}

/// Um jogo novo vai para a TV do MiSTer (antes de fechar o motor anterior): o vigia do jogo
/// anterior para sem tirar o MiSTer do Groovy.
pub fn assumir() {
    let mut t = tv();
    t.vez += 1;
    t.vigiada = false;
}

/// Algum jogo aberto está com a TV do MiSTer (a abertura de outro falhou antes de fechá-lo)?
pub fn em_uso() -> bool {
    tv().vigiada
}

/// Vigia a partida `partida` (o id que `emulador::abrir` devolveu) na TV do MiSTer em `host`.
pub fn vigiar(partida: u32, host: String, usuario: Option<String>, senha: Option<String>) {
    let pid = sessao_motor::pid_real(partida).unwrap_or(partida);
    let vez = {
        let mut t = tv();
        t.vigiada = true;
        t.vez
    };
    tauri::async_runtime::spawn(async move {
        let usuario = shmupx_mister_link::usuario_ou_padrao(usuario.as_deref()).to_string();
        let senha = shmupx_mister_link::senha_ou_padrao(senha.as_deref()).to_string();
        let fim = ate_o_motor_fechar(pid, vez, &host, &usuario, &senha).await;
        // Ainda com a TV: o próximo jogo não a assumiu.
        let com_a_tv = {
            let mut t = tv();
            let ainda = t.vez == vez;
            if ainda {
                t.vigiada = false;
            }
            ainda
        };
        if fim == Fim::MotorFechou && com_a_tv {
            if let Err(e) = sair_do_groovy(&host, &usuario, &senha).await {
                log::warn!("nogpu: o MiSTer em {host} não voltou ao menu: {e}");
            }
        }
    });
}

#[derive(Debug, PartialEq)]
enum Fim {
    /// O motor fechou (fim do jogo, PARAR JOGO): o MiSTer volta ao menu.
    MotorFechou,
    /// O jogador saiu do jogo pelo MiSTer e o Client fechou o motor.
    SaiuPeloMister,
    /// Outro jogo assumiu a TV.
    OutroJogo,
}

/// Espera o motor `pid` fechar, conferindo o core Groovy no MiSTer.
async fn ate_o_motor_fechar(pid: u32, vez: u64, host: &str, usuario: &str, senha: &str) -> Fim {
    let mut vigia: Option<VigiaGroovy> = None;
    let mut fechado = 0;
    loop {
        tokio::time::sleep(INTERVALO).await;
        if tv().vez != vez {
            return Fim::OutroJogo;
        }
        if !processo_vivo_real(pid) {
            return Fim::MotorFechou;
        }
        if vigia.is_none() {
            vigia = VigiaGroovy::conectar(host, usuario, senha)
                .await
                .map_err(|e| log::warn!("nogpu: sem conferir o core Groovy em {host}: {e}"))
                .ok();
        }
        let Some(atual) = &vigia else { continue };
        match atual.groovy_aberto().await {
            Ok(true) => fechado = 0,
            Ok(false) => {
                fechado += 1;
                if proximo_passo(fechado) == Passo::FecharJogo && tv().vez == vez && processo_vivo_real(pid) {
                    log::info!("nogpu: o jogador saiu do jogo pelo MiSTer em {host}: fechando o jogo no PC");
                    let partida = sessao_motor::partida_do_motor(pid);
                    let _ = tauri::async_runtime::spawn_blocking(move || fechar_jogo(partida, PRAZO_PARA_FECHAR)).await;
                    return Fim::SaiuPeloMister;
                }
            }
            // A rede oscilou: não fecha o jogo; conecta de novo na próxima conferência.
            Err(e) => {
                log::warn!("nogpu: conferência do core Groovy em {host}: {e}");
                vigia = None;
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum Passo {
    Esperar,
    FecharJogo,
}

/// Com o Groovy fechado em `seguidas` conferências seguidas: fecha o jogo ou confere de novo.
fn proximo_passo(seguidas: u32) -> Passo {
    if seguidas >= FECHADO_SEGUIDAS { Passo::FecharJogo } else { Passo::Esperar }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uma_leitura_so_nao_fecha_o_jogo() {
        assert_eq!(proximo_passo(1), Passo::Esperar);
        assert_eq!(proximo_passo(2), Passo::FecharJogo);
    }

    #[test]
    fn jogo_novo_assume_a_tv() {
        // Jogo aberto na TV: em uso.
        let vez = {
            let mut t = tv();
            t.vigiada = true;
            t.vez
        };
        assert!(em_uso());
        // Outro jogo assume antes de o anterior fechar: o vigia anterior não é mais o da vez.
        assumir();
        assert_ne!(tv().vez, vez);
        assert!(!em_uso(), "a abertura falhou depois de fechar o anterior: o MiSTer pode voltar ao menu");
    }
}

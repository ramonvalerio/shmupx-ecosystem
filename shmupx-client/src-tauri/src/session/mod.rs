//! Bounded context `session`: credencial (ID token do Firebase Auth) do jogador nesta sessão do app.
//! Guardado em Rust (não só no React) porque fluxos autônomos — o timer seguro expirando, a
//! sincronização das runs pendentes — precisam chamar o backend sem depender de um `invoke` vindo do
//! frontend no momento exato em que isso acontece.

pub mod commands;
pub mod eventos;
pub mod mister;
pub mod notificacoes;
pub mod perfil;

use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Default)]
pub struct Session {
    pub token: Option<String>,
}

/// `Mutex` padrão (não `tokio::sync::Mutex`): só protege leituras/escritas síncronas rápidas
/// de dois `Option<String>`, nunca mantido através de um `.await`.
#[derive(Clone, Default)]
pub struct SessionState(pub Arc<Mutex<Session>>);

impl SessionState {
    pub fn snapshot(&self) -> Session {
        crate::util::travar(&self.0).clone()
    }
}

pub use commands::{definir_token_autenticacao, limpar_token_autenticacao};

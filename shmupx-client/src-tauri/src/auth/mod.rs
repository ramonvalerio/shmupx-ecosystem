//! Bounded context `auth`: login Google pelo navegador do sistema (OAuth 2.0 para apps
//! instalados, RFC 8252). O Rust abre o navegador, recebe o código num listener de loopback
//! efêmero, troca o código usando PKCE e devolve o `id_token` do Google ao React, que entra no
//! Firebase Authentication com ele. Nada de formulário de login dentro da WebView.
//!
//! O ID token do Firebase resultante vai para `session::SessionState` (`definir_token_autenticacao`):
//! é ele que o `shmupx-backend` valida (`middleware/firebase.rs`).

pub mod commands;
pub mod oauth;

pub use commands::login_google_desktop;

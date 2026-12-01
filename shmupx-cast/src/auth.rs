//! ID token do Firebase Authentication (só para quem começa uma transmissão): RS256 com uma das
//! chaves públicas vigentes do Google, `aud` = projeto, `iss` = securetoken, `sub` = UID. A mesma
//! verificação do shmupx-backend (`middleware/firebase.rs`), sem o resto do backend.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use tokio::sync::RwLock;

const JWKS_URL: &str = "https://www.googleapis.com/service_accounts/v1/jwk/securetoken@system.gserviceaccount.com";
const CACHE: Duration = Duration::from_secs(3600);
const RENOVAR_NO_MINIMO: Duration = Duration::from_secs(60);

#[derive(Debug, Deserialize)]
struct Claims {
    sub: String,
    iat: u64,
    #[serde(default)]
    email_verified: bool,
    #[serde(default)]
    firebase: ClaimFirebase,
}

#[derive(Debug, Default, Deserialize)]
struct ClaimFirebase {
    #[serde(default)]
    sign_in_provider: String,
}

pub struct Verificador {
    projeto: String,
    http: reqwest::Client,
    chaves: RwLock<Option<(HashMap<String, DecodingKey>, Instant)>>,
}

impl Verificador {
    pub fn new(projeto: String) -> Self {
        Self {
            projeto,
            http: reqwest::Client::builder().timeout(Duration::from_secs(10)).build().expect("cliente HTTP"),
            chaves: RwLock::new(None),
        }
    }

    /// UID do jogador dono do token, ou `None` se o token não vale.
    pub async fn uid(&self, token: &str) -> Option<String> {
        let kid = jsonwebtoken::decode_header(token).ok()?.kid?;
        let chave = self.chave(&kid).await?;
        let mut validacao = Validation::new(Algorithm::RS256);
        validacao.set_audience(&[&self.projeto]);
        validacao.set_issuer(&[format!("https://securetoken.google.com/{}", self.projeto)]);
        validacao.set_required_spec_claims(&["exp", "iat", "aud", "iss", "sub"]);
        let claims = jsonwebtoken::decode::<Claims>(token, &chave, &validacao).ok()?.claims;
        let agora = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        // cadastro por senha só vale com o e-mail confirmado (mesma regra do backend e das Rules)
        if claims.sub.is_empty() || claims.sub.len() > 128 || claims.iat > agora + 60
            || (claims.firebase.sign_in_provider == "password" && !claims.email_verified)
        {
            return None;
        }
        Some(claims.sub)
    }

    async fn chave(&self, kid: &str) -> Option<DecodingKey> {
        // cache válido com o kid: usa; kid desconhecido (o Google rotacionou) baixa de novo, no
        // máximo uma vez por minuto
        {
            let cache = self.chaves.read().await;
            if let Some((chaves, baixadas)) = cache.as_ref() {
                match chaves.get(kid) {
                    Some(chave) if baixadas.elapsed() < CACHE => return Some(chave.clone()),
                    None if baixadas.elapsed() < RENOVAR_NO_MINIMO => return None,
                    _ => {}
                }
            }
        }
        let conjunto: JwkSet = self.http.get(JWKS_URL).send().await.ok()?.json().await.ok()?;
        let chaves: HashMap<String, DecodingKey> = conjunto
            .keys
            .iter()
            .filter_map(|jwk| Some((jwk.common.key_id.clone()?, DecodingKey::from_jwk(jwk).ok()?)))
            .collect();
        let chave = chaves.get(kid).cloned();
        *self.chaves.write().await = Some((chaves, Instant::now()));
        chave
    }
}

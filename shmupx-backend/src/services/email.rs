//! Envio dos avisos por e-mail pelo Amazon SES (API v2, `SendEmail`).
//!
//! Sem chave guardada: as credenciais vêm da mesma role da AWS usada para os segredos
//! (`AWS_SECRETS_ROLE_ARN`, ver `segredos_aws.rs`), renovadas antes de expirar. O remetente é
//! `EMAIL_FROM` (ex.: `ShmupX <noreply@shmupx.com>`, de um domínio verificado no SES; identidade e
//! DNS no shmupx-infra, `envs/backend-prod/ses.tf`). Região em `AWS_SES_REGION` (padrão: a mesma
//! dos segredos, `us-east-1`). Sem essa configuração, nada é enviado e o motivo fica registrado na
//! versão. Cada destinatário recebe o próprio e-mail, sem ver os endereços dos outros.

use std::time::Duration;

use serde_json::json;

use crate::segredos_aws::{cabecalhos_assinados, regiao_do_ambiente, SessaoAws};
use crate::services::versoes::Versao;
use crate::services::notificacoes::{textos_da_versao, Destinatario};

pub mod fila;
pub mod painel;

const CAMINHO_ENVIO: &str = "/v2/email/outbound-emails";
/// Tentativas por destinatário quando o SES limita a taxa (HTTP 429) ou falha temporariamente.
const TENTATIVAS: u32 = 4;
const FALHAS_SEGUIDAS: usize = 5;

#[derive(Debug)]
pub struct FalhaNoEnvio {
    pub erro: String,
    pub enviados: usize,
    pub falhas: usize,
}

impl std::fmt::Display for FalhaNoEnvio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({} enviados, {} falhas)", self.erro, self.enviados, self.falhas)
    }
}

pub struct Ses {
    http: reqwest::Client,
    sessao: SessaoAws,
    regiao: String,
    remetente: String,
}

impl Ses {
    /// `None` quando o envio não está configurado (sem `EMAIL_FROM` ou sem a role da AWS).
    pub fn do_ambiente() -> Option<Self> {
        let remetente = std::env::var("EMAIL_FROM").ok().filter(|v| !v.trim().is_empty())?;
        let sessao = SessaoAws::do_ambiente()?;
        let regiao = std::env::var("AWS_SES_REGION")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(regiao_do_ambiente);
        let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().ok()?;
        Some(Self { http, sessao, regiao, remetente })
    }

    /// Envia a todos; devolve quantos foram aceitos pelo SES.
    pub async fn enviar(&self, destinatarios: &[String], assunto: &str, html: &str, texto: &str) -> Result<usize, FalhaNoEnvio> {
        let corpos = destinatarios.iter().map(|para| corpo_do_envio(&self.remetente, para, assunto, html, texto, None));
        self.enviar_todos(corpos).await
    }

    /// Aviso de versão a um jogador, com o próprio link "parar de receber" no rodapé e nos
    /// cabeçalhos `List-Unsubscribe` (botão de descadastro do Gmail/Outlook).
    pub async fn enviar_aviso_de_versao(&self, d: &Destinatario, versao: &Versao) -> Result<(), String> {
        let link = link_de_descadastro(&d.uid, &d.token);
        let (assunto, html, texto) = mensagem_da_versao(versao, &link);
        self.enviar_um(&corpo_do_envio(&self.remetente, &d.email, &assunto, &html, &texto, Some(&link))).await
    }

    /// Mensagem escrita no Lab (menu Email) a um endereço. Com `descadastro`, leva o link
    /// "parar de receber" no rodapé e nos cabeçalhos.
    pub async fn enviar_mensagem(&self, para: &str, assunto: &str, corpo: &str, descadastro: Option<&str>) -> Result<(), String> {
        let (assunto, html, texto) = mensagem_livre(assunto, corpo, descadastro);
        self.enviar_um(&corpo_do_envio(&self.remetente, para, &assunto, &html, &texto, descadastro)).await
    }

    async fn enviar_todos(&self, corpos: impl Iterator<Item = String>) -> Result<usize, FalhaNoEnvio> {
        let (mut enviados, mut falhas, mut seguidas) = (0, 0, 0);
        let mut primeira: Option<String> = None;
        for corpo in corpos {
            match self.enviar_um(&corpo).await {
                Ok(()) => {
                    enviados += 1;
                    seguidas = 0;
                }
                Err(e) => {
                    eprintln!("email: falha num destinatário: {e}");
                    falhas += 1;
                    seguidas += 1;
                    primeira.get_or_insert(e);
                    if seguidas >= FALHAS_SEGUIDAS {
                        break;
                    }
                }
            }
        }
        match primeira {
            None => Ok(enviados),
            Some(erro) => Err(FalhaNoEnvio { erro, enviados, falhas }),
        }
    }

    async fn enviar_um(&self, corpo: &str) -> Result<(), String> {
        let host = format!("email.{}.amazonaws.com", self.regiao);
        let mut espera = Duration::from_millis(500);
        let mut tentativa = 1;
        loop {
            let cred = self.sessao.credenciais().await.map_err(|e| format!("credenciais da AWS: {e}"))?;
            let cabecalhos = cabecalhos_assinados(
                &cred,
                &self.regiao,
                "ses",
                &host,
                CAMINHO_ENVIO,
                "application/json",
                &[],
                corpo,
                chrono::Utc::now(),
            );
            let mut req = self.http.post(format!("https://{host}{CAMINHO_ENVIO}")).body(corpo.to_string());
            for (nome, valor) in cabecalhos {
                req = req.header(nome, valor);
            }
            let resposta = match req.send().await {
                Ok(r) => r,
                Err(e) if e.is_connect() && tentativa < TENTATIVAS => {
                    eprintln!("email: falha de rede com o SES (tentativa {tentativa}): {e}");
                    tokio::time::sleep(espera).await;
                    espera *= 2;
                    tentativa += 1;
                    continue;
                }
                Err(e) => return Err(format!("falha de rede com o SES: {e}")),
            };
            let status = resposta.status();
            if status.is_success() {
                return Ok(());
            }
            let detalhe: String = resposta.text().await.unwrap_or_default().chars().take(300).collect();
            let token_recusado = status == reqwest::StatusCode::FORBIDDEN
                && (detalhe.contains("ExpiredToken") || detalhe.contains("security token"));
            let temporario = status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error() || token_recusado;
            if token_recusado {
                self.sessao.invalidar().await;
            }
            if !temporario || tentativa >= TENTATIVAS {
                return Err(format!("SES respondeu HTTP {status}: {detalhe}"));
            }
            tokio::time::sleep(espera).await;
            espera *= 2;
            tentativa += 1;
        }
    }
}

/// JSON do `SendEmail` (SES v2) para um destinatário. Com `descadastro`, inclui os cabeçalhos
/// `List-Unsubscribe` e `List-Unsubscribe-Post` (RFC 8058, descadastro com um clique).
fn corpo_do_envio(remetente: &str, para: &str, assunto: &str, html: &str, texto: &str, descadastro: Option<&str>) -> String {
    let mut simples = json!({
        "Subject": { "Data": assunto, "Charset": "UTF-8" },
        "Body": {
            "Html": { "Data": html, "Charset": "UTF-8" },
            "Text": { "Data": texto, "Charset": "UTF-8" }
        }
    });
    if let Some(link) = descadastro {
        simples["Headers"] = json!([
            { "Name": "List-Unsubscribe", "Value": format!("<{link}>") },
            { "Name": "List-Unsubscribe-Post", "Value": "List-Unsubscribe=One-Click" }
        ]);
    }
    json!({
        "FromEmailAddress": remetente,
        "Destination": { "ToAddresses": [para] },
        "Content": { "Simple": simples }
    })
    .to_string()
}

/// Endereço público do site, que repassa `/api/*` ao backend (`PUBLIC_SITE_URL`, padrão
/// `https://www.shmupx.com`).
fn site_publico() -> String {
    std::env::var("PUBLIC_SITE_URL")
        .ok()
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "https://www.shmupx.com".to_string())
}

/// Link "parar de receber" de um jogador (ver `routes::notificacoes::descadastro`).
pub fn link_de_descadastro(uid: &str, token: &str) -> String {
    format!("{}/api/email/unsubscribe?u={uid}&t={token}", site_publico())
}

fn escapar(texto: &str) -> String {
    texto.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Assunto, HTML e texto puro do aviso de uma versão (o mesmo conteúdo da notificação do Client),
/// com o link "parar de receber" do jogador no rodapé.
pub fn mensagem_da_versao(versao: &Versao, link_descadastro: &str) -> (String, String, String) {
    let (titulo, resumo) = textos_da_versao(versao);
    let secoes = [
        ("Novidades", &versao.features),
        ("Correções", &versao.fixes),
        ("Mudanças de regra", &versao.rules),
        ("Scripts de validação", &versao.scripts),
    ];
    let mut html = format!(
        "<div style=\"font-family:system-ui,sans-serif;max-width:560px\"><h2>{}</h2><p>{}</p>",
        escapar(&titulo),
        escapar(&resumo)
    );
    let mut texto = format!("{titulo}\n\n{resumo}\n");
    for (nome, itens) in secoes {
        if itens.is_empty() {
            continue;
        }
        html.push_str(&format!("<h3>{}</h3><ul>", escapar(nome)));
        texto.push_str(&format!("\n{nome}:\n"));
        for item in itens.iter() {
            html.push_str(&format!("<li>{}</li>", escapar(item)));
            texto.push_str(&format!("- {item}\n"));
        }
        html.push_str("</ul>");
    }
    let rodape = "Você recebe este aviso porque joga no ShmupX.";
    html.push_str(&format!(
        "<p style=\"color:#777;font-size:12px\">{} <a href=\"{}\" style=\"color:#777\">Não quero mais receber estes e-mails</a>.</p></div>",
        escapar(rodape),
        escapar(link_descadastro)
    ));
    texto.push_str(&format!("\n{rodape}\nPara não receber mais estes e-mails, abra: {link_descadastro}\n"));
    (titulo, html, texto)
}

/// Assunto, HTML e texto puro de uma mensagem escrita à mão: parágrafos separados por linha em
/// branco, quebras de linha mantidas, tudo escapado.
pub fn mensagem_livre(assunto: &str, corpo: &str, link_descadastro: Option<&str>) -> (String, String, String) {
    let corpo = corpo.replace("\r\n", "\n");
    let mut html = String::from("<div style=\"font-family:system-ui,sans-serif;max-width:560px\">");
    for paragrafo in corpo.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        html.push_str(&format!("<p>{}</p>", escapar(paragrafo).replace('\n', "<br>")));
    }
    let mut texto = format!("{}\n", corpo.trim());
    if let Some(link) = link_descadastro {
        html.push_str(&format!(
            "<p style=\"color:#777;font-size:12px\">Você recebe este e-mail porque joga no ShmupX. <a href=\"{}\" style=\"color:#777\">Não quero mais receber estes e-mails</a>.</p>",
            escapar(link)
        ));
        texto.push_str(&format!("\nVocê recebe este e-mail porque joga no ShmupX.\nPara não receber mais, abra: {link}\n"));
    }
    html.push_str("</div>");
    (assunto.to_string(), html, texto)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mensagem_livre_escapa_separa_paragrafos_e_so_poe_rodape_com_link() {
        let (assunto, html, texto) = mensagem_livre("Oi", "Olá <b>você</b>\nlinha 2\n\nSegundo & último", None);
        assert_eq!(assunto, "Oi");
        assert!(html.contains("<p>Olá &lt;b&gt;você&lt;/b&gt;<br>linha 2</p><p>Segundo &amp; último</p>"));
        assert!(!html.contains("Não quero mais"));
        let (_, html, texto_com) = mensagem_livre("Oi", "texto", Some("https://x/u?a=1&b=2"));
        assert!(html.contains("href=\"https://x/u?a=1&amp;b=2\"") && texto_com.contains("https://x/u?a=1&b=2"));
        assert!(texto.starts_with("Olá <b>você</b>"));
    }

    #[test]
    fn mensagem_escapa_o_conteudo_e_tem_as_secoes() {
        let versao = Versao {
            version: "0.2.0".into(),
            title: "Aero <Fighters> 2".into(),
            lead: Some("urgent".into()),
            features: vec!["Sala & ranking".into()],
            scripts: vec!["aero-fighters-2@0.2.0".into()],
            ..Default::default()
        };
        let link = "https://www.shmupx.com/api/email/unsubscribe?u=uid1&t=abc";
        let (assunto, html, texto) = mensagem_da_versao(&versao, link);
        assert_eq!(assunto, "ShmupX Client 0.2.0: Aero <Fighters> 2");
        assert!(html.contains("Aero &lt;Fighters&gt; 2") && html.contains("Sala &amp; ranking"));
        assert!(!html.contains("Correções"), "seção vazia não aparece");
        assert!(texto.contains("Scripts de validação:\n- aero-fighters-2@0.2.0"));
        assert!(html.contains("href=\"https://www.shmupx.com/api/email/unsubscribe?u=uid1&amp;t=abc\""));
        assert!(texto.contains(link));
    }

    #[test]
    fn corpo_do_envio_segue_o_formato_do_ses_v2() {
        let corpo: serde_json::Value =
            serde_json::from_str(&corpo_do_envio("ShmupX <noreply@shmupx.com>", "a@b.com", "Assunto", "<p>oi</p>", "oi", None))
                .unwrap();
        assert_eq!(corpo["FromEmailAddress"], "ShmupX <noreply@shmupx.com>");
        assert_eq!(corpo["Destination"]["ToAddresses"], serde_json::json!(["a@b.com"]));
        assert_eq!(corpo["Content"]["Simple"]["Subject"]["Data"], "Assunto");
        assert_eq!(corpo["Content"]["Simple"]["Body"]["Html"]["Data"], "<p>oi</p>");
        assert_eq!(corpo["Content"]["Simple"]["Body"]["Text"]["Charset"], "UTF-8");
        assert!(corpo["Content"]["Simple"].get("Headers").is_none());
    }

    #[test]
    fn corpo_com_descadastro_tem_os_cabecalhos_de_um_clique() {
        let link = "https://www.shmupx.com/api/email/unsubscribe?u=x&t=y";
        let corpo: serde_json::Value =
            serde_json::from_str(&corpo_do_envio("r", "a@b.com", "s", "h", "t", Some(link))).unwrap();
        let cabecalhos = &corpo["Content"]["Simple"]["Headers"];
        assert_eq!(cabecalhos[0]["Name"], "List-Unsubscribe");
        assert_eq!(cabecalhos[0]["Value"], format!("<{link}>"));
        assert_eq!(cabecalhos[1]["Value"], "List-Unsubscribe=One-Click");
    }
}

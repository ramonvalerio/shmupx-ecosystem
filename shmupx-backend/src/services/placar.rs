//! Ranking público montado a partir das gameplays no Firestore (Spec 002, ADR 005). Lógica pura:
//! recebe as partidas já lidas e devolve as classificações, sem I/O, para ficar simples de testar.
//!
//! - Por jogo (= sala, ADR 006): o maior placar de cada jogador, com a nota normalizada (Z-score
//!   sobre os placares do próprio jogo, `services::ranking`).
//! - Global: soma das notas máximas dos 5 jogos mais jogados de cada jogador (mesma regra da rota
//!   legada em PostgreSQL, `routes::rankings`).

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::services::ranking::{aplicar_penalidade_continue, calcular_nota};

/// Jogos considerados por jogador no Ranking Global (Spec 002).
pub const MAX_JOGOS_GLOBAL: usize = 5;

/// Uma gameplay com resultado, já filtrada pelos estados que contam para o ranking.
#[derive(Debug, Clone, PartialEq)]
pub struct Partida {
    /// Id da gameplay (`gameplays/{run_id}`): liga a partida ao destaque dela no canal oficial.
    pub run_id: String,
    pub jogador: String,
    pub jogo: String,
    pub score: i64,
    pub continues: i32,
    pub vidas_perdidas: Option<i32>,
    /// Rota percorrida (Darius Gaiden: `ABDHLQV`) e bombas usadas, quando o mapa de memória lê.
    pub rota: Option<String>,
    pub bombas_usadas: Option<i32>,
    /// Nave ou personagem escolhida (o rótulo do mapa de memória) e, no Caravan, o tempo vivido em ms.
    pub nave: Option<String>,
    pub sobrevivencia_ms: Option<i32>,
    /// Fase mais longe alcançada (1 = a primeira), nos jogos em que o motor lê a fase.
    pub estagio: Option<i32>,
    /// Loop the stage belongs to (`result.loop`, 1 is the first), for games with loops.
    pub loop_number: Option<i32>,
    /// O jogador zerou o jogo (`result.cleared`).
    pub zerou: bool,
    pub modo: Option<String>,
    pub versao: Option<String>,
    pub origem: Option<String>,
    /// `steam`, `emulator` or `mister`; unknown for runs of older Clients.
    pub platform: Option<String>,
    /// `true` só para gameplays aprovadas; `needs_review` aparece como pendente de revisão.
    pub verificada: bool,
    pub enviada_em: Option<DateTime<Utc>>,
    /// Live do YouTube da partida (`live.watchUrl`), quando o jogador transmitiu a run.
    pub live_url: Option<String>,
    /// The run has a stored controls recording (`replay`), which other players can watch.
    pub has_replay: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EntradaJogo {
    pub posicao: usize,
    pub jogador_id: String,
    pub nome: String,
    pub score: i64,
    pub nota: f64,
    pub continues: i32,
    pub vidas_perdidas: Option<i32>,
    pub rota: Option<String>,
    pub bombas_usadas: Option<i32>,
    pub nave: Option<String>,
    pub sobrevivencia_ms: Option<i32>,
    /// Fase alcançada e se zerou com 1 crédito (a coluna PROGRESSO: 1CC ou Stage N).
    pub estagio: Option<i32>,
    #[serde(rename = "loop")]
    pub loop_number: Option<i32>,
    pub um_credito: bool,
    pub runs: usize,
    pub modo: Option<String>,
    pub versao: Option<String>,
    pub origem: Option<String>,
    #[serde(rename = "plataforma")]
    pub platform: Option<String>,
    pub verificada: bool,
    pub conquistado_em: Option<DateTime<Utc>>,
    /// Gameplay do registro (o melhor placar do jogador): não vai na resposta.
    #[serde(skip)]
    pub run_id: String,
    /// Vídeo da live da run no canal oficial da ShmupX (só quem chegou ao top 3 com live tem; o
    /// registro guarda o vídeo mesmo se cair de posição depois).
    pub youtube_url: Option<String>,
    /// Id of the record's run when it has a recording to watch (`GET /api/replays/{id}`).
    pub replay_run_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct JogoContado {
    pub jogo_id: String,
    pub titulo: String,
    pub nota: f64,
    pub runs: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EntradaGlobal {
    pub posicao: usize,
    pub jogador_id: String,
    pub nome: String,
    pub pontos: f64,
    pub jogos_contados: usize,
    pub runs: usize,
    pub jogos: Vec<JogoContado>,
}

/// Filtro de modo da tela: `highscore` inclui partidas sem modo (Clients antigos); `caravan`
/// junta `caravan-sprint` e `caravan-classic`; os demais comparam o valor exato.
pub fn modo_combina(filtro: Option<&str>, modo: Option<&str>) -> bool {
    match filtro {
        None => true,
        Some("highscore") => matches!(modo, None | Some("highscore")),
        Some("caravan") => modo.is_some_and(|m| m.starts_with("caravan")),
        Some(f) => modo == Some(f),
    }
}

/// A partida entra na tabela do filtro. 1CC não se escolhe ao jogar: a tabela 1CC tem as runs de
/// Hi-Score em que o jogador zerou com 1 crédito (0 continues), além das antigas marcadas `1cc`.
/// Elas continuam também na tabela Hi-Score.
pub fn entra_na_tabela(filtro: Option<&str>, p: &Partida) -> bool {
    match filtro {
        Some("1cc") => p.modo.as_deref() == Some("1cc") || (modo_combina(Some("highscore"), p.modo.as_deref()) && p.zerou && p.continues == 0),
        _ => modo_combina(filtro, p.modo.as_deref()),
    }
}

/// Média e desvio padrão amostral dos placares de cada jogo (como `AVG`/`STDDEV` do SQL).
fn estatisticas(partidas: &[Partida]) -> HashMap<&str, (Option<f64>, Option<f64>)> {
    let mut por_jogo: HashMap<&str, Vec<f64>> = HashMap::new();
    for p in partidas {
        por_jogo.entry(p.jogo.as_str()).or_default().push(p.score as f64);
    }
    por_jogo
        .into_iter()
        .map(|(jogo, scores)| {
            let n = scores.len() as f64;
            let media = scores.iter().sum::<f64>() / n;
            let desvio = (scores.len() > 1)
                .then(|| (scores.iter().map(|s| (s - media).powi(2)).sum::<f64>() / (n - 1.0)).sqrt());
            (jogo, (Some(media), desvio))
        })
        .collect()
}

fn nota_da_partida(p: &Partida, stats: &HashMap<&str, (Option<f64>, Option<f64>)>) -> f64 {
    let (media, desvio) = stats.get(p.jogo.as_str()).copied().unwrap_or((None, None));
    aplicar_penalidade_continue(calcular_nota(p.score, media, desvio), p.continues)
}

fn arredondar(valor: f64) -> f64 {
    (valor * 100.0).round() / 100.0
}

/// O que decide a posição numa tabela: placar, tempo sobrevivido (ms, Caravan), mortes (vidas
/// perdidas), bombas, se zerou com 1 crédito (1CC) e a fase alcançada. Campo não lido (run antiga,
/// jogo sem o dado) fica depois de quem tem o valor.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Marca {
    pub score: i64,
    pub sobrevivencia_ms: Option<i64>,
    pub mortes: Option<i64>,
    pub bombas: Option<i64>,
    pub um_credito: bool,
    pub estagio: Option<i64>,
}

/// Tabela do ranking, cada uma com a sua regra padrão (regras do Lab por evento/jogo virão depois).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tabela {
    HiScore,
    UmCredito,
    Caravan,
}

impl Tabela {
    /// `1cc`, `caravan` (e `caravan-*`); o resto (inclusive sem modo) é Hi-Score.
    pub fn do_modo(modo: Option<&str>) -> Tabela {
        match modo {
            Some("1cc") => Tabela::UmCredito,
            Some(m) if m.starts_with("caravan") => Tabela::Caravan,
            _ => Tabela::HiScore,
        }
    }
}

/// Regras padrão. `Ordering::Less` = `a` na frente de `b`; o último critério (quem registrou a marca
/// primeiro, `enviada_em`) é de quem chama.
/// - Hi-Score: maior placar, depois 1CC na frente, depois a fase mais longe (sem 1CC), menos mortes e
///   menos bombas.
/// - 1CC: maior placar, menos mortes, menos bombas.
/// - Caravan: maior placar (mesmo que tenha morrido antes), mais tempo sobrevivido dentro do limite,
///   menos mortes, menos bombas.
pub fn ordem(tabela: Tabela, a: &Marca, b: &Marca) -> std::cmp::Ordering {
    let menos = |v: Option<i64>| v.unwrap_or(i64::MAX);
    let placar = b.score.cmp(&a.score);
    let parcimonia = menos(a.mortes).cmp(&menos(b.mortes)).then(menos(a.bombas).cmp(&menos(b.bombas)));
    match tabela {
        Tabela::HiScore => {
            let progresso = b.um_credito.cmp(&a.um_credito).then(if a.um_credito { std::cmp::Ordering::Equal } else { b.estagio.cmp(&a.estagio) });
            placar.then(progresso).then(parcimonia)
        }
        Tabela::UmCredito => placar.then(parcimonia),
        Tabela::Caravan => placar.then(b.sobrevivencia_ms.cmp(&a.sobrevivencia_ms)).then(parcimonia),
    }
}

/// A run zerou o jogo com 1 crédito (0 continues), ou é das antigas marcadas `1cc`.
pub fn e_um_credito(modo: Option<&str>, zerou: bool, continues: i64) -> bool {
    modo == Some("1cc") || (zerou && continues == 0)
}

fn marca(p: &Partida) -> Marca {
    Marca {
        score: p.score,
        sobrevivencia_ms: p.sobrevivencia_ms.map(i64::from),
        mortes: p.vidas_perdidas.map(i64::from),
        bombas: p.bombas_usadas.map(i64::from),
        um_credito: e_um_credito(p.modo.as_deref(), p.zerou, p.continues.into()),
        estagio: p.estagio.map(i64::from),
    }
}

/// Qual partida fica na frente na tabela (`ordem`). `Ordering::Less` = `a` na frente de `b`.
pub fn ordem_no_ranking(a: &Partida, b: &Partida, tabela: Tabela) -> std::cmp::Ordering {
    ordem(tabela, &marca(a), &marca(b))
}

/// Classificação de um jogo: o melhor de cada jogador (`ordem`, com a regra da tabela). Empate em
/// todos os critérios: quem chegou primeiro fica na frente, mas a posição é a mesma (1, 2, 2, 4).
pub fn ranking_do_jogo(partidas: &[Partida], jogo: &str, modo: Option<&str>, versao: Option<&str>) -> Vec<EntradaJogo> {
    let tabela = Tabela::do_modo(modo);
    let stats = estatisticas(partidas);
    let mut melhores: HashMap<&str, (&Partida, usize)> = HashMap::new();
    for p in partidas.iter().filter(|p| {
        p.jogo == jogo && entra_na_tabela(modo, p) && versao.is_none_or(|v| p.versao.as_deref() == Some(v))
    }) {
        let atual = melhores.entry(p.jogador.as_str()).or_insert((p, 0));
        atual.1 += 1;
        let melhor = atual.0;
        if ordem_no_ranking(p, melhor, tabela).then(p.enviada_em.cmp(&melhor.enviada_em)).is_lt() {
            atual.0 = p;
        }
    }
    let mut lista: Vec<(&Partida, usize)> = melhores.into_values().collect();
    lista.sort_by(|(a, _), (b, _)| {
        ordem_no_ranking(a, b, tabela).then(a.enviada_em.cmp(&b.enviada_em)).then(a.jogador.cmp(&b.jogador))
    });

    let mut entradas: Vec<EntradaJogo> = Vec::with_capacity(lista.len());
    let mut anterior: Option<&Partida> = None;
    for (indice, (p, runs)) in lista.into_iter().enumerate() {
        let posicao = match (anterior, entradas.last()) {
            (Some(a), Some(e)) if ordem_no_ranking(a, p, tabela).is_eq() => e.posicao,
            _ => indice + 1,
        };
        anterior = Some(p);
        entradas.push(EntradaJogo {
            posicao,
            jogador_id: p.jogador.clone(),
            nome: String::new(),
            score: p.score,
            nota: arredondar(nota_da_partida(p, &stats)),
            continues: p.continues,
            vidas_perdidas: p.vidas_perdidas,
            rota: p.rota.clone(),
            bombas_usadas: p.bombas_usadas,
            nave: p.nave.clone(),
            sobrevivencia_ms: p.sobrevivencia_ms,
            estagio: p.estagio,
            loop_number: p.loop_number,
            um_credito: e_um_credito(p.modo.as_deref(), p.zerou, p.continues.into()),
            runs,
            modo: p.modo.clone(),
            versao: p.versao.clone(),
            origem: p.origem.clone(),
            platform: p.platform.clone(),
            verificada: p.verificada,
            conquistado_em: p.enviada_em,
            run_id: p.run_id.clone(),
            // A live da própria run; a rota pública troca pelo vídeo do canal oficial, se houver.
            youtube_url: p.live_url.clone(),
            replay_run_id: p.has_replay.then(|| p.run_id.clone()),
        });
    }
    entradas
}

/// Ranking Global (Spec 002): por jogador, a nota máxima de cada jogo; entram só os 5 jogos com
/// mais partidas dele (desempate: nota, depois id do jogo), somados.
pub fn ranking_global(partidas: &[Partida]) -> Vec<EntradaGlobal> {
    let stats = estatisticas(partidas);
    // jogador -> jogo -> (nota máxima, partidas)
    let mut por_jogador: HashMap<&str, HashMap<&str, (f64, usize)>> = HashMap::new();
    for p in partidas {
        let nota = nota_da_partida(p, &stats);
        let jogo = por_jogador.entry(p.jogador.as_str()).or_default().entry(p.jogo.as_str()).or_insert((nota, 0));
        jogo.0 = jogo.0.max(nota);
        jogo.1 += 1;
    }

    let mut entradas: Vec<EntradaGlobal> = por_jogador
        .into_iter()
        .map(|(jogador, jogos)| {
            let runs = jogos.values().map(|(_, n)| n).sum();
            let mut jogos: Vec<(&str, f64, usize)> = jogos.into_iter().map(|(j, (nota, n))| (j, nota, n)).collect();
            jogos.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.total_cmp(&a.1)).then(a.0.cmp(b.0)));
            jogos.truncate(MAX_JOGOS_GLOBAL);
            let pontos = arredondar(jogos.iter().map(|(_, nota, _)| nota).sum());
            EntradaGlobal {
                posicao: 0,
                jogador_id: jogador.to_string(),
                nome: String::new(),
                pontos,
                jogos_contados: jogos.len(),
                runs,
                jogos: jogos
                    .into_iter()
                    .map(|(j, nota, n)| JogoContado { jogo_id: j.to_string(), titulo: String::new(), nota: arredondar(nota), runs: n })
                    .collect(),
            }
        })
        .collect();
    entradas.sort_by(|a, b| b.pontos.total_cmp(&a.pontos).then(a.jogador_id.cmp(&b.jogador_id)));
    for indice in 0..entradas.len() {
        entradas[indice].posicao = match indice.checked_sub(1).map(|i| &entradas[i]) {
            Some(anterior) if anterior.pontos == entradas[indice].pontos => anterior.posicao,
            _ => indice + 1,
        };
    }
    entradas
}

#[cfg(test)]
mod tests {
    use super::*;

    fn partida(jogador: &str, jogo: &str, score: i64) -> Partida {
        Partida {
            loop_number: None,
            run_id: format!("{jogador}-{score}"),
            jogador: jogador.into(),
            jogo: jogo.into(),
            score,
            continues: 0,
            vidas_perdidas: None,
            rota: None,
            bombas_usadas: None,
            nave: None,
            sobrevivencia_ms: None,
            estagio: None,
            zerou: false,
            modo: None,
            versao: None,
            origem: Some("pc".into()),
            platform: None,
            verificada: false,
            enviada_em: None,
            live_url: None,
            has_replay: false,
        }
    }

    #[test]
    fn sem_partidas_os_rankings_ficam_vazios() {
        assert!(ranking_do_jogo(&[], "earthion", None, None).is_empty());
        assert!(ranking_global(&[]).is_empty());
    }

    #[test]
    fn caravan_ordena_por_placar_sobrevivencia_mortes_e_bombas() {
        let caravan = |jogador: &str, score: i64, tempo: Option<i32>, vidas: Option<i32>, bombas: Option<i32>| Partida {
            modo: Some("caravan-classic".into()),
            vidas_perdidas: vidas,
            sobrevivencia_ms: tempo,
            bombas_usadas: bombas,
            ..partida(jogador, "j", score)
        };
        let partidas = [
            caravan("ana", 900, Some(300_000), Some(3), Some(0)),
            caravan("bia", 500, Some(300_000), Some(0), Some(0)),
            // Mesmo placar da ana: mais tempo vivido vence, mesmo com mais mortes.
            caravan("caio", 900, Some(222_000), Some(0), Some(0)),
            caravan("dani", 900, Some(300_000), Some(1), Some(2)),
            caravan("edu", 900, Some(300_000), Some(1), Some(0)),
            // Sem tempo lido (run antiga): depois de quem tem o tempo, no mesmo placar.
            caravan("fabi", 900, None, Some(0), Some(0)),
        ];
        let ordem: Vec<String> = ranking_do_jogo(&partidas, "j", Some("caravan"), None).into_iter().map(|e| e.jogador_id).collect();
        // Placar 900: tempo 300s (edu 1 morte/0 bombas, dani 1/2, ana 3 mortes), depois caio (222s), fabi
        // (sem tempo); por fim a bia, de placar menor.
        assert_eq!(ordem, vec!["edu", "dani", "ana", "caio", "fabi", "bia"]);
        // No Hi-Score continua só o placar.
        let hs: Vec<String> = ranking_do_jogo(&partidas.clone().map(|p| Partida { modo: None, ..p }), "j", Some("highscore"), None).into_iter().map(|e| e.jogador_id).collect();
        assert_eq!(hs.last().map(String::as_str), Some("bia"));
    }

    #[test]
    fn hi_score_desempata_por_1cc_fase_mortes_e_bombas() {
        let hs = |jogador: &str, score: i64, zerou: bool, fase: Option<i32>, mortes: Option<i32>, bombas: Option<i32>| Partida {
            zerou,
            estagio: fase,
            vidas_perdidas: mortes,
            bombas_usadas: bombas,
            ..partida(jogador, "j", score)
        };
        let partidas = [
            hs("ana", 900, false, Some(7), Some(0), Some(0)),
            hs("bia", 900, true, Some(7), Some(3), Some(9)),
            hs("caio", 900, false, Some(5), Some(0), Some(0)),
            hs("dani", 900, false, Some(7), Some(1), Some(0)),
            hs("edu", 900, false, Some(7), Some(1), Some(2)),
            hs("fabi", 1000, false, Some(1), Some(9), Some(9)),
        ];
        let ids = |modo| ranking_do_jogo(&partidas, "j", modo, None).into_iter().map(|e| e.jogador_id).collect::<Vec<_>>();
        // Maior placar primeiro; no empate, o 1CC; depois a fase mais longe, menos mortes, menos bombas.
        assert_eq!(ids(Some("highscore")), vec!["fabi", "bia", "ana", "dani", "edu", "caio"]);
        // 1CC: só as runs zeradas com 1 crédito, da mesma fonte (a run da bia não é duplicada).
        assert_eq!(ids(Some("1cc")), vec!["bia"]);
        let r = ranking_do_jogo(&partidas, "j", Some("highscore"), None);
        assert!(r[1].um_credito && !r[0].um_credito);
        assert_eq!(r[5].estagio, Some(5));
    }

    #[test]
    fn um_cc_ordena_por_placar_mortes_e_bombas_e_fica_vazio_sem_clear() {
        let cc = |jogador: &str, score: i64, mortes: i32, bombas: i32| Partida {
            zerou: true,
            vidas_perdidas: Some(mortes),
            bombas_usadas: Some(bombas),
            ..partida(jogador, "j", score)
        };
        let partidas = [cc("ana", 500, 2, 0), cc("bia", 500, 1, 5), cc("caio", 500, 1, 3), cc("dani", 800, 9, 9)];
        let ids: Vec<String> = ranking_do_jogo(&partidas, "j", Some("1cc"), None).into_iter().map(|e| e.jogador_id).collect();
        assert_eq!(ids, vec!["dani", "caio", "bia", "ana"]);
        assert!(ranking_do_jogo(&[partida("eva", "j", 999)], "j", Some("1cc"), None).is_empty());
    }

    #[test]
    fn caravan_empatado_em_tudo_divide_a_posicao_e_o_primeiro_a_registrar_fica_na_frente() {
        use chrono::TimeZone;
        let caravan = |jogador: &str, minuto: u32| Partida {
            modo: Some("caravan-classic".into()),
            vidas_perdidas: Some(0),
            sobrevivencia_ms: Some(300_000),
            bombas_usadas: Some(0),
            enviada_em: Some(Utc.with_ymd_and_hms(2026, 11, 26, 10, minuto, 0).unwrap()),
            live_url: None,
            ..partida(jogador, "j", 500)
        };
        let r = ranking_do_jogo(&[caravan("depois", 9), caravan("antes", 1)], "j", Some("caravan"), None);
        assert_eq!(r.iter().map(|e| (e.jogador_id.as_str(), e.posicao)).collect::<Vec<_>>(), vec![("antes", 1), ("depois", 1)]);
    }

    #[test]
    fn ranking_do_jogo_usa_o_melhor_placar_de_cada_jogador() {
        let partidas = [
            partida("ana", "earthion", 100),
            partida("ana", "earthion", 300),
            partida("bia", "earthion", 200),
            partida("caio", "outro", 999),
        ];
        let r = ranking_do_jogo(&partidas, "earthion", None, None);
        assert_eq!(r.iter().map(|e| (e.jogador_id.as_str(), e.score, e.posicao, e.runs)).collect::<Vec<_>>(),
            vec![("ana", 300, 1, 2), ("bia", 200, 2, 1)]);
    }

    #[test]
    fn empate_no_placar_divide_a_posicao() {
        let partidas = [partida("ana", "j", 500), partida("bia", "j", 500), partida("caio", "j", 100)];
        let posicoes: Vec<usize> = ranking_do_jogo(&partidas, "j", None, None).iter().map(|e| e.posicao).collect();
        assert_eq!(posicoes, vec![1, 1, 3]);
    }

    #[test]
    fn hi_score_zerado_com_1_credito_entra_tambem_no_1cc() {
        let mut zerou = partida("ana", "j", 900);
        zerou.zerou = true;
        let mut zerou_com_continue = partida("bia", "j", 800);
        zerou_com_continue.zerou = true;
        zerou_com_continue.continues = 1;
        let sem_zerar = partida("caio", "j", 950);
        let partidas = [zerou, zerou_com_continue, sem_zerar];
        let ids = |modo| ranking_do_jogo(&partidas, "j", modo, None).into_iter().map(|e| e.jogador_id).collect::<Vec<_>>();
        assert_eq!(ids(Some("1cc")), vec!["ana"]);
        assert_eq!(ids(Some("highscore")), vec!["caio", "ana", "bia"]);
    }

    #[test]
    fn filtro_de_modo_e_versao() {
        let mut um_cc = partida("ana", "j", 50);
        um_cc.modo = Some("1cc".into());
        let mut caravana = partida("bia", "j", 70);
        caravana.modo = Some("caravan-sprint".into());
        let mut versao = partida("caio", "j", 90);
        versao.versao = Some("arcade".into());
        let partidas = [um_cc, caravana, versao, partida("dani", "j", 10)];
        let ids = |modo, v| ranking_do_jogo(&partidas, "j", modo, v).into_iter().map(|e| e.jogador_id).collect::<Vec<_>>();
        assert_eq!(ids(Some("1cc"), None), vec!["ana"]);
        assert_eq!(ids(Some("caravan"), None), vec!["bia"]);
        assert_eq!(ids(Some("highscore"), None), vec!["caio", "dani"]);
        assert_eq!(ids(None, Some("arcade")), vec!["caio"]);
    }

    #[test]
    fn global_soma_so_os_cinco_jogos_mais_jogados() {
        let mut partidas = Vec::new();
        for jogo in ["a", "b", "c", "d", "e", "f"] {
            partidas.push(partida("ana", jogo, 100));
        }
        // "f" é o mais jogado; "a" tem só uma partida e empata em volume com b..e.
        partidas.push(partida("ana", "f", 100));
        let r = ranking_global(&partidas);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].jogos_contados, MAX_JOGOS_GLOBAL);
        assert_eq!(r[0].jogos[0].jogo_id, "f");
        assert_eq!(r[0].runs, 7);
        // Sem variação de placar, cada jogo vale a nota base (5.0).
        assert!((r[0].pontos - 25.0).abs() < 1e-9);
    }

    #[test]
    fn continue_derruba_a_nota_no_global() {
        let mut com_continue = partida("bia", "j", 100);
        com_continue.continues = 1;
        let r = ranking_global(&[partida("ana", "j", 100), com_continue]);
        assert_eq!(r[0].jogador_id, "ana");
        assert!(r[0].pontos > r[1].pontos);
        assert_eq!((r[0].posicao, r[1].posicao), (1, 2));
    }
}

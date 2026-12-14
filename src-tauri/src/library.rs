use rusqlite::{Connection, OptionalExtension, params_from_iter};

use crate::search;
use serde::{Deserialize, Serialize};

/// Separador de pastas nos caminhos gravados em `media.path`, como literal SQL.
#[cfg(windows)]
pub const SEP_SQL: &str = "'\\'";
#[cfg(not(windows))]
pub const SEP_SQL: &str = "'/'";

/// Pasta do arquivo (com o separador final), em SQL. No Windows aceita `\` e `/`.
#[cfg(windows)]
pub const PASTA_SQL: &str = "rtrim(path, replace(replace(path, '/', ''), '\\', ''))";
#[cfg(not(windows))]
pub const PASTA_SQL: &str = "rtrim(path, replace(path, '/', ''))";

#[derive(Serialize, Debug, Clone)]
pub struct MediaRow {
    pub id: i64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub missing: bool,
}

/// Campo pelo qual a lista de músicas é ordenada.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Campo {
    /// Artista do álbum, álbum, disco, faixa, título.
    #[default]
    Artista,
    Titulo,
    Album,
    /// Data em que entrou na biblioteca (mais recentes primeiro).
    Adicionada,
    Duracao,
    /// Ano (mais recentes primeiro).
    Ano,
    /// Escutas que contaram no histórico (mais tocadas primeiro).
    Escutas,
}

/// Ordem da biblioteca: campo e sentido (`invertida` troca o sentido natural do campo).
/// Campos vazios ficam sempre no fim.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ordem {
    pub campo: Campo,
    #[serde(default)]
    pub invertida: bool,
}

impl Ordem {
    fn sql(self) -> String {
        let natural_crescente = matches!(self.campo, Campo::Artista | Campo::Titulo | Campo::Album | Campo::Duracao);
        let d = if natural_crescente != self.invertida { "ASC" } else { "DESC" };
        let artista = "COALESCE(album_artist, artist)";
        let corpo = match self.campo {
            Campo::Artista => format!(
                "{artista} IS NULL, {artista} COLLATE NOCASE {d}, album IS NULL, album COLLATE NOCASE {d},
                 disc_number, track_number, title COLLATE NOCASE, id"
            ),
            Campo::Titulo => format!("title IS NULL, title COLLATE NOCASE {d}, artist COLLATE NOCASE, id"),
            Campo::Album => format!(
                "album IS NULL, album COLLATE NOCASE {d}, {artista} COLLATE NOCASE, disc_number, track_number,
                 title COLLATE NOCASE, id"
            ),
            Campo::Adicionada => format!("added_at {d}, id {d}"),
            Campo::Duracao => format!("duration_ms IS NULL, duration_ms {d}, id"),
            Campo::Ano => format!(
                "year IS NULL, year {d}, {artista} COLLATE NOCASE, album COLLATE NOCASE, disc_number, track_number, id"
            ),
            Campo::Escutas => format!(
                "(SELECT COUNT(*) FROM play_history h WHERE h.media_id = media.id AND h.counted = 1) {d},
                 title COLLATE NOCASE, id"
            ),
        };
        format!("ORDER BY {corpo}")
    }
}

/// Todos os ids de músicas (filtrados pela busca) na ordem da biblioteca: contexto da fila.
pub fn ids_em_ordem(conn: &Connection, busca: &str, ordem: Ordem) -> rusqlite::Result<Vec<i64>> {
    let (cond, termos) = search::filtro(busca);
    let mut stmt = conn.prepare_cached(&format!("SELECT id FROM media WHERE category = 'music' AND {cond} {}", ordem.sql()))?;
    let ids = stmt.query_map(params_from_iter(termos), |r| r.get(0))?;
    ids.collect()
}

/// Quantas músicas a busca encontra (busca vazia: a biblioteca toda).
pub fn contar(conn: &Connection, busca: &str) -> rusqlite::Result<i64> {
    let (cond, termos) = search::filtro(busca);
    conn.prepare_cached(&format!("SELECT COUNT(*) FROM media WHERE category = 'music' AND {cond}"))?
        .query_row(params_from_iter(termos), |r| r.get(0))
}

/// Uma biblioteca (Música, Podcasts, Audiolivros) no seletor: quantos itens, duração somada
/// e algumas músicas para as capas.
#[derive(Debug, Serialize)]
pub struct ResumoBiblioteca {
    pub categoria: &'static str,
    /// Músicas, programas ou livros.
    pub itens: i64,
    pub duracao_ms: i64,
    pub capas: Vec<i64>,
}

pub fn resumo_bibliotecas(conn: &Connection) -> rusqlite::Result<Vec<ResumoBiblioteca>> {
    let duracao = |cat: &str| -> rusqlite::Result<i64> {
        conn.query_row("SELECT COALESCE(SUM(duration_ms), 0) FROM media WHERE category = ?1", [cat], |r| r.get(0))
    };
    let contar = |sql: &str| -> rusqlite::Result<i64> { conn.query_row(sql, [], |r| r.get(0)) };
    let capas = |sql: &str| -> rusqlite::Result<Vec<i64>> {
        let mut stmt = conn.prepare(sql)?;
        let ids = stmt.query_map([], |r| r.get(0))?;
        ids.collect()
    };
    Ok(vec![
        ResumoBiblioteca {
            categoria: "music",
            itens: contar("SELECT COUNT(*) FROM media WHERE category = 'music'")?,
            duracao_ms: duracao("music")?,
            // Uma faixa por álbum, dos que entraram por último.
            capas: capas(
                "SELECT MIN(id) FROM media WHERE category = 'music' AND missing = 0
                 GROUP BY album COLLATE NOCASE ORDER BY MAX(added_at) DESC LIMIT 12",
            )?,
        },
        ResumoBiblioteca {
            categoria: "podcast",
            itens: contar("SELECT COUNT(*) FROM podcast_show")?,
            duracao_ms: duracao("podcast")?,
            capas: capas(
                "SELECT MIN(media_id) FROM podcast_episode WHERE media_id IS NOT NULL
                 GROUP BY show_id ORDER BY MAX(publicado_em) DESC LIMIT 12",
            )?,
        },
        ResumoBiblioteca {
            categoria: "audiobook",
            itens: contar("SELECT COUNT(*) FROM audiolivro")?,
            duracao_ms: duracao("audiobook")?,
            capas: capas(
                "SELECT MIN(id) FROM media WHERE category = 'audiobook' AND missing = 0
                 GROUP BY album COLLATE NOCASE ORDER BY MAX(added_at) DESC LIMIT 12",
            )?,
        },
    ])
}

/// Várias músicas por id, na ordem pedida (ids inexistentes são ignorados).
pub fn obter_varios(conn: &Connection, ids: &[i64]) -> rusqlite::Result<Vec<MediaRow>> {
    let mut stmt = conn.prepare_cached("SELECT id, title, artist, album, duration_ms, missing FROM media WHERE id = ?1")?;
    let mut linhas = Vec::with_capacity(ids.len());
    for &id in ids {
        if let Some(m) = stmt.query_row([id], linha).optional()? {
            linhas.push(m);
        }
    }
    Ok(linhas)
}

/// Uma página da biblioteca (só músicas), em ordem estável para a lista virtualizada.
/// Campos vazios vão para o fim de cada grupo.
pub fn list_media(
    conn: &Connection,
    offset: u32,
    limit: u32,
    busca: &str,
    ordem: Ordem,
) -> rusqlite::Result<Vec<MediaRow>> {
    let (cond, termos) = search::filtro(busca);
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT id, title, artist, album, duration_ms, missing
         FROM media WHERE category = 'music' AND {cond} {} LIMIT ? OFFSET ?",
        ordem.sql()
    ))?;
    use rusqlite::types::Value;
    let valores = termos
        .into_iter()
        .map(Value::Text)
        .chain([Value::Integer(limit.into()), Value::Integer(offset.into())]);
    let rows = stmt.query_map(params_from_iter(valores), linha)?;
    rows.collect()
}

pub(crate) fn linha(r: &rusqlite::Row) -> rusqlite::Result<MediaRow> {
    Ok(MediaRow {
        id: r.get(0)?,
        title: r.get(1)?,
        artist: r.get(2)?,
        album: r.get(3)?,
        duration_ms: r.get(4)?,
        missing: r.get(5)?,
    })
}

/// Música e caminho no disco, ou `None` se o id não existe.
pub fn obter(conn: &Connection, id: i64) -> rusqlite::Result<Option<(MediaRow, String)>> {
    conn.query_row(
        "SELECT id, title, artist, album, duration_ms, missing, path FROM media WHERE id = ?1",
        [id],
        |r| Ok((linha(r)?, r.get::<_, String>(6)?)),
    )
    .optional()
}

/// Marca (ou desmarca) o arquivo como não encontrado. O registro nunca é apagado.
/// Faixas consecutivas do mesmo álbum (para não usar crossfade entre elas): mesmo nome de
/// álbum, sem diferenciar acentos/maiúsculas, e mesmo artista do álbum ou mesma pasta.
pub fn mesmo_album(conn: &Connection, a: i64, b: i64) -> rusqlite::Result<bool> {
    let dados = |id: i64| {
        conn.query_row("SELECT album, album_artist, path FROM media WHERE id = ?1", [id], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?))
        })
    };
    let (album_a, artista_a, path_a) = dados(a)?;
    let (album_b, artista_b, path_b) = dados(b)?;
    let norm = |s: &str| crate::search::normalizar(s.trim());
    let (Some(album_a), Some(album_b)) = (album_a, album_b) else { return Ok(false) };
    if norm(&album_a) != norm(&album_b) {
        return Ok(false);
    }
    let mesma_pasta = std::path::Path::new(&path_a).parent() == std::path::Path::new(&path_b).parent();
    let mesmo_artista = matches!((artista_a, artista_b), (Some(x), Some(y)) if norm(&x) == norm(&y));
    Ok(mesma_pasta || mesmo_artista)
}

pub fn marcar_ausente(conn: &Connection, id: i64, ausente: bool) -> rusqlite::Result<()> {
    conn.execute("UPDATE media SET missing = ?2 WHERE id = ?1", rusqlite::params![id, ausente])?;
    Ok(())
}

/// Exclui da biblioteca: apaga só o registro, nunca o arquivo (seção 5). O histórico fica
/// (com a cópia dos dados e `media_id` nulo); os itens de playlist saem junto. O caminho é
/// lembrado para a importação e o monitoramento não o trazerem de volta.
pub fn excluir(conn: &mut Connection, ids: &[i64]) -> rusqlite::Result<usize> {
    let tx = conn.transaction()?;
    let mut n = 0;
    {
        let mut lembrar = tx.prepare(
            "INSERT OR REPLACE INTO excluded_path (path) SELECT path FROM media WHERE id = ?1",
        )?;
        let mut apagar = tx.prepare("DELETE FROM media WHERE id = ?1")?;
        for &id in ids {
            lembrar.execute([id])?;
            n += apagar.execute([id])?;
        }
    }
    tx.commit()?;
    Ok(n)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn excluir_mantem_historico_e_lembra_o_caminho() {
        let mut conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        conn.execute_batch(
            "INSERT INTO media (id, path, title) VALUES (1, '/a.mp3', 'A'), (2, '/b.mp3', 'B');
             INSERT INTO playlist (id, name) VALUES (9, 'P');
             INSERT INTO playlist_item (playlist_id, media_id, position) VALUES (9, 1, 0), (9, 2, 1);
             INSERT INTO play_history (media_id, title, started_at) VALUES (1, 'A', 0);",
        )
        .unwrap();
        assert_eq!(excluir(&mut conn, &[1]).unwrap(), 1);
        let conta = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(conta("SELECT COUNT(*) FROM media"), 1);
        assert_eq!(conta("SELECT COUNT(*) FROM playlist_item"), 1);
        assert_eq!(conta("SELECT COUNT(*) FROM play_history WHERE media_id IS NULL AND title = 'A'"), 1);
        assert_eq!(conta("SELECT COUNT(*) FROM excluded_path WHERE path = '/a.mp3'"), 1);
    }

    #[test]
    fn pagina_e_ordena() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        conn.execute_batch(
            "INSERT INTO media (path, title, artist, album, track_number) VALUES
             ('/c', 'Sem artista', NULL, NULL, NULL),
             ('/b', 'Faixa 2', 'anirap', 'X', 2),
             ('/a', 'Faixa 1', 'Anirap', 'X', 1),
             ('/d', 'Outra', 'Banda', 'Y', 1);",
        )
        .unwrap();
        let mut conn = conn;
        crate::search::preencher_pendentes(&mut conn).unwrap();
        let achar = |busca: &str| -> Vec<String> {
            list_media(&conn, 0, 10, busca, Ordem::default()).unwrap().into_iter().map(|m| m.title.unwrap()).collect()
        };
        let todas: Vec<_> = list_media(&conn, 0, 10, "", Ordem::default()).unwrap().into_iter().map(|m| m.title.unwrap()).collect();
        assert_eq!(todas, ["Faixa 1", "Faixa 2", "Outra", "Sem artista"]);
        let pag: Vec<_> = list_media(&conn, 1, 2, "", Ordem::default()).unwrap().into_iter().map(|m| m.title.unwrap()).collect();
        assert_eq!(pag, ["Faixa 2", "Outra"]);
        let ids = ids_em_ordem(&conn, "", Ordem::default()).unwrap();
        let titulos: Vec<_> = obter_varios(&conn, &ids).unwrap().into_iter().map(|m| m.title.unwrap()).collect();
        assert_eq!(titulos, todas);

        // Busca: trecho, sem acento/caixa, várias palavras em campos diferentes.
        assert_eq!(achar("ani"), ["Faixa 1", "Faixa 2"]);
        assert_eq!(achar("BANDA"), ["Outra"]);
        assert_eq!(achar("anirap 2"), ["Faixa 2"]);
        assert_eq!(achar("sem artista"), ["Sem artista"]);
        assert!(achar("inexistente").is_empty());
        assert_eq!(contar(&conn, "ani").unwrap(), 2);
        assert_eq!(contar(&conn, "").unwrap(), 4);
        assert_eq!(ids_em_ordem(&conn, "banda", Ordem::default()).unwrap().len(), 1);
    }

    #[test]
    fn outras_ordens() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        conn.execute_batch(
            "INSERT INTO media (id, path, title, artist, duration_ms, year, added_at) VALUES
             (1, '/1', 'Beta', 'Z', 300, 1999, 10),
             (2, '/2', 'alfa', 'A', 100, NULL, 30),
             (3, '/3', NULL, 'M', NULL, 2020, 20);
             INSERT INTO play_history (media_id, started_at, counted) VALUES (3, 0, 1), (3, 1, 1), (1, 2, 1), (2, 3, 0);",
        )
        .unwrap();
        let ids = |campo: Campo, invertida: bool| ids_em_ordem(&conn, "", Ordem { campo, invertida }).unwrap();
        assert_eq!(ids(Campo::Titulo, false), [2, 1, 3]);
        // Vazio fica no fim também invertido.
        assert_eq!(ids(Campo::Titulo, true), [1, 2, 3]);
        assert_eq!(ids(Campo::Adicionada, false), [2, 3, 1]);
        assert_eq!(ids(Campo::Duracao, false), [2, 1, 3]);
        assert_eq!(ids(Campo::Ano, false), [3, 1, 2]);
        assert_eq!(ids(Campo::Escutas, false), [3, 1, 2]);
        assert_eq!(ids(Campo::Escutas, true), [2, 1, 3]);
        let resumo = resumo_bibliotecas(&conn).unwrap();
        assert_eq!((resumo[0].itens, resumo[0].duracao_ms), (3, 400));
    }

    #[test]
    fn regra_do_mesmo_album() {
        let conn = crate::db::open(std::path::Path::new(":memory:")).unwrap();
        for (id, album, artista, path) in [
            (1, Some("Clube da Esquina"), Some("Milton"), "/m/clube/01.flac"),
            (2, Some("CLUBE DA ESQUINA"), None, "/m/clube/02.flac"),     // mesma pasta
            (3, Some("Clube da Esquina"), Some("milton"), "/outra/03.flac"), // mesmo artista do álbum
            (4, Some("Clube da Esquina"), Some("Lô"), "/outra/04.flac"),    // homônimo em outro lugar
            (5, None, Some("Milton"), "/m/clube/05.flac"),                 // sem álbum
        ] {
            conn.execute(
                "INSERT INTO media (id, path, album, album_artist) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![id, path, album, artista],
            )
            .unwrap();
        }
        assert!(mesmo_album(&conn, 1, 2).unwrap());
        assert!(mesmo_album(&conn, 1, 3).unwrap());
        assert!(!mesmo_album(&conn, 1, 4).unwrap());
        assert!(!mesmo_album(&conn, 1, 5).unwrap());
    }
}

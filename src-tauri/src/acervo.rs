//! Busca no Internet Archive (archive.org): itens de áudio e os arquivos de cada um, com a
//! licença. Só fala com a internet quando a pessoa busca ou abre um item.
//!
//! API pública, sem chave: `advancedsearch.php` (busca, JSON) e `/metadata/<id>` (item).
//! Download em `https://archive.org/download/<id>/<arquivo>`. O Archive pede User-Agent que
//! identifique o programa (`enriquecer::CLIENTE`), pausa entre pedidos em massa e respeito ao 429.
//! Itens sem licença informada aparecem com a licença `NaoInformada` (decisão de 2026-12-12).

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use crate::enriquecer::{agente, erro_rede, espera_rede, transitorio};

const BASE: &str = "https://archive.org";
const SERVICO: &str = "Internet Archive";
/// Resultados por página da busca.
pub const POR_PAGINA: u32 = 50;
/// Extensões que o Skáld toca (as mesmas da importação).
const EXTENSOES: [&str; 7] = ["mp3", "flac", "ogg", "oga", "opus", "m4a", "wav"];

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TipoLicenca {
    DominioPublico,
    CreativeCommons,
    Outra,
    NaoInformada,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Licenca {
    pub tipo: TipoLicenca,
    /// Nome curto para a tela: "Domínio público", "CC BY-NC 4.0", "Licença não informada".
    pub nome: String,
    pub url: Option<String>,
    /// Permite uso comercial (só quando a licença diz; `None` se não informada ou desconhecida).
    pub comercial: Option<bool>,
    /// Permite obras derivadas.
    pub derivadas: Option<bool>,
}

impl Licenca {
    pub fn de_url(url: Option<&str>) -> Licenca {
        let Some(url) = url.map(str::trim).filter(|u| !u.is_empty()) else {
            return Licenca {
                tipo: TipoLicenca::NaoInformada,
                nome: "Licença não informada".into(),
                url: None,
                comercial: None,
                derivadas: None,
            };
        };
        let u = url.to_ascii_lowercase();
        let caminho = u.split("creativecommons.org/").nth(1).map(|c| c.trim_end_matches('/').to_string());
        let (tipo, nome, comercial, derivadas) = match caminho.as_deref() {
            // "licenses/publicdomain" é o endereço antigo da dedicação ao domínio público.
            Some(c) if c.starts_with("publicdomain/") || c.starts_with("licenses/publicdomain") => {
                let nome = if c.starts_with("publicdomain/zero") { "Domínio público (CC0)" } else { "Domínio público" };
                (TipoLicenca::DominioPublico, nome.to_string(), Some(true), Some(true))
            }
            Some(c) if c.starts_with("licenses/") => {
                let mut partes = c["licenses/".len()..].split('/');
                let tipo_cc = partes.next().unwrap_or("").to_string();
                let versao = partes.next().filter(|v| v.chars().next().is_some_and(|x| x.is_ascii_digit()));
                let mut nome = format!("CC {}", tipo_cc.to_uppercase());
                if let Some(v) = versao {
                    nome.push(' ');
                    nome.push_str(v);
                }
                let nc = tipo_cc.split('-').any(|p| p == "nc");
                let nd = tipo_cc.split('-').any(|p| p == "nd");
                (TipoLicenca::CreativeCommons, nome, Some(!nc), Some(!nd))
            }
            _ => (TipoLicenca::Outra, "Outra licença".to_string(), None, None),
        };
        Licenca { tipo, nome, url: Some(url.to_string()), comercial, derivadas }
    }
}

/// Filtro de licença da busca.
#[derive(serde::Deserialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum FiltroLicenca {
    /// Tudo, inclusive sem licença informada.
    #[default]
    Todas,
    /// Creative Commons e domínio público.
    Livres,
    DominioPublico,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct ItemBusca {
    pub id: String,
    pub titulo: String,
    pub criador: Option<String>,
    pub data: Option<String>,
    pub licenca: Licenca,
    pub downloads: Option<u64>,
    pub capa_url: String,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Pagina {
    pub total: u64,
    pub pagina: u32,
    pub itens: Vec<ItemBusca>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Arquivo {
    pub nome: String,
    /// Extensão em minúsculas (mp3, flac…).
    pub extensao: String,
    /// Formato como o Archive descreve ("VBR MP3", "Flac"…).
    pub formato: String,
    pub tamanho: Option<u64>,
    /// Enviado por quem publicou (os outros o Archive gerou a partir dele).
    pub original: bool,
    pub url: String,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Faixa {
    pub titulo: String,
    pub artista: Option<String>,
    pub album: Option<String>,
    pub numero: Option<u32>,
    pub duracao_ms: Option<i64>,
    /// Versões da mesma faixa (original e derivadas), só formatos que o Skáld toca.
    pub arquivos: Vec<Arquivo>,
    /// Índice em `arquivos` para ouvir antes (o mais leve com perdas).
    pub ouvir: usize,
    /// Índice em `arquivos` sugerido para baixar (o original, se tocável; senão o de melhor
    /// qualidade). `None` em item restrito: o Archive só deixa ouvir.
    pub baixar: Option<usize>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Item {
    pub id: String,
    pub titulo: String,
    pub criador: Option<String>,
    pub data: Option<String>,
    pub descricao: Option<String>,
    pub licenca: Licenca,
    pub colecoes: Vec<String>,
    /// Item só para ouvir (pedido de quem publicou, como os shows de mesa do Grateful Dead): o
    /// Archive bloqueia o download (401) e libera só as versões derivadas para tocar.
    pub restrito: bool,
    pub capa_url: String,
    /// Melhor imagem enviada com o item (capa do disco), se houver. A miniatura do Archive
    /// (`capa_url`) de item sem imagem é a onda do som: serve na lista, não como capa da música.
    pub capa_arquivo_url: Option<String>,
    pub pagina_url: String,
    pub faixas: Vec<Faixa>,
}

/// Texto de um campo que pode vir como texto, número ou lista (usa o primeiro).
fn texto(v: Option<&Value>) -> Option<String> {
    let v = v?;
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Array(l) => return texto(l.first()),
        _ => return None,
    };
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn lista(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(l)) => l.iter().filter_map(|x| texto(Some(x))).collect(),
        Some(v) => texto(Some(v)).into_iter().collect(),
        None => vec![],
    }
}

fn numero_u64(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Duração em "396.78" (segundos), "06:36" ou "1:02:03".
pub fn duracao_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.contains(':') {
        let mut total = 0f64;
        for parte in s.split(':') {
            total = total * 60.0 + parte.trim().parse::<f64>().ok()?;
        }
        return Some((total * 1000.0).round() as i64);
    }
    let seg: f64 = s.parse().ok()?;
    (seg.is_finite() && seg >= 0.0).then(|| (seg * 1000.0).round() as i64)
}

/// Número da faixa em "01", "3/12" ou "1" ("0" = sem número).
fn numero_faixa(s: &str) -> Option<u32> {
    s.split('/').next()?.trim().parse().ok().filter(|&n| n > 0)
}

/// Codifica cada parte do caminho para a URL (mantém as barras).
fn codificar_caminho(s: &str) -> String {
    let mut saida = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            saida.push(b as char);
        } else {
            saida.push_str(&format!("%{b:02X}"));
        }
    }
    saida
}

pub fn url_download(id: &str, arquivo: &str) -> String {
    format!("{BASE}/download/{}/{}", codificar_caminho(id), codificar_caminho(arquivo))
}

fn url_capa(id: &str) -> String {
    format!("{BASE}/services/img/{}", codificar_caminho(id))
}

fn extensao(nome: &str) -> Option<String> {
    let ext = nome.rsplit_once('.')?.1.to_ascii_lowercase();
    EXTENSOES.contains(&ext.as_str()).then_some(ext)
}

/// Escapa a busca da pessoa para a consulta Lucene (operadores viram texto comum).
fn termo_busca(texto: &str) -> String {
    let mut saida = String::new();
    for c in texto.chars().filter(|c| !c.is_control()) {
        if "+-&|!(){}[]^\"~*?:\\/".contains(c) {
            saida.push('\\');
        }
        saida.push(c);
    }
    // AND/OR/NOT/TO em maiúsculas seriam operadores.
    saida
        .split_whitespace()
        .map(|p| if matches!(p, "AND" | "OR" | "NOT" | "TO") { p.to_lowercase() } else { p.to_string() })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Consulta completa: só áudio (inclui shows do Live Music Archive, `etree`), sem os espelhos
/// de podcasts e sem itens escondidos pelo Archive.
pub fn consulta(texto: &str, filtro: FiltroLicenca) -> Result<String, String> {
    let t = termo_busca(texto);
    if t.is_empty() {
        return Err("Digite o que procurar.".into());
    }
    let mut q = format!("({t}) AND mediatype:(audio OR etree) AND -collection:podcasts_mirror AND -collection:deemphasize");
    match filtro {
        FiltroLicenca::Todas => {}
        FiltroLicenca::Livres => q.push_str(" AND licenseurl:*creativecommons.org*"),
        FiltroLicenca::DominioPublico => q.push_str(" AND licenseurl:*publicdomain*"),
    }
    Ok(q)
}

fn ler_busca(v: &Value, pagina: u32) -> Result<Pagina, String> {
    let resp = v.get("response").ok_or("Resposta inesperada do Internet Archive.")?;
    let total = numero_u64(resp.get("numFound")).unwrap_or(0);
    let itens = resp
        .get("docs")
        .and_then(Value::as_array)
        .map(|docs| {
            docs.iter()
                .filter_map(|d| {
                    let id = texto(d.get("identifier"))?;
                    Some(ItemBusca {
                        titulo: texto(d.get("title")).unwrap_or_else(|| id.clone()),
                        criador: texto(d.get("creator")),
                        data: texto(d.get("date")).map(|s| s.chars().take(10).collect()),
                        licenca: Licenca::de_url(texto(d.get("licenseurl")).as_deref()),
                        downloads: numero_u64(d.get("downloads")),
                        capa_url: url_capa(&id),
                        id,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Pagina { total, pagina, itens })
}

/// Lê a resposta de `/metadata/<id>`.
pub fn ler_item(v: &Value) -> Result<Item, String> {
    let meta = v.get("metadata").ok_or("Item não encontrado no Internet Archive.")?;
    let id = texto(meta.get("identifier")).ok_or("Item não encontrado no Internet Archive.")?;
    let sim = |k: &str| texto(meta.get(k)).is_some_and(|s| s == "true");
    let restrito = sim("access-restricted-item") || sim("access-restricted");
    let arquivos: Vec<&Value> = v.get("files").and_then(Value::as_array).map(|l| l.iter().collect()).unwrap_or_default();
    let nome_de = |f: &Value| texto(f.get("name"));

    // Raiz de cada arquivo: segue `original` das derivadas até o enviado por quem publicou.
    let raiz = |f: &Value| -> String {
        let mut atual = nome_de(f).unwrap_or_default();
        let mut orig = texto(f.get("original"));
        for _ in 0..5 {
            let Some(o) = orig else { break };
            atual = o.clone();
            orig = arquivos.iter().find(|g| nome_de(g).as_deref() == Some(&o)).and_then(|g| texto(g.get("original")));
        }
        atual
    };

    // Agrupa as versões tocáveis pela raiz sem a extensão (o mesmo áudio pode ter sido enviado
    // em dois originais, "x.mp3" e "x.ogg"), na ordem em que aparecem.
    let mut grupos: Vec<(String, String, Vec<&Value>)> = vec![];
    for f in &arquivos {
        let Some(nome) = nome_de(f) else { continue };
        if extensao(&nome).is_none() || texto(f.get("private")).is_some_and(|p| p == "true") {
            continue;
        }
        if restrito && texto(f.get("source")).is_some_and(|s| s == "original") {
            continue;
        }
        let r = raiz(f);
        let chave = r.rsplit_once('.').map(|(n, _)| n.to_string()).unwrap_or_else(|| r.clone());
        match grupos.iter_mut().find(|(k, _, _)| *k == chave) {
            Some((_, _, l)) => l.push(f),
            None => grupos.push((chave, r, vec![f])),
        }
    }

    let criador_item = texto(meta.get("creator"));
    let titulo_item = texto(meta.get("title")).unwrap_or_else(|| id.clone());
    let mut faixas: Vec<Faixa> = grupos
        .into_iter()
        .map(|(_, raiz, versoes)| {
            let campo = |k: &str| versoes.iter().find_map(|f| texto(f.get(k)));
            let arquivos: Vec<Arquivo> = versoes
                .iter()
                .map(|f| {
                    let nome = nome_de(f).unwrap_or_default();
                    Arquivo {
                        extensao: extensao(&nome).unwrap_or_default(),
                        formato: texto(f.get("format")).unwrap_or_default(),
                        tamanho: numero_u64(f.get("size")),
                        original: texto(f.get("source")).is_some_and(|s| s == "original"),
                        url: url_download(&id, &nome),
                        nome,
                    }
                })
                .collect();
            let sem_perdas = |a: &Arquivo| matches!(a.extensao.as_str(), "flac" | "wav");
            let peso = |a: &Arquivo| a.tamanho.unwrap_or(u64::MAX);
            let ouvir = (0..arquivos.len())
                .filter(|&i| !sem_perdas(&arquivos[i]))
                .min_by_key(|&i| peso(&arquivos[i]))
                .unwrap_or(0);
            let baixar = (!restrito).then(|| {
                // Original tocável (sem perdas antes, depois o maior); senão FLAC; senão o maior.
                let melhor = |l: &mut dyn Iterator<Item = usize>| {
                    l.max_by_key(|&i| (sem_perdas(&arquivos[i]), arquivos[i].tamanho.unwrap_or(0)))
                };
                melhor(&mut (0..arquivos.len()).filter(|&i| arquivos[i].original))
                    .or_else(|| arquivos.iter().position(|a| a.extensao == "flac"))
                    .or_else(|| melhor(&mut (0..arquivos.len())))
                    .unwrap_or(0)
            });
            let base = raiz.rsplit('/').next().unwrap_or(&raiz);
            let sem_ext = base.rsplit_once('.').map(|(n, _)| n).unwrap_or(base);
            Faixa {
                titulo: campo("title").unwrap_or_else(|| sem_ext.to_string()),
                artista: campo("creator").or_else(|| campo("artist")).or_else(|| criador_item.clone()),
                album: campo("album").or_else(|| Some(titulo_item.clone())),
                numero: campo("track").as_deref().and_then(numero_faixa),
                duracao_ms: versoes.iter().find_map(|f| texto(f.get("length")).as_deref().and_then(duracao_ms)),
                arquivos,
                ouvir,
                baixar,
            }
        })
        .collect();
    // Ordem da faixa quando todas têm número diferente; senão, a ordem dos arquivos.
    let mut numeros: Vec<u32> = faixas.iter().filter_map(|f| f.numero).collect();
    numeros.sort_unstable();
    numeros.dedup();
    if numeros.len() == faixas.len() {
        faixas.sort_by_key(|f| f.numero);
    }

    // Capa: imagem original com "cover"/"front"/"capa" no nome; senão a maior imagem original.
    let imagens: Vec<(String, u64)> = arquivos
        .iter()
        .filter(|f| texto(f.get("source")).is_some_and(|s| s == "original"))
        // "Item Tile" (`__ia_thumb.jpg`) é a miniatura que o próprio Archive gera.
        .filter(|f| texto(f.get("format")).is_none_or(|t| t != "Item Tile"))
        .filter_map(|f| {
            let nome = nome_de(f)?;
            if nome.starts_with("__ia_thumb") {
                return None;
            }
            let ext = nome.rsplit_once('.')?.1.to_ascii_lowercase();
            matches!(ext.as_str(), "jpg" | "jpeg" | "png").then(|| (nome, numero_u64(f.get("size")).unwrap_or(0)))
        })
        .filter(|(_, t)| *t <= 15 * 1024 * 1024)
        .collect();
    let capa_arquivo_url = imagens
        .iter()
        .find(|(n, _)| {
            let n = n.to_lowercase();
            ["cover", "front", "capa", "folder"].iter().any(|p| n.contains(p))
        })
        .or_else(|| imagens.iter().max_by_key(|(_, t)| *t))
        .map(|(n, _)| url_download(&id, n));

    Ok(Item {
        capa_arquivo_url,
        titulo: titulo_item,
        criador: criador_item,
        data: texto(meta.get("date")).map(|s| s.chars().take(10).collect()).filter(|s: &String| !s.starts_with("0000")),
        descricao: texto(meta.get("description")).map(|d| crate::rss::sem_html(&d)).filter(|d| !d.is_empty()),
        licenca: Licenca::de_url(texto(meta.get("licenseurl")).as_deref()),
        colecoes: lista(meta.get("collection")),
        restrito,
        capa_url: url_capa(&id),
        pagina_url: format!("{BASE}/details/{}", codificar_caminho(&id)),
        faixas,
        id,
    })
}

/// GET com novas tentativas: sem rede (~45 s, como o LRCLIB) e 429/503 (5, 10 e 20 s).
fn pedir(url: &str, params: &[(&str, String)]) -> Result<Value, String> {
    let (mut sem_rede, mut ocupado) = (0u32, 0u32);
    let texto = loop {
        let mut req = agente().get(url);
        for (k, v) in params {
            req = req.query(*k, v);
        }
        match req.call() {
            Ok(mut r) => {
                break r
                    .body_mut()
                    .with_config()
                    .limit(30 * 1024 * 1024)
                    .read_to_string()
                    .map_err(|e| erro_rede(e, SERVICO))?;
            }
            Err(ureq::Error::StatusCode(429 | 503)) if ocupado < 3 => {
                std::thread::sleep(Duration::from_secs(5 << ocupado));
                ocupado += 1;
            }
            Err(ureq::Error::StatusCode(429)) => {
                return Err("O Internet Archive pediu para esperar um pouco. Tente de novo em alguns minutos.".into());
            }
            Err(e) if transitorio(&e) && sem_rede < 4 => {
                std::thread::sleep(espera_rede(sem_rede));
                sem_rede += 1;
            }
            Err(e) => return Err(erro_rede(e, SERVICO)),
        }
    };
    serde_json::from_str(&texto).map_err(|_| "Resposta inesperada do Internet Archive.".to_string())
}

/// Busca itens de áudio. `pagina` começa em 1.
pub fn buscar(texto: &str, filtro: FiltroLicenca, pagina: u32) -> Result<Pagina, String> {
    let pagina = pagina.max(1);
    let mut params = vec![("q", consulta(texto, filtro)?)];
    for campo in ["identifier", "title", "creator", "date", "licenseurl", "downloads"] {
        params.push(("fl[]", campo.to_string()));
    }
    params.push(("rows", POR_PAGINA.to_string()));
    params.push(("page", pagina.to_string()));
    params.push(("output", "json".into()));
    ler_busca(&pedir(&format!("{BASE}/advancedsearch.php"), &params)?, pagina)
}

/// Detalhes de um item e as faixas que o Skáld toca.
pub fn item(id: &str) -> Result<Item, String> {
    let id = id.trim();
    if id.is_empty() || id.contains('/') {
        return Err("Item inválido.".into());
    }
    let v = pedir(&format!("{BASE}/metadata/{}", codificar_caminho(id)), &[])?;
    // Identificador inexistente: o Archive devolve `{}`.
    if v.as_object().is_some_and(|o| o.is_empty()) {
        return Err("Item não encontrado no Internet Archive.".into());
    }
    ler_item(&v)
}

// ---------- Download (etapa 74) ----------

pub const FONTE: &str = "internet_archive";

/// Pasta da música baixada: `<raiz>/<Artista>/<Título do item>/` (raiz = `<Música>/Skáld/Downloads`).
pub fn pasta_destino(raiz: &Path, item: &Item) -> PathBuf {
    let artista = item.criador.as_deref().unwrap_or("Artista desconhecido");
    raiz.join(crate::podcasts::nome_seguro(artista, 80)).join(crate::podcasts::nome_seguro(&item.titulo, 100))
}

/// Destino livre para `arquivo` dentro de `pasta`: o nome do arquivo no Archive (sem as
/// subpastas); se já existir, "nome (2).ext" e assim por diante. Nunca sobrescreve.
pub fn destino_livre(pasta: &Path, arquivo: &str) -> PathBuf {
    let base = arquivo.rsplit('/').next().unwrap_or(arquivo);
    let nome = crate::podcasts::nome_seguro(base, 150);
    let (raiz, ext) = match nome.rsplit_once('.') {
        Some((r, e)) => (r.to_string(), format!(".{e}")),
        None => (nome.clone(), String::new()),
    };
    let mut destino = pasta.join(&nome);
    let mut n = 2;
    while destino.exists() {
        destino = pasta.join(format!("{raiz} ({n}){ext}"));
        n += 1;
    }
    destino
}

/// Arquivos do item já baixados e presentes na biblioteca.
pub fn baixados(conn: &Connection, item: &str) -> rusqlite::Result<Vec<String>> {
    let mut st = conn.prepare(
        "SELECT o.arquivo FROM media_origem o JOIN media m ON m.id = o.media_id
         WHERE o.fonte = ?1 AND o.item = ?2 AND m.missing = 0",
    )?;
    let l = st.query_map(params![FONTE, item], |r| r.get(0))?.collect();
    l
}

/// Guarda de onde veio a música e a licença.
pub fn registrar(conn: &Connection, media_id: i64, item: &Item, arquivo: &str, agora: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO media_origem (media_id, fonte, item, arquivo, pagina_url, licenca_nome, licenca_url, baixado_em)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![media_id, FONTE, item.id, arquivo, item.pagina_url, item.licenca.nome, item.licenca.url, agora],
    )?;
    Ok(())
}

/// Completa no banco (nunca no arquivo) só o que o arquivo não trouxe: título (quando veio do
/// nome do arquivo), artista, álbum, ano e número da faixa, com os dados do Archive.
pub fn completar(conn: &Connection, media_id: i64, faixa: &Faixa, item: &Item) -> rusqlite::Result<()> {
    let Some((titulo, caminho)) = conn
        .query_row("SELECT title, path FROM media WHERE id = ?1", [media_id], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?))
        })
        .optional()?
    else {
        return Ok(());
    };
    let do_nome = Path::new(&caminho).file_stem().map(|s| s.to_string_lossy().to_string());
    let titulo_veio_do_nome = titulo.is_none() || titulo == do_nome;
    let ano = item.data.as_deref().and_then(|d| d.get(..4)).and_then(|a| a.parse::<i64>().ok()).filter(|a| *a > 0);
    conn.execute(
        "UPDATE media SET
            title = CASE WHEN ?2 THEN ?3 ELSE title END,
            artist = COALESCE(artist, ?4), album = COALESCE(album, ?5),
            year = COALESCE(year, ?6), track_number = COALESCE(track_number, ?7),
            search_text = NULL
         WHERE id = ?1",
        params![
            media_id,
            titulo_veio_do_nome,
            faixa.titulo,
            faixa.artista,
            faixa.album,
            ano,
            faixa.numero.map(i64::from)
        ],
    )?;
    Ok(())
}

/// Origem e licença de uma música baixada pelo Skáld.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Origem {
    pub fonte: String,
    pub item: String,
    pub pagina_url: Option<String>,
    pub licenca_nome: String,
    pub licenca_url: Option<String>,
}

pub fn origem(conn: &Connection, media_id: i64) -> rusqlite::Result<Option<Origem>> {
    conn.query_row(
        "SELECT fonte, item, pagina_url, licenca_nome, licenca_url FROM media_origem WHERE media_id = ?1",
        [media_id],
        |r| {
            Ok(Origem {
                fonte: r.get(0)?,
                item: r.get(1)?,
                pagina_url: r.get(2)?,
                licenca_nome: r.get(3)?,
                licenca_url: r.get(4)?,
            })
        },
    )
    .optional()
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;

    #[test]
    fn licencas() {
        let l = Licenca::de_url(Some("http://creativecommons.org/licenses/by-nc-nd/3.0/"));
        assert_eq!(l.tipo, TipoLicenca::CreativeCommons);
        assert_eq!(l.nome, "CC BY-NC-ND 3.0");
        assert_eq!((l.comercial, l.derivadas), (Some(false), Some(false)));
        let l = Licenca::de_url(Some("https://creativecommons.org/licenses/by-sa/4.0"));
        assert_eq!((l.nome.as_str(), l.comercial, l.derivadas), ("CC BY-SA 4.0", Some(true), Some(true)));
        assert_eq!(Licenca::de_url(Some("https://creativecommons.org/publicdomain/mark/1.0/")).tipo, TipoLicenca::DominioPublico);
        assert_eq!(Licenca::de_url(Some("http://creativecommons.org/publicdomain/zero/1.0/")).nome, "Domínio público (CC0)");
        assert_eq!(Licenca::de_url(Some("http://creativecommons.org/licenses/publicdomain/")).nome, "Domínio público");
        assert_eq!(Licenca::de_url(Some("https://example.com/licenca")).tipo, TipoLicenca::Outra);
        assert_eq!(Licenca::de_url(None).tipo, TipoLicenca::NaoInformada);
        assert_eq!(Licenca::de_url(Some("  ")).nome, "Licença não informada");
    }

    #[test]
    fn duracoes_e_numeros() {
        assert_eq!(duracao_ms("396.78"), Some(396_780));
        assert_eq!(duracao_ms("06:36"), Some(396_000));
        assert_eq!(duracao_ms("1:02:03"), Some(3_723_000));
        assert_eq!(duracao_ms("abc"), None);
        assert_eq!(numero_faixa("03/12"), Some(3));
        assert_eq!(numero_faixa("x"), None);
        assert_eq!(numero_faixa("0"), None);
    }

    #[test]
    fn consulta_escapa_operadores() {
        let q = consulta("AC/DC: back (live) AND", FiltroLicenca::Livres).unwrap();
        assert!(q.starts_with(r"(AC\/DC\: back \(live\) and) AND mediatype:(audio OR etree)"));
        assert!(q.ends_with("licenseurl:*creativecommons.org*"));
        assert!(consulta("  ", FiltroLicenca::Todas).is_err());
    }

    #[test]
    fn urls_codificadas() {
        assert_eq!(url_download("show-1", "Disco 1/01 Ação & Fé.mp3"), "https://archive.org/download/show-1/Disco%201/01%20A%C3%A7%C3%A3o%20%26%20F%C3%A9.mp3");
    }

    #[test]
    fn le_busca() {
        let v = json!({"response": {"numFound": 2, "docs": [
            {"identifier": "a", "title": "Álbum A", "creator": ["X", "Y"], "date": "1977-05-08T00:00:00Z", "licenseurl": "http://creativecommons.org/licenses/by/4.0/", "downloads": 10},
            {"identifier": "b"}
        ]}});
        let p = ler_busca(&v, 1).unwrap();
        assert_eq!(p.total, 2);
        assert_eq!(p.itens[0].criador.as_deref(), Some("X"));
        assert_eq!(p.itens[0].data.as_deref(), Some("1977-05-08"));
        assert_eq!(p.itens[0].licenca.nome, "CC BY 4.0");
        assert_eq!(p.itens[1].titulo, "b");
        assert_eq!(p.itens[1].licenca.tipo, TipoLicenca::NaoInformada);
    }

    /// Formato real de um show do Live Music Archive: FLAC original com MP3 e OGG derivados.
    #[test]
    fn le_item_agrupa_versoes() {
        let v = json!({
            "metadata": {"identifier": "gd77", "title": "Show", "creator": "Banda", "date": "1977-05-08", "collection": ["etree", "GratefulDead"], "description": "<b>Ao vivo</b> &amp; inteiro"},
            "files": [
                {"name": "t02.flac", "source": "original", "format": "Flac", "size": "3000", "length": "533.3", "title": "Loser", "track": "02", "creator": "Banda", "album": "1977"},
                {"name": "t02.mp3", "source": "derivative", "format": "VBR MP3", "size": "800", "length": "08:53", "title": "Loser", "original": "t02.flac"},
                {"name": "t02.ogg", "source": "derivative", "format": "Ogg Vorbis", "size": "700", "length": "530.26", "original": "t02.flac"},
                {"name": "t02.png", "source": "derivative", "format": "PNG", "original": "t02.flac"},
                {"name": "t01.shn", "source": "original", "format": "Shorten", "size": "5000"},
                {"name": "t01.mp3", "source": "derivative", "format": "VBR MP3", "size": "900", "length": "396.78", "title": "Minglewood", "track": "01", "original": "t01.shn"},
                {"name": "t01_64kb.mp3", "source": "derivative", "format": "64Kbps MP3", "size": "400", "original": "t01.mp3"},
                {"name": "segredo.mp3", "source": "original", "format": "VBR MP3", "private": "true"},
                {"name": "gd77_meta.xml", "source": "metadata", "format": "Metadata"}
            ]
        });
        let i = ler_item(&v).unwrap();
        assert_eq!(i.licenca.tipo, TipoLicenca::NaoInformada);
        assert_eq!(i.descricao.as_deref(), Some("Ao vivo & inteiro"));
        assert_eq!(i.colecoes, vec!["etree", "GratefulDead"]);
        assert_eq!(i.faixas.len(), 2);
        // Ordenadas pelo número da faixa.
        let f1 = &i.faixas[0];
        assert_eq!((f1.titulo.as_str(), f1.numero, f1.duracao_ms), ("Minglewood", Some(1), Some(396_780)));
        assert_eq!(f1.artista.as_deref(), Some("Banda"));
        assert_eq!(f1.album.as_deref(), Some("Show"));
        assert_eq!(f1.arquivos.len(), 2);
        assert_eq!(f1.arquivos[f1.ouvir].nome, "t01_64kb.mp3");
        assert_eq!(f1.arquivos[f1.baixar.unwrap()].nome, "t01.mp3");
        let f2 = &i.faixas[1];
        assert_eq!(f2.arquivos.len(), 3);
        assert_eq!(f2.arquivos[f2.baixar.unwrap()].nome, "t02.flac");
        assert_eq!(f2.arquivos[f2.ouvir].nome, "t02.ogg");
        assert_eq!(f2.arquivos[f2.baixar.unwrap()].url, "https://archive.org/download/gd77/t02.flac");
    }

    #[test]
    fn originais_do_mesmo_audio_viram_uma_faixa() {
        let v = json!({"metadata": {"identifier": "radio"},
            "files": [
                {"name": "prog_en.mp3", "source": "original", "format": "VBR MP3", "size": "114"},
                {"name": "prog_en.ogg", "source": "original", "format": "Ogg Vorbis", "size": "113"},
                {"name": "prog_en_64kb.mp3", "source": "derivative", "format": "64Kbps MP3", "size": "30", "original": "prog_en.mp3"},
                {"name": "Chopin_No.1.mp3", "source": "original", "format": "VBR MP3", "size": "5"},
                {"name": "Chopin_No.2.mp3", "source": "original", "format": "VBR MP3", "size": "5"}
            ]});
        let i = ler_item(&v).unwrap();
        assert_eq!(i.faixas.len(), 3);
        let f = &i.faixas[0];
        assert_eq!(f.arquivos.len(), 3);
        assert_eq!(f.arquivos[f.baixar.unwrap()].nome, "prog_en.mp3");
        assert_eq!(f.arquivos[f.ouvir].nome, "prog_en_64kb.mp3");
        // "No.1" e "No.2" não se confundem, e o título vem do nome inteiro.
        assert_eq!(i.faixas[1].titulo, "Chopin_No.1");
        assert_eq!(i.faixas[2].titulo, "Chopin_No.2");
    }

    #[test]
    fn item_restrito_so_ouvir() {
        let v = json!({"metadata": {"identifier": "r", "access-restricted-item": "true"},
            "files": [
                {"name": "a.flac", "source": "original", "format": "Flac", "title": "A"},
                {"name": "a.mp3", "source": "derivative", "format": "VBR MP3", "original": "a.flac"},
                {"name": "b.mp3", "source": "original", "format": "VBR MP3"}
            ]});
        let i = ler_item(&v).unwrap();
        assert!(i.restrito);
        assert_eq!(i.faixas.len(), 1);
        assert_eq!(i.faixas[0].titulo, "a");
        assert_eq!(i.faixas[0].arquivos.len(), 1);
        assert_eq!(i.faixas[0].arquivos[0].nome, "a.mp3");
        assert_eq!(i.faixas[0].baixar, None);
        assert!(ler_item(&json!({})).is_err());
    }

    #[test]
    fn registra_completa_e_lista_baixados() {
        let conn = crate::db::open(Path::new(":memory:")).unwrap();
        // 1: sem tags (título = nome do arquivo); 2: com tags próprias, que ficam.
        conn.execute("INSERT INTO media (id, path, title) VALUES (1, '/m/gd77d1t01.flac', 'gd77d1t01')", []).unwrap();
        conn.execute("INSERT INTO media (id, path, title, artist, year) VALUES (2, '/m/b.mp3', 'Meu título', 'Eu', 1999)", []).unwrap();
        let v = json!({"metadata": {"identifier": "gd77", "title": "Show", "creator": "Banda", "date": "1977-05-08",
            "licenseurl": "https://creativecommons.org/licenses/by-nc/4.0/"},
            "files": [{"name": "gd77d1t01.flac", "source": "original", "format": "Flac", "title": "Minglewood", "track": "1"},
                      {"name": "b.mp3", "source": "original", "format": "VBR MP3", "title": "Outro", "track": "2"},
                      {"name": "foto grande.jpg", "source": "original", "format": "JPEG", "size": "900"},
                      {"name": "front.jpg", "source": "original", "format": "JPEG", "size": "100"},
                      {"name": "__ia_thumb.jpg", "source": "original", "format": "Item Tile", "size": "99999"}]});
        let item = ler_item(&v).unwrap();
        assert_eq!(item.capa_arquivo_url.as_deref(), Some("https://archive.org/download/gd77/front.jpg"));
        for (media, f) in [(1, 0), (2, 1)] {
            completar(&conn, media, &item.faixas[f], &item).unwrap();
            registrar(&conn, media, &item, &item.faixas[f].arquivos[0].nome, 10).unwrap();
        }
        let ler = |id: i64| {
            conn.query_row("SELECT title, artist, album, year, track_number FROM media WHERE id = ?1", [id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, Option<i64>>(4)?))
            })
            .unwrap()
        };
        assert_eq!(ler(1), ("Minglewood".into(), Some("Banda".into()), Some("Show".into()), Some(1977), Some(1)));
        // As tags do arquivo nunca são trocadas; só o que faltava entra.
        assert_eq!(ler(2), ("Meu título".into(), Some("Eu".into()), Some("Show".into()), Some(1999), Some(2)));
        let mut b = baixados(&conn, "gd77").unwrap();
        b.sort();
        assert_eq!(b, vec!["b.mp3", "gd77d1t01.flac"]);
        assert_eq!(origem(&conn, 1).unwrap().unwrap().licenca_nome, "CC BY-NC 4.0");
        conn.execute("UPDATE media SET missing = 1 WHERE id = 2", []).unwrap();
        assert_eq!(baixados(&conn, "gd77").unwrap(), vec!["gd77d1t01.flac"]);
        conn.execute("DELETE FROM media WHERE id = 1", []).unwrap();
        assert!(origem(&conn, 1).unwrap().is_none());
    }

    #[test]
    fn destino_nunca_sobrescreve() {
        let pasta = crate::teste_util::pasta("skald-acervo-destino");
        std::fs::create_dir_all(&pasta).unwrap();
        assert_eq!(destino_livre(&pasta, "disco 1/01: a?.mp3"), pasta.join("01_ a_.mp3"));
        std::fs::write(pasta.join("x.mp3"), b"1").unwrap();
        std::fs::write(pasta.join("x (2).mp3"), b"1").unwrap();
        assert_eq!(destino_livre(&pasta, "x.mp3"), pasta.join("x (3).mp3"));
        let _ = std::fs::remove_dir_all(&pasta);
    }

    /// Consulta real (rede): cargo test ensaio_acervo -- --ignored --nocapture
    #[test]
    #[ignore]
    fn ensaio_acervo() {
        let p = buscar("grateful dead barton hall", FiltroLicenca::Todas, 1).unwrap();
        println!("{} resultados", p.total);
        for i in p.itens.iter().take(5) {
            println!("  {} — {} [{}]", i.id, i.titulo, i.licenca.nome);
        }
        let livres = buscar("piano", FiltroLicenca::Livres, 1).unwrap();
        assert!(livres.itens.iter().all(|i| matches!(i.licenca.tipo, TipoLicenca::CreativeCommons | TipoLicenca::DominioPublico)));
        // Show de mesa: só para ouvir. Gravação de plateia: dá para baixar.
        for (id, restrito) in [("gd1977-05-08.111493.mtx.seamons.sbeok.flac16", true), ("gd1977-05-08.aud.moore.cribbs.28301.shnf", false)] {
            let i = item(id).unwrap();
            println!("{} ({}; restrito: {}): {} faixas", i.titulo, i.licenca.nome, i.restrito, i.faixas.len());
            for f in i.faixas.iter().take(3) {
                let baixar = f.baixar.map(|b| f.arquivos[b].nome.as_str()).unwrap_or("—");
                println!("  {:?} {} — {:?} ms; ouvir {}; baixar {}", f.numero, f.titulo, f.duracao_ms, f.arquivos[f.ouvir].nome, baixar);
            }
            assert_eq!(i.restrito, restrito);
            assert!(!i.faixas.is_empty());
            assert_eq!(i.faixas.iter().all(|f| f.baixar.is_none()), restrito);
        }
    }
}
